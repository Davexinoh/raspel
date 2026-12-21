from itertools import product
from pathlib import Path
from unittest import TestCase

from check import branches, check, join, meet, parse, split

EXAMPLES = Path(__file__).resolve().parents[1] / "examples"


def partitions(n):
    if n == 1:
        yield (0,)
    else:
        for prefix in partitions(n - 1):
            for i in range(max(prefix) + 2):
                yield prefix + (i,)


def width(h, x):
    return len(branches(h, x))


class Laws(TestCase):
    def test_four_worlds(self):
        domain = list(partitions(4))
        self.assertEqual(len(domain), 15)
        for h, x, y in product(domain, repeat=3):
            hx = join(h, x)
            self.assertEqual(join(h, h), h)
            self.assertEqual(hx, join(x, h))
            self.assertEqual(join(hx, y), join(h, join(x, y)))
            self.assertEqual(width(h, x) == 1, split(h, x) is None)
            self.assertLessEqual(width(h, join(x, y)), width(h, x) * width(hx, y))
            self.assertEqual(width(hx, x), 1)
            # A more informative summary can only raise the joint bound
            # when both programs are measured from the same baseline.
            if split(y, x) is None:
                self.assertLessEqual(width(h, x), width(h, y))
            # y is below the meet exactly when it is below both views.
            self.assertEqual(split(meet(h, x), y) is None,
                             split(h, y) is None and split(x, y) is None)

    def test_linked_overlap(self):
        self.assertEqual(meet((0, 0, 1), (0, 1, 1)), (0, 0, 0))

    def test_isolating_one_world(self):
        h = (0,) * 16
        self.assertEqual(width(h, (0,) * 15 + (1,)), 2)


class Programs(TestCase):
    def example(self, name):
        return check((EXAMPLES / (name + ".flow")).read_text())

    def test_history(self):
        ok, report = self.example("dispatch")
        self.assertTrue(ok)
        self.assertEqual(report.count("step 0.000"), 2)

    def test_independent_checks(self):
        ok, report = self.example("deny")
        self.assertFalse(ok)
        self.assertIn("NW and NE", report)
        self.assertEqual(report.count("DENY policy"), 1)
        self.assertEqual(report.count("DENY budget"), 1)

    def test_repair(self):
        ok, report = self.example("repair")
        self.assertFalse(ok)
        self.assertIn("world order | 0 0 1 1", report)

    def test_strict_bound(self):
        ok, report = self.example("uneven")
        self.assertTrue(ok)
        self.assertIn("joint 1.585", report)

    def test_linked_wallet(self):
        ok, report = self.example("linked-wallet")
        self.assertFalse(ok)
        isolated, linked = report.split("public_linked |")
        self.assertEqual(isolated.count("PASS"), 3)
        self.assertIn("step 0.000 bits | joint 1.000", isolated)
        self.assertIn("joint 1.585 bits (3 branches)", linked)
        self.assertIn("DENY budget", linked)
        self.assertNotIn("DENY policy", report)

    def test_prior_release_is_not_a_fresh_budget(self):
        source = (EXAMPLES / "linked-wallet.flow").read_text()
        # The second check in isolation measures only NEW disclosure.
        second_only = source.replace("reveal at_least_18 at_least_21",
                                     "knows at_least_18\n  reveal at_least_21")
        ok, report = check(second_only)
        self.assertTrue(ok)
        self.assertIn("joint 1.000", report.split("public_linked |")[1])
        # A cumulative check must retain the original baseline and history.
        self.assertFalse(check(source)[0])

    def test_deny_by_default(self):
        self.assertFalse(check("worlds a b\nview x 0 1\nobserver o budget 4\nreveal x")[0])

    def test_bad_programs(self):
        good = "worlds a b\nview x 0 1\nobserver o budget 1\nallow x\nreveal x"
        for bad in ("", good.replace("a b", "a a"), good.replace("0 1", "0"),
                    good.replace("budget 1", "budget -1"), good + "\nknows x",
                    good + "\nreveal typo", good + "\nobserver o budget 2"):
            with self.assertRaises(ValueError):
                parse(bad)
