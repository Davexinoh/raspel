"""Differential oracle for the Rust-only compiler. No Python in its execution path."""
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

from raspel import Model

ROOT = Path(__file__).resolve().parents[1]
TOOLS = shutil.which("cargo") and shutil.which(os.environ.get("RASPEL_Z3", "z3"))


@unittest.skipUnless(TOOLS, "requires Cargo and Z3 (PATH or RASPEL_Z3)")
class Symbolic(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.root = Path(cls.tmp.name)
        subprocess.run(["cargo", "build", "--offline", "--locked", "--quiet",
                        "--target-dir", str(cls.root), "--manifest-path",
                        str(ROOT / "compiler/Cargo.toml")], check=True)
        cls.compiler = cls.root / "debug/raspelc"

    def invoke(self, policy, source, status=0, output=None, math=False, env=None):
        (self.root / "in.rpl").write_text(policy)
        (self.root / "in.ras").write_text(source)
        args = ["build" if output else "prove"]
        if math:
            args.append("--math-int")
        args += ["in.rpl", "in.ras"]
        if output:
            args += ["-o", output]
        r = subprocess.run([self.compiler, *args], cwd=self.root,
                           capture_output=True, text=True, env=env, timeout=30)
        self.assertEqual(r.returncode, status, (policy, source, r.stdout, r.stderr))
        return r.stdout + r.stderr

    def test_boolean_truth_tables_against_finite_oracle(self):
        # Every Boolean function of two inputs, under four distinct contracts.
        prefix = "input x: Bool; input y: Bool; "
        table = "worlds a b c d\nview x 0 0 1 1\nview y 0 1 0 1\n"
        policies = [
            ("observer r budget 1; allow r x;", "observer r budget 1\nallow x"),
            ("observer r budget 0; knows r y; allow r x;",
             "observer r budget 0\nknows y\nallow x"),
            ("observer r budget 1; allow r x; allow r y; preserve r x;",
             "observer r budget 1\nallow x y\npreserve x"),
            ("observer r budget 0;", "observer r budget 0"),
        ]
        for bits in range(16):
            vals = tuple(bool(bits & (1 << i)) for i in range(4))
            a, b, c, d = [str(x).lower() for x in vals]
            program = (prefix + f"reveal if x {{ if y {{ {d} }} else {{ {c} }} }} "
                       f"else {{ if y {{ {b} }} else {{ {a} }} }} to r;")
            for rules, finite in policies:
                oracle = Model(table + finite)
                _, ok, _ = oracle.observe(oracle.initial, vals, ["r"])
                self.invoke(prefix + rules, program, status=0 if ok else 1)

    def test_int_boundary_and_unbounded_mode(self):
        p = "input x: Int; observer o budget 0;"
        s = "input x: Int; reveal x > 9223372036854775807 to o;"
        self.invoke(p, s)
        self.assertIn("DENY o | authority", self.invoke(p, s, 1, math=True))

    def test_preservation_must_be_rechecked_on_machine_domain(self):
        # The large integer supplies the only matching world for x=true, y=false.
        p = ("input x: Bool; input y: Bool; input n: Int;\n"
             "assume !x || y || n > 9223372036854775807;\n"
             "observer o budget 1; allow o x;\n"
             "preserve o y;")
        s = "input x: Bool; reveal x to o;"
        self.invoke(p, s, math=True)
        path = self.root / "blocked"
        self.assertIn("policy line 4", self.invoke(p, s, 1, output=path))
        self.assertFalse(path.exists())

    def test_nontrivial_scale(self):
        inputs = " ".join(f"input b{i}: Bool;" for i in range(256))
        predicate = " && ".join(f"b{i}" for i in range(256))
        p = inputs + f" observer o budget 1; allow o {predicate};"
        # All 256 flags affect the answer. Prove equivalence via De Morgan.
        negative = " || ".join(f"!b{i}" for i in range(256))
        s = inputs + f" reveal !({negative}) to o;"
        self.assertIn("256 inputs", self.invoke(p, s))

    def test_same_case_must_satisfy_all_assumptions(self):
        src = "input x: Int; reveal x to o;"
        rules = "input x: Int; observer o budget 1; allow o x;"
        self.assertIn("3-copy", self.invoke(rules + " assume x >= 1 && x <= 2;", src))
        self.assertIn("distinct transcripts", self.invoke(rules + " assume x >= 1 && x <= 3;", src, 1))
        self.assertIn("empty input domain", self.invoke(rules + " assume x > x;", src, 2))

    def test_groups_combine_histories_and_baselines(self):
        s = (ROOT / "examples/symbolic/team.ras").read_text()
        p = (ROOT / "examples/symbolic/team.rpl").read_text()
        self.assertIn("DENY shared | preserve", self.invoke(p, s, 1))
        self.invoke(p.replace("preserve shared north == day;", "knows scheduler day; "
                              "knows facilities north;").replace("shared facilities scheduler budget 2",
                                                                  "shared facilities scheduler budget 0"), s)
        self.assertIn("DENY public | budget", self.invoke(
            (ROOT / "examples/symbolic/eligibility.rpl").read_text(),
            (ROOT / "examples/programs/eligibility.ras").read_text(), 1))

    def test_type_and_policy_fail_closed(self):
        for policy, src in [
            ("observer r budget 0;", "input x: Int; reveal x to r;"),
            ("input x: Int; observer r budget 0;", "input x: Bool; reveal x to r;"),
            ("observer r budget 0; allow r secret;", "let secret = true; reveal secret to r;"),
            ("observer r budget 1; max_lift r x 2;", "reveal true to r;"),
            ("observer r budget 0; assume 1;", "reveal true to r;"),
            ("observer r budget 0;", "reveal true to other;"),
            ("observer r budget 0; coalition g r r budget 0;", "reveal true to r;"),
        ]:
            self.invoke(policy, src, 2)
        self.assertIn("INCONCLUSIVE", self.invoke(
            "input x: Int; observer o budget 5; allow o x;", "input x: Int; reveal x to o;", 2))
        self.assertIn("cannot start Z3", self.invoke(
            "observer o budget 0;", "reveal true to o;", 2,
            env=dict(os.environ, RASPEL_Z3=str(self.root / "missing"))))

    def test_native_inputs_and_domain_guard(self):
        path = self.root / "limit"
        self.invoke((ROOT / "examples/symbolic/limit.rpl").read_text(),
                    (ROOT / "examples/symbolic/limit.ras").read_text(), output=path)
        for data, expected in [("100\n20\n", '"covered"'), ("19\n20\n", '"short"'),
                               ("0\n0\n", '"covered"'), ("9223372036854775807\n1\n", '"covered"'),
                               ("-1\n5\n", None), ("2\n", None), ("a\nb\n", None)]:
            r = subprocess.run([path], input=data, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0 if expected else 2)
            self.assertEqual(r.stdout, f"merchant\t{expected}\n" if expected else "")

    def test_text_and_denied_build(self):
        path = self.root / "text"
        policy = 'input x: Text; observer r budget 1; allow r x == "north";'
        self.invoke(policy, "input x: Text; reveal x to r;", 1, output=path)
        self.assertFalse(path.exists())
        self.invoke(policy, 'input x: Text; reveal x != "north" to r;', output=path)
        for value in ("north", "a very long text", "", "界"):
            r = subprocess.check_output([path], input=value+"\n", text=True)
            self.assertEqual(r, "r\t"+str(value != "north").lower()+"\n")

    def session(self, *args, status=0, env=None):
        result = subprocess.run([self.compiler, "session", *args], cwd=self.root,
                                text=True, capture_output=True, timeout=30, env=env)
        self.assertEqual(result.returncode, status, (args, result.stdout, result.stderr))
        return result.stdout + result.stderr

    def new_session(self, policy, math=False):
        folder = self.root / self._testMethodName
        folder.mkdir()
        self.state = folder / "session"
        self.snapshot = self.state / "history.rsession"
        self.rules = folder / "policy.rpl"
        self.rules.write_text(policy)
        flags = ["--math-int"] if math else []
        self.session("init", *flags, self.rules, self.state)

    def propose(self, src, status=0, measure=False, env=None):
        path = self.state.parent / "step.ras"
        path.write_text(src)
        saved = self.snapshot.read_bytes()
        flags = ["--measure"] if measure else []
        result = self.session("step", *flags, self.state, path, status=status, env=env)
        if status:
            self.assertEqual(self.snapshot.read_bytes(), saved)
        return result

    def test_session_repeat_and_lifetime_width(self):
        self.new_session((ROOT / "examples/symbolic/eligibility.rpl").read_text(), math=True)
        files = ROOT / "examples/session"
        self.propose((files / "adult.ras").read_text())
        self.rules.unlink()  # Subsequent processes rely only on the committed snapshot.
        repeat = self.propose((files / "repeat.ras").read_text(), measure=True)
        self.assertIn("UNCHANGED public | widths before=2 step=1 proposed=2", repeat)
        self.assertIn("accepted=2 retained=1", repeat)
        denial = self.propose((files / "over21.ras").read_text(), 1, measure=True)
        self.assertIn("REFINES public | widths before=2 step=2 proposed=3", denial)
        self.assertIn("DENY public | budget", denial)
        status = self.session("status", self.state)
        self.assertIn("mathematical integers", status)
        self.assertIn("accepted=2 retained=1", status)

    def test_session_atomic_group_preservation(self):
        self.new_session((ROOT / "examples/symbolic/team.rpl").read_text())
        a = "input north: Bool; reveal north to facilities;"
        b = "input day: Bool; reveal day to scheduler;"
        self.assertIn("DENY shared | preserve", self.propose(a + b, 1))
        self.assertIn("accepted=0", self.session("status", self.state))
        self.propose(b)
        self.assertIn("DENY shared | preserve", self.propose(a, 1))

    def test_session_correlations_baseline_and_recipient_specific_replay(self):
        self.new_session("input first: Int; input later: Int; assume later >= first;"
                         "observer a budget 0; knows a first >= 1;"
                         "observer b budget 1; allow b first >= 1; allow b later >= 1;"
                         "coalition both a b budget 1; allow both later >= 1;")
        no_change = self.propose("input first: Int; reveal first >= 1 to a;")
        self.assertIn("accepted=1 retained=0", no_change)
        changed = self.propose("input first: Int; reveal first >= 1 to b;")
        self.assertIn("UNCHANGED both", changed)
        self.assertIn("REFINES b", changed)
        self.assertIn("accepted=2 retained=1", changed)
        new = self.propose("input later: Int; reveal later >= 1 to b;", 1, measure=True)
        self.assertIn("REFINES b | widths before=2 step=2 proposed=3", new)

    def test_session_pins_policy_and_rejects_corruption(self):
        self.new_session("input x: Int; observer a budget 0;")
        self.rules.write_text("input x: Int; observer a budget 64; allow a x;")
        self.session("init", self.rules, self.state, status=2)
        self.assertIn("authority", self.propose("input x: Int; reveal x to a;", 1))
        self.propose("input x: Bool; reveal x to a;", 2)
        self.propose("input y: Bool; reveal y to a;", 2)
        self.propose("reveal true to a;", 2, env=dict(os.environ, RASPEL_Z3="/missing-z3"))
        self.snapshot.write_bytes(self.snapshot.read_bytes()[:-1])
        self.assertIn("incomplete", self.propose("reveal true to a;", 2))

    def test_session_inconclusive_does_not_commit(self):
        self.new_session("input x: Int; observer a budget 5; allow a x;")
        result = self.propose("input x: Int; reveal x to a;", 2, measure=True)
        self.assertIn("proposed=17+", result)
        self.assertIn("INCONCLUSIVE", result)

    def test_session_concurrent_proposals(self):
        self.new_session((ROOT / "examples/symbolic/eligibility.rpl").read_text())
        jobs = [subprocess.Popen([self.compiler, "session", "step", self.state,
                                  ROOT / "examples/session" / name],
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                for name in ["adult.ras", "over21.ras"]]
        results = [job.communicate(timeout=30) for job in jobs]
        self.assertEqual(sorted(job.returncode for job in jobs), [0, 1], results)
        self.assertIn("accepted=1 retained=1", self.session("status", self.state))

    def test_session_matches_finite_oracle_across_restarts(self):
        oracle = Model((ROOT / "examples/schedule.rsp").read_text())
        state = oracle.initial
        self.new_session((ROOT / "examples/symbolic/team.rpl").read_text())
        for view, recipient, name in [
            ("building", "facilities", "north"), ("shift", "scheduler", "day"),
            ("building", "facilities", "north"), ("shift", "scheduler", "day")
        ]:
            state, ok, _ = oracle.evaluate(state, (view, [recipient]))
            self.propose(f"input {name}: Bool; reveal {name} to {recipient};", 0 if ok else 1)
        self.assertIn("accepted=2 retained=1", self.session("status", self.state))

    def test_session_split_without_growth_in_maximum_width(self):
        prefix = "input b: Bool; input x: Bool; "
        self.new_session(prefix + "observer a budget 1; knows a b; allow a x;")
        self.propose(prefix + "reveal b && x to a;")
        split = self.propose(prefix + "reveal !b && x to a;", measure=True)
        self.assertIn("REFINES a | widths before=2 step=2 proposed=2", split)
        self.assertIn("accepted=2 retained=2", split)
        replay = self.propose(prefix + "reveal x to a;", measure=True)
        self.assertIn("UNCHANGED a | widths before=2 step=1 proposed=2", replay)
        self.assertIn("accepted=3 retained=2", replay)

    def test_adaptive_native_score_bands(self):
        src = ROOT / "examples/adaptive"
        path = self.root / "adaptive"
        rules = (src / "score.rpl").read_text()
        program = (src / "score.ras").read_text()
        self.invoke(rules, program, output=path)
        for n in (0, 24, 25, 49, 50, 74, 75, 100):
            output = subprocess.check_output([path], input=f"{n}\n", text=True)
            first = n >= 50
            next_answer = n >= (75 if first else 25)
            self.assertEqual(output, f"coach\t{first}\ncoach\t{next_answer}\n".lower())
        self.assertIn("budget 1", self.invoke(rules.replace("budget 2", "budget 1"), program, 1))
        self.assertIn("presence versus silence", self.invoke(
            rules, (src / "silence.ras").read_text(), 1))

    def test_request_uses_prefix_and_individual_knowledge(self):
        p = ("input flag: Bool; observer a budget 1; allow a flag; "
             "observer b budget 1; knows b flag; coalition both a b budget 0;")
        start = "input flag: Bool; "
        question = "request true by a when flag;"
        for code in (question, "reveal flag to b; " + question, question + " reveal flag to a;"):
            self.assertIn("DENY a | strategy", self.invoke(p, start + code, 1))
        self.invoke(p, start + "reveal !flag to a; " + question)
        self.invoke(p, start + "request true by b when flag;")
        self.invoke(p, start + "reveal true to a when flag;")
        self.invoke(p, start + "stop when true; " + question)

    def test_session_adaptive_prefix_survives_restart_and_compaction(self):
        demo = ROOT / "examples/adaptive"
        self.new_session((demo / "score.rpl").read_text())
        first = (demo / "first.ras").read_text()
        followup = (demo / "followup.ras").read_text()
        self.assertIn("strategy", self.propose(followup, 1))
        self.propose(first)
        self.assertIn("before=2 step=2 proposed=3", self.propose(followup, measure=True))
        self.assertIn("accepted=3 retained=2", self.propose(followup))
        hidden = "input score: Int; request true by coach when score >= 25;"
        self.assertIn("strategy", self.propose(hidden, 1))
        program = (demo / "score.ras").read_text()
        self.assertIn("before=3 step=2 proposed=4", self.propose(program, measure=True))
        self.assertIn("accepted=5 retained=3", self.propose(hidden))
        self.assertIn("accepted=5 retained=3", self.session("status", self.state))

    def test_silence_and_typed_defaults_are_distinct(self):
        prefix = "input x: Bool; "
        rules = prefix + "observer r budget 1;"
        for constant in ("false", "0", '""'):
            self.assertIn("presence versus silence", self.invoke(
                rules, prefix + f"reveal {constant} to r when x;", 1))
        self.invoke(rules, prefix + "reveal x to r when false;")
        self.invoke(rules, prefix + "stop when x; stop when !x; reveal x to r;")
        # Same value delivered in a different slot is visible in the slot model.
        self.invoke(rules, prefix + "reveal 0 to r when x; reveal 0 to r when !x;", 1)
        # Changes on only the absent branch must have no effect.
        p = "input x: Bool; input data: Text; observer r budget 1; allow r x;"
        s = ('input x: Bool; input data: Text; '
             'reveal if x { "ok" } else { data } to r when x;')
        out = self.root / "masked"
        self.invoke(p, s, output=out)
        for flag, expected in (("true", 'r\t"ok"\n'), ("false", "")):
            self.assertEqual(subprocess.check_output(
                [out], input=flag + "\nprivate\n", text=True), expected)

    def test_session_silence_combines_across_observers(self):
        self.new_session((ROOT / "examples/symbolic/team.rpl").read_text())
        self.propose('input north: Bool; reveal "ok" to facilities when north;')
        self.assertIn("DENY shared | preserve", self.propose(
            'input day: Bool; stop when day; reveal "ok" to scheduler;', 1))

    def test_guard_typing_and_request_syntax(self):
        for s in ("reveal 0 to r when 1;", "request false by r;",
                  "stop when 1; reveal true to r;", "request 0 by r when unknown;",
                  "request 0 to r when true;", "reveal true to r when ;"):
            self.invoke("observer r budget 1;", s, 2)

    def test_adaptive_differential_all_boolean_guards(self):
        # The oracle builds visible events independently of the compiler's mask.
        oracle = Model("worlds a b c d\nview x 0 0 1 1\nview y 0 1 0 1\n"
                       "observer r budget 1\nallow x y\n")
        prefix = "input x: Bool; input y: Bool; "
        policy = prefix + "observer r budget 1; allow r x; allow r y;"
        for bits in range(16):
            visible = [bool(bits & (1 << i)) for i in range(4)]
            values = tuple((True, i % 2) if g else (False, None)
                           for i, g in enumerate(visible))
            _, ok, _ = oracle.observe(oracle.initial, values, ["r"])
            a, b, c, d = map(lambda v: str(v).lower(), visible)
            guard = f"if x {{ if y {{ {d} }} else {{ {c} }} }} else {{ if y {{ {b} }} else {{ {a} }} }}"
            self.invoke(policy, prefix + f"reveal y to r when {guard};", 0 if ok else 1)

    def test_valid_request_decisions_add_no_width_even_for_coalitions(self):
        # Static bound 6 avoids a 65-copy query. The wide permission alone
        # supplies no useful bound on mathematical integers.
        policy = ("input n: Int; observer a budget 6; allow a n; observer b budget 0; "
                  "coalition ab a b budget 6; allow ab n;")
        source = "input n: Int; reveal n >= 1 to a; " + " ".join(
            f"request n >= {i+1} by a when n >= {i};" for i in range(1, 6))
        result = self.invoke(policy, source, math=True)
        self.assertEqual(result.count("static bound <= 6 bits"), 2)
        self.assertIn("DENY a | strategy", self.invoke(
            policy, source.replace("when n >= 1;", "when n >= 8;"), 1, math=True))
        # A sender's guard is a separate decision that can distinguish
        # absence, a true payload and a false payload.
        self.assertIn("budget 1", self.invoke(
            "input a: Bool; input b: Bool; observer r budget 1; allow r a; allow r b;",
            "input a: Bool; input b: Bool; reveal b to r when a;", 1))

    def test_capabilities_preserve_authority_and_aggregate_budgets(self):
        prefix = "input x: Bool; input y: Bool; "
        policy = prefix + ("observer r budget 2; allow r x; allow r y;"
                           "capability root to r budget 1; allow root x; allow root y;"
                           "capability left from root budget 1; allow left x;"
                           "capability right from root budget 1; allow right y;")
        left, right = "reveal x to r via left;", "reveal y to r via right;"
        self.invoke(policy, prefix + left)
        self.invoke(policy, prefix + right)
        self.assertIn("DENY root | budget", self.invoke(policy, prefix + left + right, 1))
        self.assertIn("DENY left | authority", self.invoke(policy, prefix + "reveal y to r via left;", 1))
        wide = policy.replace("allow root y;", "").replace("budget 1;", "budget 2;")
        self.assertIn("DENY root | authority", self.invoke(wide, prefix + right, 1))
        self.assertIn("DENY r | budget", self.invoke(
            policy.replace("r budget 2", "r budget 1").replace("to r budget 1", "to r budget 2"),
            prefix + left + right, 1))
        self.assertIn("DENY left | preserve", self.invoke(
            policy + "preserve left x;", prefix + left, 1))

    def test_capability_history_survives_observer_redundancy(self):
        prefix = "input x: Bool; input y: Bool; "
        self.new_session(prefix + "observer r budget 0; knows r x; knows r y; "
                         "capability q to r budget 1; allow q x; allow q y;")
        self.assertIn("retained=1", self.propose(prefix + "reveal x to r via q;"))
        self.assertIn("DENY q | budget", self.propose(prefix + "reveal y to r via q;", 1))

    def test_request_decisions_are_checked_inside_each_capability(self):
        prefix = "input x: Bool; "
        policy = prefix + ("observer r budget 1; allow r x; capability first to r budget 1; "
                           "allow first x; capability next to r budget 1;")
        question = "request true by r via next when x;"
        self.assertIn("strategy", self.invoke(policy, prefix + question, 1))
        src = prefix + "reveal x to r via first;" + question
        self.assertIn("DENY next | authority", self.invoke(policy, src, 1))
        self.invoke(policy + "allow next x;", src)

    def test_capability_routes_have_no_unchecked_backend(self):
        rules = "observer a budget 0; capability c to a budget 0;"
        src = "reveal false to a via c;"
        path = self.root / "forbidden-build"
        self.invoke(rules, src, 2, output=path)
        self.assertFalse(path.exists())
        raw = subprocess.run([self.compiler, self.root / "in.ras"], capture_output=True)
        self.assertEqual(raw.returncode, 2)
        self.assertEqual(raw.stdout, b"")

    def test_grants_cannot_bypass_coalition_preservation(self):
        examples = ROOT / "examples/symbolic"
        rules = ((examples / "team.rpl").read_text() +
                 "capability a to facilities budget 1; allow a north;"
                 "capability b to scheduler budget 1; allow b day;")
        src = ((examples / "team.ras").read_text()
               .replace("to facilities;", "to facilities via a;")
               .replace("to scheduler;", "to scheduler via b;"))
        self.assertIn("DENY shared | preserve", self.invoke(rules, src, 1))

    def test_coverage_does_not_preserve_every_possible_balance(self):
        policy = ("input balance: Int; assume balance >= 0; observer merchant budget 1; "
                  "allow merchant balance >= 20; capability pay to merchant budget 1; "
                  "allow pay balance >= 20; preserve pay balance;")
        source = "input balance: Int; reveal balance >= 20 to merchant via pay;"
        self.assertIn("DENY pay | preserve", self.invoke(policy, source, 1))
