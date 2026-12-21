"""Measure local CLI latency on fresh synthetic one-release sessions."""
from argparse import ArgumentParser
from pathlib import Path
from statistics import median
from subprocess import run
from tempfile import TemporaryDirectory
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / "compiler/target/release/raspelc"
POLICY = ROOT / "examples/symbolic/eligibility.rpl"
PROGRAM = ROOT / "examples/session/adult.ras"


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("rust", "wasm", "wasm-process"), default="rust")
    backend = parser.parse_args().backend
    samples = {name: [] for name in ("run", "prepare", "commit", "read")}

    def invoke(command, *args):
        start = perf_counter_ns()
        result = run([CLI, "runtime", command, *args], capture_output=True,
                     input=b"19\n" if command == "init" else b"", check=True)
        elapsed = (perf_counter_ns() - start) / 1_000_000
        if command in samples:
            samples[command].append(elapsed)
        expected = b"true\n" if command == "read" else b""
        if result.stdout != expected:
            raise RuntimeError("unexpected runtime output")

    with TemporaryDirectory() as root:
        for i in range(20):
            for mode in ("run", "prepare"):
                path = Path(root) / f"{mode}-{i}"
                invoke("init", "--backend", backend, POLICY, path)
                invoke(mode, path, "first", PROGRAM)
                if mode == "prepare":
                    invoke("commit", path, "first")
                    invoke("read", path, "first", "app_a")
    print(f"backend={backend}")
    for name, values in samples.items():
        print(f"{name:8} n={len(values)} median={median(values):.2f} ms "
              f"max={max(values):.2f} ms")


if __name__ == "__main__":
    main()
