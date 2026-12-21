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

    def test_precomputed_tables_preserve_output_order_and_unsigned_width(self):
        prepare = runpy.run_path(str(SCRIPT))["prepare"]
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for largest, bits in ((255, 8), (256, 16), (65535, 16), (65536, 32),
                                  (2**32 - 1, 32), (2**32, 64), (2**63 - 1, 64)):
                self.assertEqual(prepare(root, "bands", 1, False, largest, 1, True), bits)
                self.assertEqual((root / "cuts.h").read_text().strip(),
                                 f"static const uint{bits}_t CUTS[SLOTS] = {{{largest}}};")
                self.assertEqual((root / "cuts.rs").read_text().strip(),
                                 f"static CUTS: [u{bits}; SLOTS] = [{largest}];")
            # The maximum can be first. Reversing the odd-length
            # pattern must also reverse its periodic offsets.
            self.assertEqual(prepare(root, "bands", 5, True, 51, 3, True), 16)
            for path in ("cuts.h", "cuts.rs"):
                self.assertIn("256, 204, 155, 103, 51", (root / path).read_text())

    def test_table_baselines_are_specific_to_bands(self):
        for args in ([], ["--kernel", "fanout"]):
            result = subprocess.run([sys.executable, str(SCRIPT), "--tables", *args],
                                    capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 2)
            self.assertIn("--tables requires --kernel bands", result.stderr)
