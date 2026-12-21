"""Input generation and bounds for the cross-language native benchmark."""
from pathlib import Path
import re
import runpy
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "benchmarks/native.py"


class BandInputs(unittest.TestCase):
    def test_repeating_offsets_reverse_the_whole_sequence(self):
        prepare = runpy.run_path(str(SCRIPT))["prepare"]
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for period, expected in ((1, [5, 10, 15, 20, 25]),
                                     (2, [5, 11, 15, 21, 25]),
                                     (3, [5, 11, 17, 20, 26])):
                for descending in (False, True):
                    cuts = expected[::-1] if descending else expected
                    prepare(root, "bands", 5, descending, 5, period)
                    rules = (root / "bands.rpl").read_text()
                    source = (root / "bands.ras").read_text()
                    self.assertEqual([int(n) for n in re.findall(r"reading >= (\d+)", rules)], cuts)
                    self.assertEqual([int(n) for n in re.findall(r"pivot >= (\d+)", source)],
                                     [n for n in cuts for _ in range(2)])
                    self.assertEqual(int((root / "period.rs").read_text()), period)

    def test_invalid_periods_rejected_before_building(self):
        # Seven divides INT64_MAX. The unshifted last cut fits, but
        # adding its offset of two would overflow a signed i64.
        maximum = (1 << 63) - 1
        for kernel, stride, period, reason in (
            ("fanout", None, 2, "--period requires --kernel bands"),
            ("bands", 5, 0, "--period"),
            ("bands", 2, 3, "--period"),
            ("bands", 10, 8, "--period"),
            ("bands", maximum // 7, 4, "64-bit"),
        ):
            args = ["--kernel", kernel, "--period", str(period), "--slots", "7"]
            if stride is not None:
                args.extend(["--stride", str(stride)])
            result = subprocess.run(
                [sys.executable, str(SCRIPT), *args],
                capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn(reason, result.stderr)
