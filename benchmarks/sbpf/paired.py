"""Run identical account-free predicates in Raspel and a local Rootbit checkout."""
import argparse
import hashlib
import json
from pathlib import Path
from random import Random
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory

from run import ROOT, measure, version

PIN = "ec5fd4d5fce63b28d5b73841d6b2885266edd277"
SEED = 1701
LIMIT = 2_000_000_000
MASK = (1 << 64) - 1
# Each condition is defined on all 64-bit patterns. A nonnegative band
# has identical membership under i64 and u64, even with bit 63 set.
CASES = [
    ("tag", ["tag"], ["tag == 7"]),
    ("match", ["left", "right"], ["left == right"]),
    ("different", ["left", "right"], ["left != right"]),
    ("band", ["amount"], [f"amount >= {LIMIT//2}", f"amount <= {LIMIT}"]),
    ("batch", list("abcdefghij"), [f"{a} == {b}" for a, b in zip("acegi", "bdfhj")]),
]


def calls(name):
    random = Random(SEED)
    good = None
    for i in range(1024):
        edge = [0, 1, (1 << 63) - 1, 1 << 63, MASK]
        x = edge[i] if i < len(edge) else random.getrandbits(64)
        same = i % 2 == 0
        if name == "tag":
            values = [7 if same else x]
            ok = values[0] == 7
        elif name == "band":
            bounds = [LIMIT//2-1, LIMIT//2, LIMIT, LIMIT+1, 1<<63, MASK]
            amount = bounds[i] if i < len(bounds) else (random.randint(LIMIT//2, LIMIT) if same else x)
            values = [amount]
            ok = LIMIT//2 <= amount <= LIMIT
        else:
            count = 5 if name == "batch" else 1
            values = []
            for pair in range(count):
                a = x if pair == 0 else random.getrandbits(64)
                b = a if same or pair != (i // 2) % count else a ^ (1 << (i//2 % 64))
                values.extend([a, b])
            ok = values[::2] == values[1::2]
            if name == "different":
                ok = not ok
        data = struct.pack("<" + "Q" * len(values), *values)
        if ok:
            good = data
        yield "accept" if ok else "reject", data, False
    for bad in (b"", good[:-1], good + b"\x00", good + bytes(8)):
        yield "malformed", bad, False
    yield "malformed", good, True


def trial(rb, compiler):
    rev = subprocess.check_output(["git", "-C", rb, "rev-parse", "HEAD"], text=True).strip()
    if rev != PIN or subprocess.check_output(["git", "-C", rb, "status", "--porcelain"]):
        raise ValueError(f"use a clean Rootbit checkout at {PIN}")
    results = []
    with TemporaryDirectory() as tmp:
        d = Path(tmp)
        for name, fields, checks in CASES:
            policy, source, other = [d / f"{name}.{ext}" for ext in ("rpl", "ras", "root")]
            inputs = "".join(f"input {x}: Int;\n" for x in fields)
            policy.write_text(inputs + "observer chain budget 0;\n" +
                              "".join(f"knows chain {x};\n" for x in fields))
            source.write_text(inputs + "reveal " + " && ".join(checks) + " to chain;\n")
            other.write_text("program gate\ninput " + " ".join(x + ":u64" for x in fields)
                             + "\n" + "".join(f"require {x}\n" for x in checks) + "accept\n")
            rootbit = [sys.executable, "-B", rb / "rootbit.py", "build", other, "--compact-errors"]
            vectors = list(calls(name))
            for target, command in [
                ("raspel", [compiler, "sbpf", policy, source]),
                ("rootbit-compact", rootbit),
                ("rootbit-fused", rootbit + ["--fast-returns", "--fused"]),
            ]:
                out = d / f"{name}-{target}.so"
                subprocess.run([*command, "-o", out], check=True, stdout=subprocess.DEVNULL,
                               cwd=d, timeout=60)
                elf = out.read_bytes()
                units = measure(elf, vectors)
                results.append(dict(case=name, compiler=target, bytes=len(elf),
                                    sha256=hashlib.sha256(elf).hexdigest(), cu=units))
    return dict(rootbit=PIN, solders=version("solders"), seed=SEED, results=results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rootbit", type=Path, help="local trusted Rootbit checkout")
    parser.add_argument("--compiler", type=Path, default=ROOT / "compiler/target/release/raspelc")
    args = parser.parse_args()
    print(json.dumps(trial(args.rootbit.resolve(), args.compiler.resolve()), indent=2))
