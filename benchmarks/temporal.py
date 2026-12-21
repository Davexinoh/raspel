"""Compare temporal admission with an optional previous full-replay binary.

Each invocation uses a fresh process. Timings include snapshot I/O, solver
startup when needed, evaluation and commit. Reads and initialization are
checked separately. The last operation of each history supplies one sample.
"""
from argparse import ArgumentParser
from collections import defaultdict
from pathlib import Path
from statistics import median
from subprocess import run
from tempfile import TemporaryDirectory
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[1]
DEFAULT = ROOT / "compiler/target/release/raspelc"
RULES = """input signal: Bool; input secret: Bool;
observer app budget 1; allow app signal; retain app 2 values of secret;"""
EDGES = {"stable": "assume next_signal == prev_signal;",
         "inverted": "assume next_signal != prev_signal;",
         "fresh": "assume true;"}


def invoke(cli, *args, data="", code=0, output=""):
    start = perf_counter_ns()
    result = run([cli, "runtime", *args], input=data, capture_output=True, text=True, timeout=30)
    elapsed = (perf_counter_ns() - start) / 1e6
    if result.returncode != code or result.stdout != output:
        raise RuntimeError((result, code, output))
    return elapsed, result.stderr


def trial(cli, case, epochs, initial, incremental):
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        state = root / "state"
        edge, policy, source = root / "step.rpt", root / "rules.rpl", root / "answer.ras"
        edge.write_text(EDGES[case])
        policy.write_text(RULES)
        source.write_text("input signal: Bool; reveal signal to app;")
        signal = initial
        record = lambda: str(signal).lower() + "\n"
        invoke(cli, "init", "--transition", edge, policy, state, data=record() + "true\n")
        invoke(cli, "run", state, "seed", source)
        for epoch in range(epochs):
            if case == "inverted":
                signal = not signal
            advance, _ = invoke(cli, "advance", state, str(epoch), data=record() + "false\n")
            denied = case == "fresh"
            snapshot = state / "state.rruntime"
            before = snapshot.read_bytes() if denied else None
            release, _ = invoke(cli, "run", state, str(epoch), source, code=int(denied))
            if denied and snapshot.read_bytes() != before:
                raise RuntimeError("denial mutated the snapshot")
            invoke(cli, "read", state, str(epoch), "app",
                   code=2 if denied else 0, output="" if denied else record())
        invoke(cli, "read", state, "seed", "app", output=str(initial).lower() + "\n")
        _, status = invoke(cli, "status", state)
        reused = 0 if case == "fresh" else epochs
        if f"epoch={epochs}" not in status or f"committed={1 + reused} " not in status:
            raise RuntimeError(status)
        if incremental and f"retained=1 reused={reused}\n" not in status:
            raise RuntimeError(status)
        return advance, release


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=DEFAULT)
    parser.add_argument("--reference", type=Path, help="Full replay binary from 69ba809")
    parser.add_argument("--epochs", type=int, default=16)
    parser.add_argument("--samples", type=int, default=3)
    args = parser.parse_args()
    if min(args.samples, args.epochs) < 1:
        parser.error("positive epochs and samples required")
    modes = [("incremental", args.cli.resolve())]
    if args.reference:
        modes.append(("replay", args.reference.resolve()))
    print(f"epoch={args.epochs} samples={args.samples} median milliseconds, last step")
    for case in EDGES:
        times = defaultdict(list)
        for i in range(args.samples):
            for name, cli in modes[::1 if i % 2 == 0 else -1]:
                times[name].append(trial(cli, case, args.epochs, bool(i % 2), name == "incremental"))
        for name, results in times.items():
            advance, release = map(median, zip(*results))
            print(f"{case:9} {name:12} advance={advance:.2f} release={release:.2f}", flush=True)


if __name__ == "__main__":
    main()
