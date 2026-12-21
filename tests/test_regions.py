"""Check symbolic region decisions against concrete paths, with no solver."""
from itertools import product
import os
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

import test_bounded

FIELDS = "input x: Int; input flag: Bool; "
# A disjunction forces symbolic analysis while every concrete value fits in
# this independent oracle. Both bands contain non-singleton integer regions.
POLICY = (FIELDS + "assume (x >= 0 && x <= 4) || (x >= 5 && x <= 9);"
          "observer a budget 2; allow a x >= 5; allow a flag;")
STATES = list(product(range(10), (False, True)))
BAND = ("reveal x >= 5 to a;", lambda x, b: x >= 5)
FLAG = ("reveal flag to a;", lambda x, b: b)
MASKED = ("reveal x >= 5 to a when flag;", lambda x, b: x >= 5 if b else None)


def admits(paths, history, target, minimum):
    # All proposed slots here are functions of the allowed columns. Keep
    # actual transcripts and entire paths, including all prior target values.
    cells = {}
    for path in paths:
        trace = tuple(f(*path[t]) for t, f in history)
        cells.setdefault(trace, []).append(path)
    # Preserve requires the full support of that epoch before observations.
    for epoch in range(len(paths[0])):
        floor = minimum or len({target(*p[epoch]) for p in paths})
        for cell in cells.values():
            if len({target(*p[epoch]) for p in cell}) < floor:
                return False, len(cells)
    return len(cells) <= 4, len(cells)


@unittest.skipUnless(os.name == "posix" and shutil.which("cargo"), "requires Unix and Cargo")
class Regions(unittest.TestCase):
    # Share the CLI fixture, without inheriting and rerunning its test cases.
    setUp = test_bounded.Bounded.setUp
    file = test_bounded.Bounded.file
    call = test_bounded.Bounded.call
    init = test_bounded.Bounded.init
    step = test_bounded.Bounded.step

    @classmethod
    def setUpClass(cls):
        build = TemporaryDirectory()
        cls.addClassCleanup(build.cleanup)
        subprocess.run(["cargo", "build", "--quiet", "--locked", "--offline",
                        "--target-dir", build.name, "--manifest-path",
                        test_bounded.ROOT / "compiler/Cargo.toml"], check=True)
        cls.cli = Path(build.name) / "debug/raspelc"

    def compare(self, relation, legal, answers, minimum, mixed=False):
        expression = "if flag { x } else { 0 }" if mixed else "x"
        target = (lambda x, b: x if b else 0) if mixed else (lambda x, b: x)
        rule = f"retain a {minimum} values of " if minimum else "preserve a "
        report = self.init(POLICY + rule + expression + ";", f"assume {relation};")
        states, regions = map(int, re.search(r"states=(\d+) regions=(\d+)", report).groups())
        self.assertEqual(states, len(STATES))
        self.assertLess(regions, states)
        paths = [(s,) for s in STATES]
        history = []
        for epoch, (source, observation) in enumerate(answers):
            if epoch:
                paths = [w + (s,) for w in paths for s in STATES if legal(w[-1], s)]
                safe, width = admits(paths, history, target, minimum)
                report = self.call("advance", code=int(not safe))
                if not safe:
                    return
                self.assertIn(f"max_transcripts={width} ", report)
            candidate = history + [(epoch, observation)]
            safe, width = admits(paths, candidate, target, minimum)
            report = self.step(FIELDS + source, code=int(not safe))
            if safe:
                history = candidate
                self.assertIn(f"max_transcripts={width} ", report)

    def test_non_strict_changes_and_conditional_transcripts(self):
        for i, (edge, legal, answers) in enumerate([
            ("next_x >= prev_x", lambda p, n: n[0] >= p[0], [BAND, BAND, MASKED]),
            ("next_x <= prev_x", lambda p, n: n[0] <= p[0], [MASKED, BAND, FLAG]),
            ("next_x == prev_x", lambda p, n: n[0] == p[0], [BAND, MASKED, BAND]),
        ]):
            with self.subTest(edge=edge):
                self.d = self.root / str(i)
                self.compare(edge, legal, answers, 5)

    def test_weighted_labels_with_shared_boolean_rows_and_literal_aliases(self):
        for minimum, mixed in ((5, False), (6, False), (5, True), (6, True)):
            with self.subTest(minimum=minimum, mixed=mixed):
                self.d = self.root / f"{minimum}-{mixed}"
                self.compare("true", lambda p, n: True, [BAND, MASKED, FLAG], minimum, mixed)

    def test_signal_narrows_only_a_historical_target(self):
        # The new flag describes the previous band. All ten current values
        # remain possible, but the previous row now has only five.
        for minimum in (5, 6, None):
            with self.subTest(minimum=minimum):
                self.d = self.root / str(minimum)
                self.compare("next_flag == (prev_x >= 5)", lambda p, n: n[1] == (p[0] >= 5),
                             [FLAG, FLAG, BAND], minimum)

    def test_guest_only_interior_cut_is_checked_under_its_actual_mask(self):
        self.init(POLICY)
        # x == 2 differs only inside [1, 3], never at either endpoint.
        self.step(FIELDS + "reveal x == 2 to a;", code=1)
        self.step(FIELDS + "reveal false to a when x == 2;", code=1)
        self.step(FIELDS + "reveal x == 2 to a when x >= 5;")
