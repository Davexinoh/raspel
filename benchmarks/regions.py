"""Reproduce the two changing-wallet proofs in separate CLI processes."""
import argparse
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]


def trial(cli, name, states, regions, retry, epochs):
    p = ROOT / "examples" / name
    with TemporaryDirectory() as tmp:
        d = Path(tmp) / "session"
        snapshot = d / "history.rsession"

        def invoke(op, *args, expected=0):
            params = (*args, d) if op == "init" else (d, *args)
            result = subprocess.run([cli, "session", op, *params], timeout=30, capture_output=True,
                                    text=True, env=dict(os.environ, RASPEL_Z3=str(d / "no-solver")))
            if result.returncode != expected:
                raise RuntimeError(result)
            return result.stdout.strip().splitlines()[-1]

        def start():
            report = invoke("init", "--bounded", "--transition", p/"top-up.rpt", p/"wallet.rpl")
            if f"states={states} regions={regions} " not in report:
                raise RuntimeError(report)

        # Separate session. The same offer is legal without the shop's answer.
        d = Path(tmp) / "control"
        start()
        invoke("advance")
        invoke("step", p/"upgrade.ras")
        d = snapshot.parent
        start()
        invoke("step", p/"order.ras")
        steady = None
        for i in range(1, epochs + 1):
            report = invoke("advance")
            data = snapshot.read_bytes()
            if i == 3:
                steady = data
            if steady is not None and data != steady:
                raise RuntimeError(f"{name}: proof changed after epoch 3 at {i}")
            if i in (1, 3, epochs):
                print(f"{name} epoch={i} snapshot_bytes={len(data)} {report}", flush=True)
        invoke("step", p/"upgrade.ras", expected=1)
        if snapshot.read_bytes() != data:
            raise RuntimeError("denial modified the snapshot")
        print(f"{name} upgrade denied after {epochs} updates. Safe retry accepted.",
              invoke("step", p/retry), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "compiler/target/release/raspelc")
    parser.add_argument("--epochs", type=int, default=1000)
    args = parser.parse_args()
    if args.epochs < 1:
        parser.error("use a positive number of epochs")
    trial(args.cli.resolve(), "zcash", 500_000_001, 9, "deposit.ras", args.epochs)
    trial(args.cli.resolve(), "solana", 1 << 64, 22, "match.ras", args.epochs)
