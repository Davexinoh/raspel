"""End-to-end disclosure and delivery benchmark with a real local listener."""
from argparse import ArgumentParser
from math import ceil
import json
import os
from pathlib import Path
import platform
import socket
from statistics import median
from subprocess import run
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "examples/effects"
DEFAULT = ROOT / "compiler/target/release/raspelc"


def trial(cli, backend, high):
    """All timers include CLI startup. Verify every outcome outside timing."""
    values = {}
    with TemporaryDirectory(dir="/tmp") as tmp, socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as peer:
        path = str(Path(tmp) / "alarm.sock")
        peer.bind(path)
        peer.setblocking(False)
        state = Path(tmp) / "state"
        alarm = EXAMPLES / "alarm.ras"
        alternate = Path(tmp) / "equivalent.ras"
        alternate.write_text("input temperature: Int; emit !(temperature < 40) to operator via alarm;")
        grant = ("--grant", "alarm")
        data = b"45\ntrue\n" if high else b"10\nfalse\n"
        frame = b"\x02" if high else b"\x01"

        def invoke(label, *args, code=0, receive=False, marker=b""):
            start = perf_counter_ns()
            result = run([cli, "runtime", *args], capture_output=True, timeout=20,
                         input=data if args[0] == "init" else b"")
            elapsed = perf_counter_ns() - start
            if label:
                values[label] = elapsed / 1_000_000
            if result.returncode != code or result.stdout or marker not in result.stderr:
                raise RuntimeError((backend, label, result))
            if receive and peer.recv(64) != frame:
                raise RuntimeError(f"{label} sent the wrong payload")
            try:
                peer.recv(64)
            except BlockingIOError:
                return
            raise RuntimeError(f"{label} sent an unexpected datagram")

        def initialize():
            invoke(None, "init", "--backend", backend, "--socket", "alarm", path,
                   EXAMPLES / "temperature.rpl", state)

        initialize()
        invoke("denied_guard", "run", state, "bad", EXAMPLES / "leak.ras", *grant,
               code=1, marker=b"DENIED")
        invoke("prepare", "prepare", state, "first", alarm, *grant)
        invoke("commit", "commit", state, "first", *grant, receive=True)
        invoke("replay_id", "run", state, "first", alarm, *grant, marker=b"submitted")
        invoke("repeat_source", "run", state, "second", alarm, *grant, receive=True)
        invoke("denied_quota", "run", state, "third", alarm, *grant, code=1,
               marker=b"limit exhausted")
        invoke(None, "status", state, marker=b"charged=2 limit=2")

        # Same policy, fact and history depth. Different syntax needs a proof.
        state = Path(tmp) / "other"
        initialize()
        invoke("first_run", "run", state, "first", alarm, *grant, receive=True)
        invoke("equivalent_source", "run", state, "second", alternate, *grant, receive=True)
        invoke(None, "status", state, marker=b"charged=2 limit=2")
    return values


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=DEFAULT)
    parser.add_argument("--samples", type=int, default=20)
    parser.add_argument("--json", type=Path, help="write metadata and all raw milliseconds")
    parser.add_argument("--backend", action="append", choices=("rust", "wasm", "wasm-process"))
    args = parser.parse_args()
    default = ["rust", "wasm"] + (["wasm-process"] if sys.platform == "darwin" else [])
    backends = args.backend or default
    if args.samples < 1 or len(set(backends)) != len(backends):
        parser.error("choose a positive sample count and distinct backends")

    results = {name: [] for name in backends}
    # One warm-up per backend. Rotate order to avoid always running one first.
    for index in range(-1, args.samples):
        start = index % len(backends)
        for name in backends[start:] + backends[:start]:
            values = trial(args.cli.resolve(), name, index % 2 == 0)
            if index >= 0:
                results[name].append(values)
    print("backend         phase                n   median_ms     p95_ms")
    for name, trials in results.items():
        for phase in trials[0]:
            times = sorted(row[phase] for row in trials)
            print(f"{name:15} {phase:18} {len(times):3} {median(times):11.2f} "
                  f"{times[ceil(0.95 * len(times)) - 1]:10.2f}")
    if args.json:
        def version(*cmd):
            return run(cmd, capture_output=True, text=True, check=True).stdout.strip()
        info = {"os": platform.platform(), "python": platform.python_version(),
                "rust": version("rustc", "-V"), "z3": version(os.getenv("RASPEL_Z3", "z3"), "-version"),
                "warmups": 1, "units": "ms", "samples": results}
        args.json.write_text(json.dumps(info, indent=2) + "\n")


if __name__ == "__main__":
    main()
