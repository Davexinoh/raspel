"""Reachable-cell support checks for finite and symbolic retention policies."""
from itertools import product
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

from raspel import Model, initialize, parse_model, run

ROOT = Path(__file__).resolve().parents[1]
TOOLS = shutil.which("cargo") and shutil.which(os.environ.get("RASPEL_Z3", "z3"))
SHARED = """
worlds a b c d
view side 0 0 1 1
view row  0 1 0 1
view team x y y x
observer left budget 1
  allow side
observer right budget 1
  allow row
coalition both left right budget 2
  allow side row
  retain 2 values of team
"""


class FiniteRetention(unittest.TestCase):
    def test_weighted_worlds_with_duplicate_labels(self):
        policy = """worlds a b c d e f
weights 1 1 1 1 1 9999
view secret x y z x y y
view half   0 0 0 1 1 1
observer r budget 1
  allow half
  retain 3 values of secret"""
        model = Model(policy)
        after, ok, report = model.evaluate(model.initial, ("half", ["r"]))
        self.assertFalse(ok)
        self.assertIs(after, model.initial)
        self.assertIn("DENY retain 3 values of secret", report)
        self.assertIn("at d", report)
        # Losing z is permissible when only two distinct labels are required.
        model = Model(policy.replace("retain 3", "retain 2"))
        self.assertTrue(model.evaluate(model.initial, ("half", ["r"]))[1])

    def test_pooled_baseline_rejected_before_creating_session(self):
        bad = SHARED.replace("allow side\n", "knows side\n").replace("allow row\n", "knows row\n")
        with TemporaryDirectory() as tmp:
            db = Path(tmp) / "session.sqlite"
            with self.assertRaisesRegex(ValueError, "both baseline.*retain"):
                initialize(db, bad)
            self.assertEqual(list(Path(tmp).iterdir()), [])
        with self.assertRaisesRegex(ValueError, "left baseline.*retain"):
            Model(SHARED.replace("allow side\n", "knows team\n  retain 2 values of team\n"))

    def test_saved_coalition_transcripts_block_joint_disclosure(self):
        with TemporaryDirectory() as tmp:
            db = Path(tmp) / "session.sqlite"
            initialize(db, SHARED)
            self.assertTrue(run(db, ("side", ["left"]))[0])
            self.assertTrue(run(db, ("side", ["left"]))[0])
            before = db.read_bytes()
            ok, report = run(db, ("row", ["right"]))
            self.assertFalse(ok)
            self.assertEqual(report.count("DENY"), 1)
            self.assertIn("both |", report)
            self.assertIn("DENY retain 2 values of team", report)
            self.assertEqual(db.read_bytes(), before)
            self.assertTrue(run(db)[0])

    def test_baseline_and_history_both_constrain_support(self):
        model = Model("""worlds a b c d
view side 0 0 1 1
view row  0 1 0 1
view team x y y x
observer r budget 1
  knows side
  allow row
  retain 1 values of side
  retain 2 values of team""")
        after, ok, report = model.observe(model.initial, model.views["row"], ["r"])
        self.assertFalse(ok)
        self.assertIs(after, model.initial)
        self.assertIn("DENY retain 2 values of team", report)
        # Rechecking an already over-disclosed history without a new event must fail too.
        self.assertFalse(model.evaluate({"r": (0, 1, 2, 3)})[1])

    def test_positive_u32_and_declared_target_required(self):
        prefix = "worlds a b\nview secret 0 1\nobserver r budget 0\nretain "
        invalid = ["", "1", "2 secret", "2 value of secret", "2 values for secret",
                   "2 values of missing", "2 values of secret secret"]
        invalid.extend(n + " values of secret" for n in
                       ("0", "-1", "+2", "١", "1.0", "4294967296", "9" * 5000))
        for tail in invalid:
            with self.subTest(tail=tail[:40]), self.assertRaises(ValueError):
                parse_model(prefix + tail)
        parse_model(prefix + "4294967295 values of secret")
        Model(prefix + "1 values of secret")


