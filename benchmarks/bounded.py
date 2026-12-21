"""Check exact lifetime accounting and serialized summary size across processes."""
from argparse import ArgumentParser
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / "compiler/target/release/raspelc"


def trial(cli, budget):
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        session = root / "state"
        snapshot = session / "history.rsession"
        env = dict(os.environ, RASPEL_Z3=str(root/"no-solver"))

        def invoke(*args, code=0):
            result = subprocess.run([cli, "session", *args], capture_output=True, text=True,
                                    env=env, timeout=30)
            if result.returncode != code:
                raise RuntimeError(result)
            return result.stdout

        rules, edge, source = (root / f for f in ("meter.rpl", "edge.rpt", "signal.ras"))
        rules.write_text(f"""input x: Bool; input y: Bool; observer app budget {budget};
allow app x; preserve app y; retain app 2 values of y;""")
        edge.write_text("assume true;")
        source.write_text("input x: Bool; reveal x to app;")
        invoke("init", "--bounded", "--transition", edge, rules, session)
        for i in range(1, budget + 1):
            invoke("step", session, source)
            report = invoke("advance", session)
            if f"representatives=1 max_transcripts={1 << i} " not in report:
                raise RuntimeError(report)
            if i in (1, 8, 16, 32, 64, budget):
                print(f"bits={i} snapshot_bytes={snapshot.stat().st_size} {report.strip()}", flush=True)
        before = snapshot.read_bytes()
        invoke("step", session, source, code=1)
        if snapshot.read_bytes() != before:
            raise RuntimeError("history changed on denial")
        print(f"Bit {budget+1} denied. Snapshot unchanged.")


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default=CLI, type=Path)
    parser.add_argument("--bits", default=100, type=int)
    args = parser.parse_args()
    if not 1 <= args.bits <= 126:
        parser.error("choose 1 to 126 so even the rejected width fits in u128")
    trial(args.cli.resolve(), args.bits)
