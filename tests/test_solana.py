"""Offline Solana adapter and changing-input Rust wallet checks."""
import io
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / "examples/solana"
DEMO = EXAMPLE / "demo.py"
adapter = runpy.run_path(str(DEMO))
BEFORE = (EXAMPLE / "before.json").read_bytes()
AFTER = (EXAMPLE / "after.json").read_bytes()


class BalanceAdapter(unittest.TestCase):
    def test_exact_lamports_and_checked_reserve(self):
        reserve = adapter["BASE_RESERVE"]
        for expected in (0, 2**53 + 1, 2**63 - 1):
            raw = BEFORE.replace(b"1030000000", str(reserve + expected).encode())
            raw = raw.replace(b'"slot":100', b'"slot":18446744073709551615,"apiVersion":"4.3.2"')
            self.assertEqual(adapter["snapshot"](raw, 1), (2**64 - 1, expected))

    def test_malformed_or_out_of_range_replies(self):
        for value in (b"true", b"null", b'"1030000000"', b"-1", b"1e9", b"1030000000.0",
                      b"NaN", b"9999999", str(2**63 + adapter["BASE_RESERVE"]).encode(),
                      str(2**64).encode()):
            with self.subTest(value=value), self.assertRaises(ValueError):
                adapter["snapshot"](BEFORE.replace(b"1030000000", value), 1)
        for old, new in [(b'"slot":100', b'"slot":-1'), (b'"slot":100', b'"slot":18446744073709551616'),
                         (b'"id":1', b'"id":true'), (b'"result"', b'"error"'),
                         (b'"value"', b'"value":1,"value"'), (b'"2.0"', b'"1.0"')]:
            with self.subTest(new=new), self.assertRaises(ValueError):
                adapter["snapshot"](BEFORE.replace(old, new), 1)

    def test_pair_requires_two_ordered_samples_and_a_valid_transition(self):
        self.assertEqual(adapter["inputs"](io.BytesIO(BEFORE + AFTER)), (1020000000, 1070000000))
        for raw in (AFTER + BEFORE, BEFORE, BEFORE + AFTER + AFTER,
                    BEFORE + AFTER.replace(b":101", b":100"),
                    BEFORE + AFTER.replace(b"1080000000", b"1000000000")):
            with self.assertRaises(ValueError):
                adapter["inputs"](io.BytesIO(raw))


@unittest.skipUnless(os.name == "posix" and shutil.which("cargo"), "requires Unix and Cargo")
class SolanaWallet(unittest.TestCase):
    def test_real_bounded_runtime_with_and_without_the_private_hold(self):
        with tempfile.TemporaryDirectory() as directory:
            cli = os.environ.get("RASPELC")
            if not cli:
                subprocess.run(["cargo", "build", "--quiet", "--locked", "--offline",
                                "--manifest-path", ROOT / "compiler/Cargo.toml",
                                "--target-dir", directory], check=True)
                cli = str(Path(directory) / "debug/raspelc")
            env = dict(os.environ, RASPELC=cli, RASPEL_Z3=str(Path(directory) / "no-solver"))
            for args, data, expected in [([], None, "false"), (["--stdin", "--no-hold"], BEFORE + AFTER, "true")]:
                result = subprocess.run([sys.executable, DEMO, *args], env=env, input=data,
                                        capture_output=True, timeout=30)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.decode().split(), [
                    "Shop", "1.00", "SOL", expected, "Partner", "1.01", "SOL", "blocked",
                    "Partner", "1.00", "SOL", "true"])
                self.assertEqual(result.stderr, b"")
