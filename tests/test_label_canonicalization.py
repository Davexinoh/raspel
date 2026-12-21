"""Regression tests for finite view-label canonicalization.

Labels are typed values, not spellings: 01, +1 and 0x1 are the same
integer, and True is the same Boolean as true.  Partitioning on the
raw spelling split cells the typed policy treats as one, which let a
disclosure through that the policy denies.
"""

import unittest

from check import canonical_label, check
from raspel import Model


def leak(x_labels):
    return f"""\
worlds w1 w2
view x {x_labels}
view y 0 1
view allowed 0 0
observer a budget 1
    knows x
    allow allowed
"""


LEAK = leak("01 1")


class CanonicalLabelTests(unittest.TestCase):
    def test_integer_spellings(self):
        for label in ("1", "01", "+1", "0x1", "0X01", "+0x1"):
            with self.subTest(label=label):
                self.assertEqual(canonical_label(label), "1")
        self.assertEqual(canonical_label("-0"), "0")
        self.assertEqual(canonical_label("-0x10"), "-16")
        self.assertEqual(canonical_label("0X1F"), "31")

    def test_boolean_spellings(self):
        self.assertEqual(canonical_label("True"), "true")
        self.assertEqual(canonical_label("False"), "false")
        self.assertEqual(canonical_label("true"), "true")
        self.assertEqual(canonical_label("false"), "false")

    def test_text_labels_unchanged(self):
        for label in ("a", "allowed", "x1", "1a", "0x", "+", "-"):
            with self.subTest(label=label):
                self.assertEqual(canonical_label(label), label)

    def test_distinct_values_stay_distinct(self):
        self.assertNotEqual(canonical_label("0"), canonical_label("1"))
        self.assertNotEqual(canonical_label("True"), canonical_label("False"))


class RespelledViewTests(unittest.TestCase):
    def test_respelled_knows_does_not_distinguish(self):
        for labels in ("01 1", "+1 1", "0x1 1", "-0 0", "True true", "False false"):
            with self.subTest(labels=labels):
                model = Model(leak(labels))
                self.assertEqual(model.initial, {"a": (0, 0)})
                _, ok, report = model.evaluate(model.initial, ("y", ["a"]))
                self.assertFalse(ok, report)

    def test_check_denies_respelled_leak(self):
        passed, report = check(LEAK + "    reveal y\n")
        self.assertFalse(passed, report)
        self.assertIn("DENY", report)

    def test_distinct_labels_still_distinguish(self):
        model = Model(leak("0 1"))
        self.assertEqual(model.initial, {"a": (0, 1)})

    def test_retain_respelled_values_raises(self):
        source = """\
worlds w1 w2
view x 01 1
view y 0 1
observer a budget 1
    knows x
    retain 2 values of x
"""
        with self.assertRaises(ValueError):
            Model(source)

    def test_preserve_crafted_state_denies(self):
        # The crafted history pools labels across base cells: each history
        # cell sees both y values only by combining worlds from different
        # base cells, so within either base cell a y value is eliminated.
        source = """\
worlds w1 w2 w3 w4
view x a a b b
view y 0 1 1 0
view z 0 1 0 1
observer a budget 2
    knows x
    allow z
    preserve y
"""
        model = Model(source)
        self.assertEqual(model.initial, {"a": (0, 0, 1, 1)})
        _, ok, report = model.evaluate({"a": (0, 1, 0, 1)}, None)
        self.assertFalse(ok, report)
        self.assertIn("preserve y failed", report)


if __name__ == "__main__":
    unittest.main()
