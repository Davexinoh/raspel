"""Differential checks for guarded floor ratios and explicit overflow policies."""
from pathlib import Path
from random import Random
import subprocess
from tempfile import TemporaryDirectory

from solders.transaction_metadata import FailedTransactionMetadata

from optimizer import CLI, EDGES, HEADER, MAX
from run import INPUT, KEY, Machine, OUTPUT, REJECT

SOURCE = HEADER + f"""
require d > 0;
require a <= d;
require p <= d;
out.a = muldiv(a, b, d);
out.b = muldiv(a, d - p, d);
out.c = muldiv(a, u, d);
out.d = muldiv(a, v, d);
if w > {MAX} - x {{
    out.e = w - ({MAX} - x) - 1;
}} else {{
    out.e = w + x;
}}
if w > {MAX} - x {{
    out.f = {MAX};
}} else {{
    out.f = w + x;
}}
if mode < q {{
    out.f = q - mode;
}}
"""


def cases():
    rng = Random(529)
    for d in EDGES:
        for a in sorted({0, d, d // 2, min(MAX, d + 1)}):
            for p in (0, d, min(MAX, d + 1)):
                for w in EDGES:
                    for x in (MAX - w, min(MAX, MAX - w + 1), MAX):
                        yield (1, a, MAX, d, p, 1, 0, d, w, x)
    for _ in range(5000):
        d = rng.getrandbits(rng.choice((21, 42, 64))) or 1
        a, p = (rng.randrange(d + 1) for _ in range(2))
        b, u, v, w, x, q, mode = (rng.getrandbits(64) for _ in range(7))
        yield (mode, a, b, d, p, q, u, v, w, x)


def expected(mode, a, b, d, p, q, u, v, w, x):
    if d == 0 or a > d or p > d:
        return REJECT
    return (a*b//d, a*(d-p)//d, a*u//d, a*v//d, (w+x) & MAX,
            q-mode if mode < q else min(MAX, w+x))


def main():
    with TemporaryDirectory() as tmp:
        src, elf = Path(tmp) / "guards.ras", Path(tmp) / "guards.so"
        src.write_text(SOURCE)
        subprocess.run([CLI, "state", "build", src, "-o", elf], check=True)
        vm = Machine(elf.read_bytes())
        for count, values in enumerate(cases(), start=1):
            result = vm.simulate(INPUT.pack(*values))
            actual = (result.err() if isinstance(result, FailedTransactionMetadata)
                      else OUTPUT.unpack(dict(result.post_accounts())[KEY].data))
            if actual != expected(*values):
                raise RuntimeError(f"{values}: expected {expected(*values)}, got {actual}")
        print(f"{count} guarded arithmetic checks passed")


if __name__ == "__main__":
    main()
