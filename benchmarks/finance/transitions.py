"""Send signed local transactions to the compiled deposit example in LiteSVM."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from struct import Struct

from solders.account import Account
from solders.instruction import AccountMeta, Instruction
from solders.keypair import Keypair
from solders.litesvm import LiteSVM
from solders.pubkey import Pubkey
from solders.transaction import Transaction
from solders.transaction_metadata import FailedTransactionMetadata
from solders.transaction_status import InstructionErrorCustom, TransactionErrorInstructionError

WORDS = Struct("<QQ")
MAX = 2**64 - 1
PID = Pubkey(bytes([42]) * 32)


def check(elf, quota=False):
    vm = LiteSVM().with_sigverify(True)
    payer = Keypair()
    funding = vm.airdrop(payer.pubkey(), 1_000_000_000)
    if isinstance(funding, FailedTransactionMetadata):
        raise RuntimeError(funding.err())
    vm.add_program(PID, elf)
    tested = {}

    def create(balance, deposits):
        key = Keypair()
        vm.set_account(key.pubkey(), Account(10_000_000, WORDS.pack(balance, deposits), PID, False, MAX))
        return key

    def send(name, account, calls, *, expected=None, fail=0, signer=True, writable=True):
        key = account.pubkey()
        before = vm.get_account(key)
        meta = AccountMeta(key, signer, writable)
        instructions = [Instruction(PID, WORDS.pack(amount, limit), [meta]) for amount, limit in calls]
        # Repeated deposits use the same data with a new blockhash.
        vm.expire_blockhash()
        keys = [payer, account] if signer else [payer]
        tx = Transaction.new_signed_with_payer(instructions, payer.pubkey(), keys, vm.latest_blockhash())
        tx.verify()
        result = vm.send_transaction(tx)
        error = result.err() if isinstance(result, FailedTransactionMetadata) else None
        after = vm.get_account(key)
        if expected is None:
            rejection = TransactionErrorInstructionError(fail, InstructionErrorCustom(1))
            if error != rejection or after != before:
                raise RuntimeError(f"{name}: expected {rejection} and unchanged state, got {error}, {after}")
            tested[name] = f"Custom(1) at {fail}, unchanged account"
        else:
            wanted = Account(before.lamports, WORDS.pack(*expected), PID, False, before.rent_epoch)
            if error is not None or after != wanted:
                raise RuntimeError(f"{name}: expected {wanted}, got {error}, {after}")
            tested[name] = list(WORDS.unpack(after.data))

    if quota:
        relay = create(0, 0)
        send("first request", relay, [(0, 4)], expected=(1, 4))
        send("stale sequence", relay, [(0, 4)])
        send("missing signer", relay, [(1, 6)], signer=False)
        send("too many credits", relay, [(1, 11)])
        send("empty request", relay, [(1, 0)])
        send("next request", relay, [(1, 6)], expected=(2, 10))
        edge = create(7, 995)
        send("lifetime cap", edge, [(7, 6)])
        send("exact cap", edge, [(7, 5)], expected=(8, 1000))
        send("sequence overflow", create(MAX, 0), [(MAX, 1)])
        return tested

    wallet = create(60, 3)
    send("first deposit", wallet, [(25, 100)], expected=(85, 4))
    send("second deposit", wallet, [(5, 100)], expected=(90, 5))
    send("repeat deposit", wallet, [(5, 100)], expected=(95, 6))
    send("fee payer alone", wallet, [(5, 100)], signer=False)
    send("read only", wallet, [(5, 100)], writable=False)
    send("zero deposit", wallet, [(0, 100)])
    send("over limit", wallet, [(6, 100)])
    send("balance overflow", wallet, [(MAX, MAX)])
    send("transaction rollback", wallet, [(2, 100), (4, 100)], fail=1)
    send("exact limit after failures", wallet, [(5, 100)], expected=(100, 7))

    # The final count increment fails after the balance assignment. Check
    # the committed account itself, including its owner and lamports.
    edge = create(60, MAX - 1)
    send("last valid count", edge, [(1, 100)], expected=(61, MAX))
    send("late counter overflow", edge, [(1, 100)])
    return tested


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="compiled examples/finance/deposit.ras")
    parser.add_argument('--quota', action='store_true', help='run the relay quota example instead')
    args = parser.parse_args()
    elf = args.elf.read_bytes()
    print(json.dumps(dict(elf_sha256=sha256(elf).hexdigest(), tests=check(elf, args.quota)), indent=2))


if __name__ == "__main__":
    main()
