import itertools
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
from unittest import TestCase

from check import branches, join, split
from raspel import Model, eliminated, initialize, run
from test_core import partitions, width

ROOT = Path(__file__).resolve().parents[1]
WALLET = (ROOT / "examples/wallet.rsp").read_text()
SCHEDULE = (ROOT / "examples/schedule.rsp").read_text()


def cell(view, i):
    return {j for j, label in enumerate(view) if label == view[i]}


class Composition(TestCase):
    def test_coalition_bound_and_intersection(self):
        # Any two initial views and two releases on four worlds.
        for b, c, x, y in itertools.product(partitions(4), repeat=4):
            base = join(b, c)
            a, d = join(b, x), join(c, y)
            pooled = join(a, d)
            self.assertEqual(pooled, join(base, join(x, y)))
            self.assertLessEqual(width(base, pooled), width(b, a) * width(c, d))
            for i in range(4):
                self.assertEqual(cell(pooled, i), cell(a, i) & cell(d, i))

    def test_preserve_against_set_definition(self):
        for b, x, target in itertools.product(partitions(4), repeat=3):
            h = join(b, x)
            expected = all({target[j] for j in cell(b, i)} ==
                           {target[j] for j in cell(h, i)} for i in range(4))
            self.assertEqual(eliminated(b, h, target) is None, expected)

    def test_distinct_histories_have_different_zero_cost_queries(self):
        for x, y in itertools.permutations(partitions(4), 2):
            self.assertTrue(any((width(x, q) == 1) != (width(y, q) == 1)
                                for q in (x, y)))

    def test_local_step_can_be_positive_with_zero_change_in_joint_cost(self):
        b = (0, 0, 0, 1, 1)
        h = join(b, (0, 1, 2, 0, 0))
        x = (0, 0, 0, 0, 1)
        self.assertEqual(width(h, x), 2)
        self.assertEqual(width(b, h), width(b, join(h, x)))
        self.assertIsNotNone(split(h, x))

    def test_changing_sensor_value(self):
        model = Model((ROOT / "examples/sensor.rsp").read_text())
        state, ok, _ = model.evaluate(model.initial, ("yesterday", ["dashboard"]))
        self.assertTrue(ok)
        repeat, ok, report = model.evaluate(state, ("yesterday", ["dashboard"]))
        self.assertTrue(ok)
        self.assertEqual(repeat, state)
        self.assertIn("delta 0.000", report)
        _, ok, report = model.evaluate(state, ("today", ["dashboard"]))
        self.assertFalse(ok)
        self.assertIn("total 2.000/1 bits | delta 1.000", report)

    def test_group_baseline_already_knows_a_fact(self):
        model = Model("""worlds a b c d
view floor 0 0 1 1
view room 0 1 0 1
observer a budget 1
  knows floor
  allow room
observer b budget 0
  knows room
coalition both a b budget 0
""")
        new, ok, report = model.evaluate(model.initial, ("room", ["a"]))
        self.assertTrue(ok, report)
        self.assertEqual(len(branches(model.initial["a"], new["a"])), 2)
        self.assertIn("both | step 0.000 | total 0.000/0", report)

    def test_same_target_knowledge_can_have_different_extensions(self):
        model = Model(SCHEDULE)
        state, ok, _ = model.evaluate(model.initial, ("shift", ["scheduler"]))
        self.assertTrue(ok)
        _, ok, report = model.evaluate(state, ("building", ["facilities"]))
        self.assertFalse(ok)
        self.assertIn("DENY preserve team", report)

    def test_stricter_group_policy(self):
        source = SCHEDULE.replace("allow building shift", "allow shift")
        model = Model(source)
        _, ok, report = model.evaluate(model.initial, ("building", ["facilities"]))
        self.assertFalse(ok)
        self.assertIn("DENY policy", report)

    def test_malformed_models(self):
        for change in ("coalition both app_a app_a budget 2",
                       "coalition bad app_a missing budget 1",
                       "coalition nested app_a public budget 1",
                       "observer app_b budget 0", "preserve missing",
                       "knows adult", "reveal adult", "view late a b c"):
            with self.assertRaises(ValueError):
                Model(WALLET + change)


class Persistence(TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.db = Path(folder.name) / "state with spaces.sqlite"

    def test_across_processes(self):
        initialize(self.db, WALLET)
        def cli(*args):
            return subprocess.run([sys.executable, str(ROOT / "raspel.py"), "step",
                                   str(self.db), *args], capture_output=True, text=True)
        self.assertEqual(cli("adult", "app_a").returncode, 0)
        duplicate = cli("adult", "app_a")
        self.assertEqual(duplicate.returncode, 0)
        self.assertIn("public | step 0.000 | total 1.000/1", duplicate.stdout)
        before = run(self.db)
        result = cli("at_least_21", "app_b")
        self.assertEqual(result.returncode, 1)
        self.assertIn("public | step 1.000 | total 1.585/1 bits | delta 0.585", result.stdout)
        self.assertEqual(run(self.db), before)

    def test_concurrent_writers_cannot_both_spend(self):
        initialize(self.db, SCHEDULE)
        commands = [("building", "facilities"), ("shift", "scheduler")]
        processes = [subprocess.Popen([sys.executable, str(ROOT / "raspel.py"), "step",
                                        str(self.db), *args], stdout=subprocess.DEVNULL)
                     for args in commands]
        self.assertEqual(sorted(p.wait(timeout=10) for p in processes), [0, 1])
        self.assertIn("shared | step 0.000 | total 1.000/2", run(self.db)[1])

    def test_multi_recipient_rollback(self):
        initialize(self.db, WALLET)
        before = run(self.db)
        self.assertFalse(run(self.db, ("adult", ["app_a", "app_b"]))[0])
        self.assertEqual(run(self.db), before)

    def test_no_accidental_reset_or_invalid_target(self):
        with self.assertRaises(sqlite3.Error):
            run(self.db)
        self.assertFalse(self.db.exists())
        initialize(self.db, WALLET)
        self.assertTrue(run(self.db, ("adult", ["app_a"]))[0])
        with self.assertRaises(FileExistsError):
            initialize(self.db, SCHEDULE)
        for event in (("adult", ["public"]), ("adult", []), ("bad", ["app_b"])):
            with self.assertRaises(ValueError):
                run(self.db, event)
        self.assertFalse(run(self.db, ("at_least_21", ["app_b"]))[0])

    def test_corrupt_state_rejected(self):
        initialize(self.db, WALLET)
        with sqlite3.connect(self.db) as db:
            db.execute("UPDATE session SET histories=?",
                       (json.dumps({"app_a": [1], "app_b": [0, 0, 0]}),))
        db.close()
        with self.assertRaises(ValueError):
            run(self.db)
