"""Fetch pinned public source files via Git and reproduce both oracle corpora."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

from run import CONTROL, VECTORS, verify

ROOTBIT = "ec5fd4d5fce63b28d5b73841d6b2885266edd277"
RATTLE = "d9db05979dbe443e50ad96aaa45c0f5a1b36365a"
FREEZE = "16c376bf97ed00a63766dada44e382de2f67076956602d974d54b4b8e2daa050"


def fetch(folder, repo, commit, *paths):
    subprocess.run(["git", "init", "--quiet", folder], check=True)
    git = ["git", "-C", folder]
    url = f"https://github.com/{repo}.git"
    subprocess.run([*git, "fetch", "--depth=1", "--filter=blob:none",
                    url, commit], check=True)
    # Batch just the selected source blobs instead of fetching one per request.
    tree = subprocess.check_output([*git, "ls-tree", "-r", commit, "--", *paths])
    blobs = b"".join(line.split()[2] + b"\n" for line in tree.splitlines())
    subprocess.run([*git, "fetch", "--no-write-fetch-head", "--no-tags", "--stdin", url],
                   input=blobs, check=True)
    subprocess.run([*git, "checkout", commit, "--", *paths], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="fresh output directory")
    work = parser.parse_args().work.resolve()
    work.mkdir(parents=True, exist_ok=False)
    source = work / "rootbit"
    compare = source / "compare"
    oracle = work / "lean-rattle"
    fetch(source, "SrMessiSOL/rootbit", ROOTBIT, "rb", "rootbit.py", "compare/freeze35.json",
          "compare/full.root", "compare/full.py", "compare/reject35.py")
    fetch(oracle, "Lean-Client/lean-rattle", RATTLE, "vectors/generate.py", "vectors/oracle.py")
    freeze = compare / "freeze35.json"
    verify(freeze, FREEZE)
    hashes = json.loads(freeze.read_text())["sha256"]
    for name in ("generate", "oracle"):
        verify(oracle / "vectors" / f"{name}.py", hashes[name])
    verify(compare / "full.py", hashes["generator"])
    verify(compare / "reject35.py", "d97d3b5e30204911c7939dcef5ebe0256268c1078bac492de135062f13a75678")
    py = [sys.executable, "-B"]
    subprocess.run([*py, "rootbit.py", "--compact-errors", "--range-opt", "compare/full.root",
                    "-o", work / "rootbit.so"], check=True, cwd=source)
    verify(work / "rootbit.so", hashes["rootbit"])
    verify(work / "rootbit.so", CONTROL)
    for name, args in (("full.csv", ["full.py", oracle, "--joint", "350035"]),
                       ("bad.csv", ["reject35.py", oracle, work / "full.csv", "350036"])):
        with (work / name).open("xb") as out:
            subprocess.run([*py, *args], cwd=compare, stdout=out, check=True)
        verify(work / name, VECTORS[name])
        print(f"{name} verified {VECTORS[name]}", flush=True)


if __name__ == "__main__":
    main()
