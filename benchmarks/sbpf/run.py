"""Compile public Raspel predicates and measure verified LiteSVM simulations."""
import argparse
from dataclasses import dataclass
from importlib.metadata import version
from itertools import product
import json
from pathlib import Path
from statistics import median
import struct
import subprocess
from tempfile import TemporaryDirectory
from typing import Callable

from solders.instruction import AccountMeta, Instruction
from solders.keypair import Keypair
from solders.litesvm import LiteSVM
from solders.pubkey import Pubkey
from solders.transaction import Transaction
from solders.transaction_metadata import FailedTransactionMetadata
from solders.transaction_status import InstructionErrorCustom, TransactionErrorInstructionError

ROOT = Path(__file__).resolve().parents[2]
REJECT = TransactionErrorInstructionError(0, InstructionErrorCustom(1))
MIN, MAX = -(1 << 63), (1 << 63) - 1
INTS = (MIN, -1, 0, 1, MAX)
BITS = (False, True)


@dataclass(frozen=True)
class Predicate:
    name: str
    # Fields are in policy order. Guest declarations deliberately reverse it.
    fields: tuple
    expression: str
    accepts: Callable
    assumptions: str = ""

    def files(self, directory):
        declarations = [f"input {name}: {kind};" for name, kind, _ in self.fields]
        known = [f"knows chain {name};" for name, _, _ in self.fields]
        policy = directory / f"{self.name}.rpl"
        program = directory / f"{self.name}.ras"
        policy.write_text("\n".join([*declarations, self.assumptions, "observer chain budget 0;", *known]))
        program.write_text("\n".join([*reversed(declarations), f"reveal {self.expression} to chain;"]))
        return policy, program

    def vectors(self):
        fmt = "<" + "".join("Q" if kind == "Bool" else "q" for _, kind, _ in self.fields)
        good = None
        for row in product(*(values for _, _, values in self.fields)):
            data = struct.pack(fmt, *row)
            if self.accepts(*row):
                good = data
                yield "accept", data, False
            else:
                yield "reject", data, False
        if good is None:
            raise ValueError(f"{self.name} needs an accepting case for malformed input checks")
        # Mutate an accepting call. A predicate failure must not mask a missing ABI check.
        for data in (b"", good[:-1], good + b"\0", good + bytes(8)):
            yield "malformed", data, False
        yield "malformed", good, True
        for i, (_, kind, _) in enumerate(self.fields):
            if kind == "Bool":
                for word in (2, 1 << 32, (1 << 64) - 1):
                    bad = bytearray(good)
                    struct.pack_into("<Q", bad, 8 * i, word)
                    yield "malformed", bytes(bad), False


CASES = (
    Predicate("threshold", (("amount", "Int", (*INTS, 999999999, 1000000000, 1000000001)),),
              "amount >= 1000000000", lambda x: x >= 1_000_000_000),
    Predicate("signed", (("amount", "Int", INTS), ("limit", "Int", INTS)),
              "amount < limit", lambda x, y: x < y),
    Predicate("logic", (("active", "Bool", BITS), ("paused", "Bool", BITS),
                        ("override", "Bool", BITS)),
              "(active && !paused) || override", lambda a, b, c: (a and not b) or c),
    Predicate("select", (("left", "Int", INTS), ("choose", "Bool", BITS), ("right", "Int", INTS)),
              "(if choose { left } else { right }) >= 0", lambda a, b, c: (a if b else c) >= 0),
    Predicate("domain", (("amount", "Int", (*INTS, 4294967295, 4294967296, 4294967297)),),
              "amount <= 4294967296", lambda x: 0 <= x <= 1 << 32, "assume amount >= 0;"),
    Predicate("ordered", (("amount", "Int", INTS), ("low", "Int", INTS), ("high", "Int", INTS)),
              "amount >= low && amount >= high", lambda x, a, b: a <= b and x >= b,
              "assume low <= high;"),
    # Even a field removed by dead-code elimination must pass ABI validation.
    Predicate("large", (("unused", "Bool", BITS), ("amount", "Int", (*INTS, MAX - 1))),
              "amount == 9223372036854775807", lambda unused, x: x == MAX),
    # All ten input registers are live before the first comparison. Perturb
    # each second operand independently, including those spilled to the stack.
    Predicate("spill", tuple((f"x{i}", "Int", choices) for i, choices in enumerate((
                  (MIN,), (0,), (1,), (MAX - 1,), (-1,),
                  (MIN, 0), (-1, 0), (0, 1), (0, MAX), (-1, MAX)))),
              "x0 < x5 && x1 <= x6 && x2 > x7 && x3 >= x8 && x4 != x9",
              lambda *x: x[0] < x[5] and x[1] <= x[6] and x[2] > x[7]
              and x[3] >= x[8] and x[4] != x[9]),
)


