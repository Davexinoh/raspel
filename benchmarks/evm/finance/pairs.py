"""Audit paired execution costs and report counts independently of the VM."""
from collections import Counter
import csv
from hashlib import sha256
import json
from pathlib import Path
import sys


def check(folder):
    report = json.loads((folder / "summary.json").read_text())
    for lane in ("accepted", "rejected"):
        path = folder / (lane + ".csv")
        if sha256(path.read_bytes()).hexdigest() != report[lane]["rawSHA256"]:
            raise ValueError(f"unexpected digest for {path}")
        counts = {name: Counter() for name in ("solidity", "vyper")}
        totals = {k: [] for k in ("raspel", *counts)}
        size = report["casesPerOperation"]
        with path.open() as stream:
            for i, row in enumerate(csv.DictReader(stream)):
                if (int(row["operation"]) - 1, int(row["case"])) != divmod(i, size):
                    raise ValueError(f"misaligned row {i} in {path}")
                for name, values in totals.items():
                    values.append(int(row[name]))
                for name, counter in counts.items():
                    delta = totals["raspel"][-1] - totals[name][-1]
                    counter["lower" if delta < 0 else "higher" if delta > 0 else "equal"] += 1
        for name, values in totals.items():
            if len(values) != 14 * size:
                raise ValueError(f"incomplete {path}")
            for op in range(15):
                group = sorted(values[(op-1)*size:op*size] if op else values)
                stats = (report[lane]["operations"][str(op)] if op else report[lane]["aggregate"])[name]
                n = len(group)
                if stats != dict(count=n, total=sum(group), mean=sum(group)/n,
                                 minimum=group[0], maximum=group[-1], p95=group[(95*n-1)//100]):
                    raise ValueError(f"inconsistent {lane} operation {op}, {name}")
        for name, counter in counts.items():
            print(f"{folder.name} {lane} vs {name}   Raspel gas lower / equal / higher   "
                  f"{counter['lower']} / {counter['equal']} / {counter['higher']}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: python3 pairs.py RESULTS [RESULTS ...]")
    for arg in sys.argv[1:]:
        check(Path(arg))
