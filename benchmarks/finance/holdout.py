"""Replay frozen ELFs on a second seed, independent of published input hashes."""
import argparse
import csv
from hashlib import sha256
from importlib.metadata import version
import json
from pathlib import Path
import platform
import secrets
import subprocess
import sys

from compare import compare
from run import CONTROL, replay, verify


def digest(file):
    return sha256(file.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="directory from prepare.py")
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path, help="new directory")
    parser.add_argument("--seed", type=int, help="reproduce a previous draw")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    work = args.work.resolve()
    source = work / "rootbit/compare"
    oracle = work / "lean-rattle"
    verify(work / "rootbit.so", CONTROL)
    builds = {"rootbit": (work / "rootbit.so").read_bytes(), "raspel": args.candidate.read_bytes()}
    freeze = {name: dict(elf_bytes=len(elf), elf_sha256=sha256(elf).hexdigest())
              for name, elf in builds.items()}
    (out / "freeze.json").write_text(json.dumps(freeze, indent=2) + "\n")
    seed = args.seed if args.seed is not None else secrets.randbits(64)
    if not 0 <= seed < 2**64:
        parser.error("expected an unsigned 64-bit seed")
    bad = (seed + 1) % 2**64
    print(f"Using seeds {seed} and {bad}", flush=True)
    report = dict(python=platform.python_version(), solders=version("solders"),
                  accepted_seed=seed, rejected_seed=bad, inputs={}, **freeze)
    for lane, file, cmd in [
        ("accepted", "full.csv", [source/"full.py", oracle, "--joint", str(seed)]),
        ("rejected", "bad.csv", [source/"reject35.py", oracle, out/"full.csv", str(bad)]),
    ]:
        with (out / file).open("xb") as fp:
            subprocess.run([sys.executable, "-B", *cmd], stdout=fp, check=True)
        report["inputs"][file] = digest(out / file)
        values = []
        for name, elf in builds.items():
            folder = out / name
            folder.mkdir(exist_ok=True)
            result = replay(elf, out/file, folder, lane == "accepted", name == "rootbit",
                            None, archived=False)
            report[name].setdefault("raw_sha256", {})[lane] = result["raw_sha256"]
            with (folder / (lane + ".csv")).open() as fp:
                values.append([int(row["cu"]) for row in csv.DictReader(fp)])
        x, y = values
        report[lane] = dict(aggregate=compare(x, y), operations={
            i // 10_000 + 1: compare(x[i:i + 10_000], y[i:i + 10_000])
            for i in range(0, len(x), 10_000)})
    (out / "paired.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
