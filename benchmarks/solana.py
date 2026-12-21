"""Find the privacy boundary for a higher quote in the offline Solana example."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / "examples/solana"
CLI = ROOT / "compiler/target/release/raspelc"


def quote(extra):
    # This is a comparison of separate policies. Never change a trusted
    # price, reset a live wallet or discard a transcript between requests.
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        state = root / "session"

        def adjusted(name):
            source = (EXAMPLE / name).read_text()
            for base in (1_000_000_000, 1_050_000_000):
                old = str(base + 10_000_000)
                if source.count(old) != 1:
                    raise ValueError(f"unexpected price template in {name}")
                source = source.replace(old, str(base + extra))
            path = root / name
            path.write_text(source)
            return path

        def check(*args, expected=0):
            result = subprocess.run([CLI, "session", *args], timeout=30, capture_output=True,
                                    text=True, env=dict(os.environ, RASPEL_Z3=str(root/"no-solver")))
            if result.returncode != expected:
                raise RuntimeError(result)
            return result.stdout.splitlines()[0]

        check("init", "--bounded", "--transition", EXAMPLE/"top-up.rpt", adjusted("wallet.rpl"), state)
        check("step", state, EXAMPLE/"order.ras")
        check("advance", state)
        # Between 1 and 50 million extra lamports the two possible bands
        # are disjoint. Each contains exactly 'extra' distinct amounts.
        support = 2 * extra
        decision = check("step", state, adjusted("upgrade.ras"), expected=int(support < 50_000_000))
        print(f"1.{extra:09d} SOL   yes/no support={support:,}   {decision}")


if __name__ == "__main__":
    for delta in (10_000_000, 24_999_999, 25_000_000, 25_000_001):
        quote(delta)
