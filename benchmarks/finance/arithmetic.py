"""Compile small public Raspel programs and check their sBPF in LiteSVM.

Run with the same Python environment as run.py. No upstream corpus needed.
Each case starts with the same sentinel account. All operands are synthetic.
"""
import argparse
from itertools import product
from pathlib import Path
from random import Random
from struct import Struct
from subprocess import DEVNULL, run
from tempfile import TemporaryDirectory

from solders.transaction_metadata import FailedTransactionMetadata

from run import BLANK, KEY, Machine, OUTPUT, PID, REJECT

DEFAULT_CLI = Path(__file__).resolve().parents[2] / "compiler/target/release/raspelc"
MAX = 2**64 - 1
SCALE = 10**18
B = 2**32
INPUT = Struct("<3Q")
HEADER = """public input a: U64;
public input b: U64;
public input d: U64;
public account out mut owned {
    status: U64;
    answer: U64;
    x: U64;
    y: U64;
    z: U64;
    w: U64;
}
out.status = 1;
"""


def expected(op, a, b, d):
    """Independent oracle using unbounded Python integers."""
    if op == "pow_scaled":
        if a > SCALE or b > 65535:
            return None
        result = SCALE
        for bit in range(16):
            if b & (1 << bit):
                result = result * a // SCALE
            a = a * a // SCALE
        return result
    if d == 0 or (op == "muldiv_strict" and a * b == 0):
        return None
    q, r = divmod(a * b, d)
    if op == "muldiv_up" and r:
        q += 1
    if op == "muldiv_strict" and not r:
        q -= 1
    return q if q <= MAX else None


def ratios(rng, samples):
    values = (0, 1, 2, B - 1, B, B + 1, 2**63 - 1, 2**63, MAX - 2, MAX - 1, MAX)
    yield from product(values, repeat=3)
    # Match the high word, straddle the quotient limit, and vary limb count.
    for _ in range(samples):
        a, b, d = (rng.getrandbits(64) for _ in range(3))
        high = (a * b) >> 64
        yield a, b, d
        yield a, b, high
        yield a, b, high + 1
        yield a, b >> rng.randrange(64), d >> rng.randrange(64)


def powers(rng, samples):
    bases = (0, 1, 10**9 - 1, 10**9, 10**9 + 1, SCALE - 1, SCALE, SCALE + 1, MAX)
    yield from product(bases, (0, 1, 2, 3, 32768, 65535, 65536, MAX), (0,))
    for _ in range(samples):
        # Factors close to one exercise long chains of rounded products.
        yield SCALE - rng.randrange(10**14), rng.randrange(65536), 0
        yield rng.randrange(SCALE + 1), rng.randrange(65536), 0


def fixed(rng, samples, denominator):
    yield from product((0, 1, B, SCALE, MAX - 1, MAX), (0, 1, 890_000_000), (denominator,))
    for _ in range(samples):
        yield rng.getrandbits(64), rng.randrange(890_000_001), denominator


def check(cli, op, cases, denominator=None):
    program = HEADER
    args = "a, b" if op == "pow_scaled" else "a, b, d"
    if denominator:
        # Exercise the optimizer's bounded, constant-divisor path.
        args = f"a, b, {denominator}"
        program += "require b <= 890000000;\n"
    program += f"out.answer = {op}({args});\n"
    with TemporaryDirectory() as tmp:
        source, elf = Path(tmp) / "check.ras", Path(tmp) / "check.so"
        source.write_text(program)
        run([cli, "state", "build", source, "-o", elf], check=True, stdout=DEVNULL)
        machine = Machine(elf.read_bytes())
    passed = denied = 0
    for operands in cases:
        answer = expected(op, *operands)
        tx = machine.simulate(INPUT.pack(*operands))
        error = tx.err() if isinstance(tx, FailedTransactionMetadata) else None
        if error != (REJECT if answer is None else None):
            raise RuntimeError(f"{op}{operands} expected {answer}, error {error}")
        if answer is not None:
            account = dict(tx.post_accounts())[KEY]
            data = OUTPUT.pack(1, answer, MAX, MAX, MAX, MAX)
            if account.data != data or account.owner != PID or account.lamports != BLANK.lamports:
                raise RuntimeError(f"{op}{operands} expected {answer}, got {account}")
            passed += 1
        else:
            denied += 1
        if machine.vm.get_account(KEY) != BLANK:
            raise RuntimeError("simulation changed the base account")
    print(f"{op}({args})   accepted={passed} rejected={denied}")
    return passed + denied


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=DEFAULT_CLI)
    parser.add_argument("--samples", type=int, default=1000, help="random rounds in addition to boundaries")
    args = parser.parse_args()
    if args.samples < 0:
        parser.error("--samples must be nonnegative")
    cli = args.cli.resolve()
    total = 0
    for op in ("muldiv", "muldiv_up", "muldiv_strict"):
        total += check(cli, op, ratios(Random(215), args.samples))
    total += check(cli, "pow_scaled", powers(Random(216), args.samples))
    for op in ("muldiv", "muldiv_up"):
        for d in (10**9, SCALE):
            total += check(cli, op, fixed(Random(217), args.samples, d), d)
    print(f"Verified {total} LiteSVM simulations")


if __name__ == "__main__":
    main()
