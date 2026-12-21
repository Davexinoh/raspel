"""Check malformed calls and rollback separately from the measured simulations."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

from solders.account import Account
from solders.instruction import AccountMeta, Instruction
from solders.keypair import Keypair
from solders.litesvm import LiteSVM
from solders.pubkey import Pubkey
from solders.transaction import Transaction
from solders.transaction_metadata import FailedTransactionMetadata
from solders.transaction_status import InstructionErrorCustom, TransactionErrorInstructionError

from run import BLANK, INPUT, KEY, META, OUTPUT, PID, VECTORS, verify


def check(elf, row):
    data = INPUT.pack(*row[1:11])
    expected = OUTPUT.pack(*row[11:])
    payer = Keypair()
    vm = LiteSVM().with_transaction_history(0)
    funding = vm.airdrop(payer.pubkey(), 1_000_000_000)
    if isinstance(funding, FailedTransactionMetadata):
        raise RuntimeError(funding.err())
    vm.add_program(PID, elf)
    tested = {}

    def invoke(name, payload=data, accounts=(META,), owner=PID, size=48, fail=0):
        start = Account(BLANK.lamports, b"\xff" * size, owner, False, BLANK.rent_epoch)
        vm.set_account(KEY, start)
        instructions = [Instruction(PID, payload, list(accounts))]
        if fail == 1:
            instructions.insert(0, Instruction(PID, data, [META]))
        tx = Transaction.new_signed_with_payer(instructions, payer.pubkey(), [payer],
                                              vm.latest_blockhash())
        result = vm.send_transaction(tx)
        error = result.err() if isinstance(result, FailedTransactionMetadata) else None
        after = vm.get_account(KEY)
        if fail is None:
            if error is not None or after.data != expected:
                raise RuntimeError(f"valid setup failed {error}")
            tested[name] = "success"
        else:
            rejection = TransactionErrorInstructionError(fail, InstructionErrorCustom(1))
            if error != rejection or after != start:
                raise RuntimeError(f"{name} expected {rejection} and rollback, got {error}, {after}")
            tested[name] = f"Custom(1) at {fail}, unchanged account"

    invoke("valid", fail=None)
    invoke("missing account", accounts=())
    invoke("extra account", accounts=(META, META))
    invoke("read only", accounts=(AccountMeta(KEY, False, False),))
    for i in (0, 8, 16, 31):
        owner = bytearray(bytes(PID))
        owner[i] ^= 1
        invoke(f"foreign owner byte {i}", owner=Pubkey(bytes(owner)))
    for size in (47, 49):
        invoke(f"account {size} bytes", size=size)
    for payload in (b"", data[:-1], data + b"\0"):
        invoke(f"instruction {len(payload)} bytes", payload=payload)
    for tag in (0, 15, 2**64 - 1):
        invoke(f"selector {tag}", payload=tag.to_bytes(8, "little") + data[8:])
    # The first instruction writes a known nonblank result. The second
    # rejects, so the entire transaction must restore the original sentinel.
    invoke("atomic rollback", payload=bytes(80), fail=1)
    return tested


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("elf", type=Path)
    args = parser.parse_args()
    verify(args.work / "full.csv", VECTORS["full.csv"])
    with (args.work / "full.csv").open() as stream:
        row = tuple(map(int, next(stream).split(",")))
    elf = args.elf.read_bytes()
    print(json.dumps(dict(elf_sha256=sha256(elf).hexdigest(), tests=check(elf, row)), indent=2))


if __name__ == "__main__":
    main()
