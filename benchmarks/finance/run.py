"""Replay the public Rootbit 3.5 corpora against one local sBPF ELF in LiteSVM."""
import argparse
from hashlib import sha256
from importlib.metadata import version
import json
from pathlib import Path
import platform
from statistics import mean
from struct import Struct

from solders.account import Account
from solders.instruction import AccountMeta, Instruction
from solders.keypair import Keypair
from solders.litesvm import LiteSVM
from solders.message import Message
from solders.pubkey import Pubkey
from solders.transaction import Transaction
from solders.transaction_metadata import FailedTransactionMetadata
from solders.transaction_status import InstructionErrorCustom, TransactionErrorInstructionError

INPUT = Struct("<10Q")
OUTPUT = Struct("<6Q")
PID = Pubkey(bytes([42]) * 32)
KEY = Pubkey(bytes([12]) * 32)
META = AccountMeta(KEY, False, True)
BLANK = Account(10_000_000, b"\xff" * 48, PID, False, 2**64 - 1)
REJECT = TransactionErrorInstructionError(0, InstructionErrorCustom(1))
CONTROL = "d1e20ccedc37100b888cd8b567b6b022b22f544f9a7afd63a4cc52106335b88f"
VECTORS = {"full.csv": "12f6deb263de36b2832c680dd93c91c6ef630eb840701dd64e9e162fc0191c0a",
           "bad.csv": "f9fd103abda75faf08f4ba6de2e7fb02e1c1033acec9e239581b7ce272df98a4"}
RESULTS = {"accepted": "73031dbd5e6e939e7edc514c0b6c6fad546c146a3b949501f405e206a0cc4c38",
           "rejected": "b826c9b30047ea8feb5aa88806b8bd92b8c6eba06abc0fc6419ace9b2f6285d1"}


def verify(path, expected):
    actual = sha256(path.read_bytes()).hexdigest()
    if actual != expected:
        raise ValueError(f"{path} expected {expected}, got {actual}")


def statistics(samples):
    ordered = sorted(samples)
    return dict(cases=len(ordered), total=sum(ordered), mean=mean(ordered),
                p95=ordered[(len(ordered)*95-1)//100], maximum=ordered[-1])


class Machine:
    def __init__(self, elf):
        self.vm = LiteSVM().with_sigverify(False)
        self.payer = Keypair().pubkey()
        funding = self.vm.airdrop(self.payer, 1_000_000_000)
        if isinstance(funding, FailedTransactionMetadata):
            raise RuntimeError(funding.err())
        self.vm.add_program(PID, elf)
        self.blockhash = self.vm.latest_blockhash()
        self.vm.set_account(KEY, BLANK)

    def simulate(self, data):
        ix = Instruction(PID, data, [META])
        message = Message.new_with_blockhash([ix], self.payer, self.blockhash)
        return self.vm.simulate_transaction(Transaction.new_unsigned(message))


def replay(elf, corpus, output, accepted, control, sample, *, archived=True):
    machine = Machine(elf)
    lane = "accepted" if accepted else "rejected"
    file = output / f"{lane}.csv"
    samples = [[] for _ in range(14)]
    with corpus.open() as lines, file.open("x") as raw:
        if accepted:
            raw.write("impl,group,operation,case,cu,bytes\n")
        else:
            raw.write("operation,case,status,cu\n")
        for position, line in enumerate(lines):
            if sample and position % 10_000 >= sample:
                continue
            row = tuple(map(int, line.split(",")))
            i, op = row[:2]
            if (op - 1, i) != divmod(position, 10_000):
                raise ValueError(f"unexpected case {op}/{i}")
            result = machine.simulate(INPUT.pack(*row[1:11]))
            meta = result.meta()
            error = result.err() if isinstance(result, FailedTransactionMetadata) else None
            cu = meta.compute_units_consumed()
            if error != (None if accepted else REJECT) or cu <= 0 or any(meta.inner_instructions()):
                raise RuntimeError(f"{lane} {op}/{i} input={row[1:11]} error={error} logs={meta.logs()}")
            if accepted:
                post = dict(result.post_accounts())[KEY]
                expected = OUTPUT.pack(*row[11:])
                if post.data != expected or post.owner != PID or post.lamports != BLANK.lamports:
                    raise RuntimeError(f"{lane} {op}/{i} input={row[1:11]} actual={post.data.hex()} "
                                       f"expected={expected.hex()}")
                name = "rootbit" if control else "raspel"
                raw.write(f"{name},full,{op},{i},{cu},{len(elf)}\n")
            else:
                raw.write(f"{op},{i},1,{cu}\n")
            if machine.vm.get_account(KEY) != BLANK:
                raise RuntimeError(f"simulation changed base state {lane} {op}/{i}")
            samples[op - 1].append(cu)
    if any(len(values) != (sample or 10_000) for values in samples):
        raise RuntimeError("incomplete replay")
    if control and not sample and archived:
        verify(file, RESULTS[lane])
    totals = statistics([v for values in samples for v in values])
    print(lane, totals, flush=True)
    return dict(**totals, operations={i: statistics(v) for i, v in enumerate(samples, 1)},
                raw_sha256=sha256(file.read_bytes()).hexdigest())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="directory containing full.csv and bad.csv")
    parser.add_argument("out", type=Path, help="fresh directory for raw measurements")
    parser.add_argument("--elf", type=Path, help="candidate ELF (default WORK/finance.so)")
    parser.add_argument("--control", action="store_true", help="use pinned WORK/rootbit.so")
    parser.add_argument("--sample", type=int, help="first N cases per selector for smoke tests")
    args = parser.parse_args()
    if args.sample is not None and not 1 <= args.sample <= 10_000:
        parser.error("sample must be in 1..10000")
    if args.control and args.elf:
        parser.error("--control uses only WORK/rootbit.so")
    path = args.elf or args.work / ("rootbit.so" if args.control else "finance.so")
    elf = path.read_bytes()
    digest = sha256(elf).hexdigest()
    if args.control and digest != CONTROL:
        raise ValueError("Rootbit control does not match freeze35.json")
    for file, expected in VECTORS.items():
        verify(args.work / file, expected)
    args.out.mkdir(parents=True, exist_ok=False)
    report = dict(implementation="rootbit" if args.control else "raspel", elf_bytes=len(elf),
                  elf_sha256=digest, python=platform.python_version(), solders=version("solders"),
                  inputs=VECTORS, sample_per_operation=args.sample)
    for lane, file in [("accepted", "full.csv"), ("rejected", "bad.csv")]:
        report[lane] = replay(elf, args.work / file, args.out, lane == "accepted",
                              args.control, args.sample)
    (args.out / "summary.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
