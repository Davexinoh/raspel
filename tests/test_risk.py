from fractions import Fraction as F
from itertools import product
from math import log2
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from check import join
from raspel import Model, initialize, run
from risk import measure
from test_core import partitions


ROOT = Path(__file__).resolve().parents[1]
NOISY = (ROOT / "examples/noisy.rsp").read_text()
RARE = (ROOT / "examples/rare.rsp").read_text()


class Probabilities(TestCase):
    def test_combined_measurements_raise_peak_without_raising_guess(self):
        m = Model(NOISY)
        b, s = m.initial["meter"], m.views["home"]
        x, y = m.views["first"], m.views["second"]
        first = measure(m.weights, b, x, s)
        both = measure(m.weights, b, join(x, y), s)
        self.assertEqual((first.prior, first.posterior), (F(1, 2), F(3, 4)))
        self.assertEqual((first.lift, both.lift), (F(3, 2), F(9, 5)))
        self.assertEqual(first.guess_after, both.guess_after)
        self.assertEqual(both.guess_after, F(3, 4))
        self.assertAlmostEqual(first.information, 0.1887218755)
        self.assertAlmostEqual(both.information, 0.3318777540)

    def test_cross_session_risk_denial_and_replay(self):
        with TemporaryDirectory() as folder:
            db = Path(folder) / "noisy.sqlite"
            initialize(db, NOISY)
            event = ("first", ["meter"])
            self.assertTrue(run(db, event)[0])
            before = run(db)
            self.assertTrue(run(db, event)[0])
            self.assertEqual(before, run(db))
            ok, report = run(db, ("second", ["display"]))
            self.assertFalse(ok)
            self.assertEqual(report.count("DENY"), 1)
            self.assertIn("DENY max_lift home", report)
            self.assertIn("max lift 9/5", report)
            self.assertEqual(before, run(db))

    def test_rare_outcome(self):
        m = Model(RARE)
        r = measure(m.weights, m.initial["reader"], m.views["badge"], m.views["member"])
        self.assertEqual(r.lift, 1000)
        self.assertEqual(r.prior, F(1, 1000))
        self.assertEqual(r.posterior, 1)
        self.assertAlmostEqual(r.information, 0.0114077577)
        self.assertFalse(m.evaluate(m.initial, ("badge", ["reader"]))[1])

    def test_comparisons_are_rational(self):
        m = Model(NOISY.replace("3/2", "14999999999999999999/10000000000000000000"))
        self.assertFalse(m.evaluate(m.initial, ("first", ["meter"]))[1])

    def test_condition_on_existing_knowledge(self):
        m = Model(RARE.replace("allow badge", "knows member\n  allow badge"))
        ok = m.evaluate(m.initial, ("badge", ["reader"]))
        self.assertTrue(ok[1])
        self.assertIn("max lift 1 |", ok[2])

    def test_independent_views_can_jointly_identify_target(self):
        b = (0, 0, 0, 0)
        s, x, y = (0, 1, 1, 0), (0, 0, 1, 1), (0, 1, 0, 1)
        for h in (x, y):
            self.assertEqual(measure((1,)*4, b, h, s).lift, 1)
        self.assertEqual(measure((1,)*4, b, join(x, y), s).lift, 2)

    def test_all_four_world_targets_and_refinements(self):
        b, weights = (0,)*4, (1, 2, 3, 5)
        for x, y, s in product(partitions(4), repeat=3):
            joint = join(x, y)
            r = measure(weights, b, x, s)
            step = measure(weights, x, joint, s)
            both = measure(weights, b, joint, s)
            self.assertLessEqual(r.lift, both.lift)
            self.assertGreaterEqual(r.lift, 1)
            self.assertLessEqual(both.lift, r.lift * step.lift)
            self.assertLessEqual(r.guess_after, both.guess_after)
            self.assertLessEqual(both.information, log2(float(both.lift)) + 1e-12)
            self.assertAlmostEqual(r.information + step.information, both.information)
            self.assertEqual(both, measure(tuple(7*w for w in weights), b, joint, s))

    def test_model_errors(self):
        for src in (RARE.replace("weights  ", "#"), RARE.replace("1     999", "0 1"),
                    RARE.replace("1     999", "1"), RARE + "max_lift member 3\n",
                    RARE.replace("member 2", "missing 3"), RARE.replace("member 2", "member 2/3"),
                    RARE.replace("member 2", "member 2/0")):
            with self.assertRaises(ValueError):
                Model(src)
        with self.assertRaises(ValueError):
            measure((1, 1), (0, 1), (0, 0), (0, 1))