def measure(elf, vectors):
    vm = LiteSVM()
    payer = Keypair()
    funding = vm.airdrop(payer.pubkey(), 10_000_000)
    if isinstance(funding, FailedTransactionMetadata):
        raise RuntimeError(f"local fee payer setup failed: {funding.err()}")
    program = Pubkey.new_unique()
    vm.add_program(program, elf)
    units = {"accept": [], "reject": [], "malformed": []}
    for kind, data, extra_account in vectors:
        accounts = [AccountMeta(payer.pubkey(), False, False)] if extra_account else []
        ix = Instruction(program, data, accounts)
        tx = Transaction.new_signed_with_payer([ix], payer.pubkey(), [payer], vm.latest_blockhash())
        result = vm.simulate_transaction(tx)
        error = result.err() if isinstance(result, FailedTransactionMetadata) else None
        expected = None if kind == "accept" else REJECT
        meta = result.meta()
        cu = meta.compute_units_consumed()
        if error != expected or cu <= 0 or any(meta.inner_instructions()):
            raise RuntimeError(f"{kind} data={data.hex()} extra_account={extra_account} "
                               f"expected={expected} actual={error} CU={cu} logs={meta.logs()}")
        units[kind].append(cu)
    return {k: dict(count=len(v), minimum=min(v), median=median(v), maximum=max(v), total=sum(v))
            for k, v in units.items()}


def compare(compiler):
    results = []
    with TemporaryDirectory() as tmp:
        directory = Path(tmp)
        for case in CASES:
            policy, program = case.files(directory)
            vectors = list(case.vectors())
            for mode, flags in (("plain", ["--no-rewrite"]), ("default", [])):
                artifact = directory / f"{case.name}-{mode}.so"
                cmd = [compiler, "sbpf", *flags, policy, program, "-o", artifact]
                build = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
                if build.returncode:
                    raise RuntimeError(f"{case.name} {mode}: {build.stdout}{build.stderr}")
                elf = artifact.read_bytes()
                try:
                    units = measure(elf, vectors)
                except Exception as error:
                    raise RuntimeError(f"{case.name} {mode}: {error}") from error
                results.append(dict(case=case.name, mode=mode, elf_bytes=len(elf), cu=units))
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "compiler/target/release/raspelc")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    results = compare(args.compiler)
    if args.json:
        print(json.dumps(dict(solders=version("solders"), results=results), indent=2))
        return
    print(f"LiteSVM (solders {version('solders')})   CU min/median/max per transaction")
    print(f"{'case':<12}{'mode':<10}{'bytes':>7}{'accept':>18}{'reject':>18}{'malformed':>18}")
    count = 0
    for row in results:
        print(f"{row['case']:<12}{row['mode']:<10}{row['elf_bytes']:>7}", end="")
        for data in row["cu"].values():
            count += data["count"]
            print(f"{data['minimum']}/{data['median']:g}/{data['maximum']}".rjust(18), end="")
        print()
    print(f"{count} simulations verified")


if __name__ == "__main__":
    main()
