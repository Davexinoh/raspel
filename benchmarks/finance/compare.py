"""Pair complete, independently checked result files by operation and case."""
import argparse
import csv
import json
from pathlib import Path

from run import CONTROL, RESULTS, VECTORS, statistics, verify


def load(folder, implementation):
    summary = json.loads((folder / "summary.json").read_text())
    abi = json.loads((folder / "abi.json").read_text())
    control = implementation == "rootbit"
    if (summary["implementation"] != implementation or summary["sample_per_operation"] is not None
            or summary["inputs"] != VECTORS or abi["elf_sha256"] != summary["elf_sha256"]
            or (control and summary["elf_sha256"] != CONTROL)):
        raise ValueError(f"wrong or incomplete replay in {folder}")
    tables = {}
    for lane in RESULTS:
        path = folder / (lane + ".csv")
        verify(path, summary[lane]["raw_sha256"])
        if control:
            verify(path, RESULTS[lane])
        values = []
        with path.open() as fp:
            for i, row in enumerate(csv.DictReader(fp)):
                if (int(row["operation"]) - 1, int(row["case"])) != divmod(i, 10_000):
                    raise ValueError(f"unexpected case in {path}")
                if lane == "accepted":
                    if row["impl"] != implementation or int(row["bytes"]) != summary["elf_bytes"]:
                        raise ValueError(f"wrong build in {path}")
                elif row["status"] != "1":
                    raise ValueError(f"unexpected status in {path}")
                values.append(int(row["cu"]))
        if len(values) != 140_000 or min(values) <= 0:
            raise ValueError(f"invalid result count or CU in {path}")
        tables[lane] = values
    return summary, tables, abi["tests"]


def compare(control, candidate):
    wins = sum(x < y for x, y in zip(candidate, control))
    ties = sum(x == y for x, y in zip(candidate, control))
    return dict(rootbit=statistics(control), raspel=statistics(candidate),
                raspel_lower=wins, equal=ties, raspel_higher=len(control) - wins - ties,
                raspel_mean_cu_change_percent=round(100 * (sum(candidate) / sum(control) - 1), 6))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("control", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    a, control, tests = load(args.control, "rootbit")
    b, candidate, other = load(args.candidate, "raspel")
    if a["solders"] != b["solders"] or a["python"] != b["python"] or tests != other or not tests:
        raise ValueError("unmatched environments or ABI tests")
    report = dict(solders=a["solders"], python=a["python"], inputs=VECTORS,
                  abi_cases=len(tests), accepted_seed=350035, rejected_seed=350036)
    for info in (a, b):
        report[info["implementation"]] = dict(elf_bytes=info["elf_bytes"],
            elf_sha256=info["elf_sha256"], raw_sha256={k: info[k]["raw_sha256"] for k in RESULTS})
    for lane in RESULTS:
        x, y = control[lane], candidate[lane]
        report[lane] = dict(aggregate=compare(x, y), operations={
            i // 10_000 + 1: compare(x[i:i + 10_000], y[i:i + 10_000])
            for i in range(0, len(x), 10_000)})
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
