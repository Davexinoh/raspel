"""Seeded differential checks for public-state lowering and register allocation.

Run in the benchmark venv with python benchmarks/finance/optimizer.py.
The first mismatch prints the full program, inputs and prior account.
"""
import argparse
from pathlib import Path
import random
import subprocess
from tempfile import TemporaryDirectory

from solders.account import Account
from solders.transaction_metadata import FailedTransactionMetadata

from run import BLANK, INPUT, KEY, Machine, OUTPUT, PID, REJECT

CLI = Path(__file__).resolve().parents[2] / "compiler/target/release/raspelc"
MAX = 2**64 - 1
EDGES = (0, 1, 2, 17, 2**21 - 1, 2**32, 2**42 - 1, 2**42, 2**63, MAX - 1, MAX)
HEADER = ("".join(f"public input {name}: U64;\n" for name in "mode a b d p q u v w x".split())
          + "public account out mut owned { a: U64; b: U64; c: U64; d: U64; e: U64; f: U64; }\n")


def pressure(rng):
    # More simultaneously live words than spare registers. Branch-local
    # bindings reuse names in siblings, while outer words survive helper calls.
    values = ["u", "v", "w", "x", "p", "q", "out.a", "out.d", "out.f", str(rng.choice(EDGES))]
    rng.shuffle(values)
    names = [f"t{i}" for i in range(len(values))]
    declarations = "".join(f"let {name} = {val};\n" for name, val in zip(names, values))
    rng.shuffle(names)
    i, j, k, l, m, n, o, s, t, z = names
    f = rng.choice(("muldiv", "muldiv_up", "muldiv_strict"))
    g = rng.choice(("muldiv", "muldiv_up"))
    check = rng.choice(("+", "-", "*", "/", "%"))
    cmp = rng.choice(("<", "<=", ">", ">=", "==", "!="))
    return HEADER + declarations + f"""
var acc = {i};
if mode == 0 {{
    require d > 0;
    require a <= d;
    let local = muldiv(a, b, d);
    acc = local + ({j} % 7);
    out.a = muldiv(a, {m}, d);
}} else if mode == 1 {{
    let local = {f}({j}, {k}, d);
    acc = local % 97 + {g}(a, b, d);
    out.a = {f}(a, {g}(b, p, d), q);
}} else if mode == 2 {{
    let local = {l} {check} {n};
    if local {cmp} {m} {{
        let sibling = {o} % 100;
        acc = sibling + local;
    }} else {{
        let sibling = {s} % 100;
        acc = sibling + {z};
    }}
    out.a = local;
}} else if mode == 3 {{
    let local = {i} % 997 + ({j} % 991 + ({k} % 983 + ({l} % 977 + ({m} % 971 + {n} % 967))));
    acc = local + {f}(p, q, d);
    out.a = pow_scaled({o} % 1000000000000000001, {s} % 32);
}} else {{
    if mode == 4 {{
        require p < d;
        acc = muldiv(p, {t}, d);
    }} else {{
        acc = muldiv(p, {z}, d);
    }}
    out.a = {n} % 101;
}}
out.b = acc;
out.c = ({i} % 997 + {j} % 991) * ({k} % 983 + {l} % 977);
out.d = ({m} % 971 + {n} % 967) + ({o} % 953 + {s} % 947);
out.e = out.a % 937 + out.b % 929 + ({t} % 919 + {z} % 911);
out.f = out.d % 907 + (out.e % 887 + ({k} % 883 + ({i} % 881 + ({o} % 877 + {m} % 863))));
"""


def joins(rng):
    # A dead result can still trap. A successful write must survive subsequent
    # calls, and a guard on one branch cannot justify its sibling or the join.
    a, b, c = rng.sample(["p", "q", "u", "v", "w", "x"], 3)
    unused = rng.choice((f"{a} + {b}", f"{a} - {b}", f"{a} * {b}", f"{a} / {b}",
                         f"{a} % {b}", f"muldiv_strict({a}, {b}, {c})"))
    return HEADER + f"""
var carry = out.a;
let saved = out.b;
if mode < 3 {{
    require d > 0;
    require a <= d;
    let temp = muldiv(a, b, d);
    out.a = temp;
    if mode == 1 {{
        carry = saved;
        out.b = {c};
    }}
}} else {{
    let temp = {rng.choice(EDGES)};
    out.a = temp;
    if mode == 4 {{
        carry = out.a;
        out.b = {b};
    }}
}}
let unused = {unused};
out.c = out.b;
out.b = muldiv(a, b, d);
out.d = carry;
out.e = saved;
out.f = out.a;
"""


def rows(rng):
    for mode in range(6):
        for category in range(3):
            if category == 0:
                words = [rng.randrange(1, 100) for _ in range(15)]
                words[2] += 100
            elif category == 1:
                words = [rng.choice(EDGES) for _ in range(15)]
            else:
                words = [rng.getrandbits(64) for _ in range(15)]
                if mode == 0:
                    words[2] = rng.choice((2**42 - 1, 2**42, MAX))
                    words[0] = rng.randrange(words[2] + 1)
            yield (mode, *words[:9]), tuple(words[9:])


def check(cli, src, vm, inputs, prior):
    host = subprocess.run([cli, "state", "eval", src], capture_output=True, text=True, timeout=10,
                          input=" ".join(map(str, inputs + prior)))
    if host.returncode not in (0, 1):
        raise RuntimeError(host)
    initial = Account(BLANK.lamports, OUTPUT.pack(*prior), PID, False, BLANK.rent_epoch)
    vm.vm.set_account(KEY, initial)
    result = vm.simulate(INPUT.pack(*inputs))
    if isinstance(result, FailedTransactionMetadata):
        actual = result.err()
    else:
        actual = OUTPUT.unpack(dict(result.post_accounts())[KEY].data)
    expected = REJECT if host.returncode else tuple(map(int, host.stdout.split()))
    if actual != expected or vm.vm.get_account(KEY) != initial:
        raise RuntimeError(f"inputs={inputs} prior={prior}\nhost={expected} VM={actual} "
                           f"logs={result.meta().logs()}")
    return host.returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=CLI)
    parser.add_argument("--seed", type=int, default=350038)
    parser.add_argument("--programs", type=int, default=80)
    args = parser.parse_args()
    rng = random.Random(args.seed)
    counts = [0, 0]
    with TemporaryDirectory() as tmp:
        src = Path(tmp) / "program.ras"
        for index in range(args.programs):
            src.write_text(joins(rng) if index % 4 == 3 else pressure(rng))
            elf = Path(tmp) / f"{index}.so"
            try:
                subprocess.run([args.compiler, "state", "build", src, "-o", elf], check=True,
                               stdout=subprocess.DEVNULL, timeout=10)
                vm = Machine(elf.read_bytes())
                for inputs, prior in rows(rng):
                    counts[check(args.compiler, src, vm, inputs, prior)] += 1
            except Exception as error:
                raise RuntimeError(f"seed={args.seed} program={index}\n{src.read_text()}") from error
    print(f"seed={args.seed} programs={args.programs} calls={sum(counts)} "
          f"accepted={counts[0]} rejected={counts[1]}")


if __name__ == "__main__":
    main()