@unittest.skipUnless(TOOLS, "requires Cargo and Z3")
class SymbolicRetention(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.root = Path(tmp.name)
        subprocess.run(["cargo", "build", "--offline", "--locked", "--quiet",
                        "--target-dir", cls.root, "--manifest-path",
                        ROOT / "compiler/Cargo.toml"], check=True)
        cls.compiler = cls.root / "debug/raspelc"

    def test_every_boolean_output_on_four_worlds(self):
        # First domain has two worlds per target label. The second has four labels.
        for kind, labels, inputs, domain in (
                ("Bool", "0 0 1 1", "input x: Bool; input y: Bool;", "allow r y;"),
                ("Int", "0 1 2 3", "input x: Int;", "assume x >= 0 && x <= 3;")):
            rules = inputs + "observer r budget 1; allow r x; retain r 2 values of x;" + domain
            (self.root / "in.rpl").write_text(rules)
            for table in product(("false", "true"), repeat=4):
                with self.subTest(kind=kind, table=table):
                    model = Model(f"""worlds a b c d
view secret {labels}
view output {' '.join(table)}
observer r budget 1
  allow output
  retain 2 values of secret""")
                    cells = [{v for v, b in zip(labels.split(), table) if b == tag}
                             for tag in set(table)]
                    expected = all(len(values) >= 2 for values in cells)
                    self.assertEqual(model.evaluate(model.initial, ("output", ["r"]))[1], expected)
                    if kind == "Bool":
                        a, b, c, d = table
                        expr = (f"if x {{ if y {{ {d} }} else {{ {c} }} }} "
                                f"else {{ if y {{ {b} }} else {{ {a} }} }}")
                    else:
                        expr = " || ".join(f"x == {i}" for i, v in enumerate(table)
                                           if v == "true") or "false"
                    (self.root / "in.ras").write_text(inputs + f"reveal {expr} to r;")
                    result = subprocess.run([self.compiler, "prove", "in.rpl", "in.ras"],
                                            cwd=self.root, capture_output=True, text=True, timeout=30)
                    self.assertEqual(result.returncode, 0 if expected else 1, result)
                    if not expected:
                        self.assertIn("retain", result.stdout)

    def cli(self, *args, status=0, env=None, data=None):
        result = subprocess.run([self.compiler, *args], input=data, cwd=self.root, env=env,
                                capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, status, result)
        return result.stdout + result.stderr

    def prove(self, rules, source, status=0, math=False):
        (self.root / "in.rpl").write_text(rules)
        (self.root / "in.ras").write_text(source)
        flags = ["--math-int"] if math else []
        return self.cli("prove", *flags, "in.rpl", "in.ras", status=status)

    def test_minimum_syntax_and_silent_observer(self):
        base = "input x: Int; observer a budget 0; observer b budget 0; "
        program = "reveal true to a;"
        for suffix in ("0 values of x", "4294967296 values of x", "2 values of missing",
                       "2 worlds of x", "2 values x", "x values of x", "2.5 values of x"):
            self.prove(base + "retain b " + suffix + ";", program, 2)
        rules = base + "knows b x; retain b 2 values of x;"
        self.assertIn("DENY b | retain", self.prove(rules, program, 1))
        path = self.root / "baseline.rpl"
        path.write_text(rules)
        self.cli("session", "init", path, "bad-session", status=1)
        self.assertFalse((self.root / "bad-session").exists())
        if os.name == "posix":
            log = self.cli("runtime", "init", path, "bad-state", data="42\n", status=1)
            self.assertEqual(log, "DENIED | minimum not met at baseline\n")
            self.assertFalse((self.root / "bad-state").exists())

    def test_gaps_collapsed_labels_and_integer_boundaries(self):
        base = "input x: Int; observer a budget 1; allow a x; "
        fixed = "reveal false to a;"
        # Intervals mapping to the same label must be counted only once.
        rules = base + ("assume x >= 0 && x <= 10 && x != 6; "
                        "let masked = if x < 5 { 7 } else { x }; retain a 5 values of masked;")
        self.assertIn("minimum=5 ", self.prove(rules, fixed))
        self.assertIn("minimum=5 ", self.prove(rules.replace("5 values", "6 values"), fixed, 1))
        rules = base + "retain a 4294967295 values of x;"
        self.assertIn("minimum=18446744073709551616 ", self.prove(rules, fixed))
        rules = base + "assume x >= 9223372036854775807; retain a 2 values of x;"
        self.assertIn("minimum=1 ", self.prove(rules, fixed, 1))
        self.prove(rules, fixed, math=True)

    def test_quantified_cover_and_independent_columns(self):
        base = ("input x: Int; input y: Bool; assume x >= 0 && x < 4; "
                "observer a budget 1; allow a x; allow a y; ")
        mixed = "input x: Int; input y: Bool; reveal y && x >= 1 to a;"
        for k in [3, 4]:
            self.prove(base + f"retain a {k} values of x;", mixed, int(k == 4))
        self.assertIn("INCONCLUSIVE", self.prove(base + "retain a 65 values of x;", mixed, 2))
        wide = base.replace("x < 4;", "x < 500000001;") + "retain a 50000000 values of x;"
        self.assertIn("minimum=500000001 ", self.prove(wide, "input y: Bool; reveal y to a;"))
        self.prove("input t: Text; observer a budget 1; allow a t; retain a 2 values of t;",
                   'input t: Text; reveal t == "yes" to a;', 1)
        self.prove('input b: Bool; observer a budget 0; retain a 2 values of '
                   'if b { "first" } else { "second" };', "reveal true to a;")

    def test_capabilities_and_absence(self):
        rules = ("input x: Int; assume x >= 0 && x < 5; observer a budget 1; allow a x; "
                 "capability send to a budget 1; allow send x; retain send 2 values of x;")
        src = "input x: Int; reveal false to a via send when x >= 1;"
        self.assertIn("DENY send | retain", self.prove(rules, src, 1))
        self.prove(rules, src.replace(">= 1", ">= 2"))

    @unittest.skipUnless(os.name == "posix", "requires Unix runtime")
    def test_wallet_declines_only_after_composition_and_keeps_the_prefix(self):
        example = ROOT / "examples/zcash"
        policy = example / "wallet.rpl"
        order, upgrade, deposit = [example / (name + ".ras")
                                   for name in ("order", "upgrade", "deposit")]
        self.cli("prove", policy, upgrade)
        log = self.cli("preview", policy, order, upgrade, deposit, status=1)
        self.assertIn("DENY apps | retain 50000000 values | minimum=20000000", log)
        self.assertIn("2 allowed, 1 blocked", log)
        # The concrete value is outside the small group. Its existence still denies.
        self.cli("runtime", "init", policy, "wallet", data="350000000\n")
        self.cli("runtime", "prepare", "wallet", "stale", upgrade, "--grant", "quote")
        self.cli("runtime", "run", "wallet", "order", order, "--grant", "checkout")
        state = self.root / "wallet" / "state.rruntime"
        before = state.read_bytes()
        self.cli("runtime", "commit", "wallet", "stale", "--grant", "quote", status=2)
        log = self.cli("runtime", "run", "wallet", "probe", upgrade, "--specialize-known",
                       "--grant", "quote", status=1)
        self.assertEqual(log, "DENIED | no release committed\n")
        self.assertEqual(state.read_bytes(), before)
        self.cli("runtime", "read", "wallet", "probe", "booking", status=2)
        self.cli("runtime", "run", "wallet", "deposit", deposit, "--grant", "quote")
        self.assertEqual(self.cli("runtime", "read", "wallet", "deposit", "booking"), "true\n")
        offline = dict(os.environ, RASPEL_Z3=str(self.root / "no-solver"))
        self.assertIn("reused=1", self.cli("runtime", "run", "wallet", "repeat", order,
                                             "--specialize-known", "--grant", "checkout", env=offline))
