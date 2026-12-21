"""Changing-input runtime contracts exercised across fresh Rust processes."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import shutil
import socket
import subprocess
from tempfile import TemporaryDirectory
import unittest

ROOT = Path(__file__).resolve().parents[1]
Z3 = shutil.which(os.environ.get("RASPEL_Z3", "z3"))
INPUTS = "input bit: Bool; input fixed: Bool;"
POLICY = INPUTS + "observer r budget 1; allow r bit;"
EDGE = "assume next_fixed == prev_fixed;"
READ = "input bit: Bool; reveal bit to r;"
START = "false\ntrue\n"
NEXT = "true\ntrue\n"


@unittest.skipUnless(os.name == "posix" and Z3 and shutil.which("cargo"),
                     "requires Unix, Cargo and Z3")
class Transitions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        build = TemporaryDirectory()
        cls.addClassCleanup(build.cleanup)
        subprocess.run(["cargo", "build", "--quiet", "--locked", "--offline",
                        "--target-dir", build.name, "--manifest-path",
                        ROOT / "compiler/Cargo.toml"], check=True)
        cls.cli = [Path(build.name) / "debug/raspelc", "runtime"]

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.d = self.root / "runtime"
        self.source = self.file("read.ras", READ)

    def file(self, name, text):
        path = self.root / name
        path.write_text(text)
        return path

    def call(self, cmd, *args, data=None, code=0, offline=False, env=None):
        paths = args if cmd == "init" else (self.d, *args)
        snapshot = self.d / "state.rruntime"
        before = snapshot.read_bytes() if code and cmd != "init" else None
        if offline:
            env = dict(os.environ, RASPEL_Z3=str(self.root/"missing"))
        result = subprocess.run([*self.cli, cmd, *paths], input=data, text=True, env=env,
                                capture_output=True, timeout=30)
        if isinstance(code, tuple):
            self.assertIn(result.returncode, code, result)
        else:
            self.assertEqual(result.returncode, code, result)
        if code and cmd == "init":
            self.assertFalse(self.d.exists())
        if before is not None:
            self.assertEqual(snapshot.read_bytes(), before)
        if cmd != "read" or code:
            self.assertEqual(result.stdout, "")
        return result.stdout if cmd == "read" else result.stderr

    def init(self, policy=POLICY, edge=EDGE, inputs=START, options=(), code=0):
        rules = self.file("rules.rpl", policy)
        relation = self.file("edge.rpl", edge)
        self.call("init", "--transition", relation, *options, rules, self.d, data=inputs, code=code)

    def test_mixed_extension_answers_distinguish_refinement_from_denial(self):
        self.init()
        solver = self.file("answers", '#!/bin/sh\ncat >/dev/null\nprintf "%s" "$ANSWERS"\n')
        solver.chmod(0o700)
        # Domain, history split, authority violation. Neither result may commit.
        for replies, code in [("sat\nsat\nunknown", 2), ("sat\nunknown\nsat", 1)]:
            with self.subTest(replies=replies):
                env = dict(os.environ, RASPEL_Z3=str(solver), ANSWERS=replies)
                self.call("run", "mixed", self.source, code=code, env=env)
        self.call("run", "mixed", self.source)

    def test_fresh_bit_spends_lifetime_budget_even_if_concrete_value_repeats(self):
        self.init()
        self.assertIn("epoch=0", self.call("status"))
        self.call("run", "first", self.source)
        self.call("advance", "0", data=START)
        self.call("run", "again", self.source, code=1)
        self.call("advance", "1", data=NEXT)
        self.call("run", "again", self.source, code=1)
        self.call("read", "again", "r", code=2)
        state = self.d / "state.rruntime"
        before = state.read_bytes()
        self.assertIn("ALREADY COMMITTED", self.call("run", "first", self.source))
        self.assertEqual(self.call("read", "first", "r"), "false\n")
        self.assertEqual(state.read_bytes(), before)
        self.assertIn("epoch=2", self.call("status"))

    def test_locked_bit_repeats_under_one_bit_budget(self):
        self.init(edge="assume next_bit == prev_bit;")
        self.call("run", "first", self.source)
        self.call("advance", "0", data=NEXT, code=2)
        self.call("advance", "0", data="false\nfalse\n")
        self.call("run", "second", self.source)
        self.assertEqual(self.call("read", "second", "r"), "false\n")
        self.call("run", "fast", self.source, "--specialize-known", code=2)

    def test_allow_expressions_span_epochs_and_mail_keeps_original_values(self):
        self.init(POLICY.replace("budget 1", "budget 2"))
        self.call("run", "old", self.source)
        self.call("advance", "0", data=NEXT)
        self.call("run", "new", self.source)
        self.assertEqual(self.call("read", "old", "r"), "false\n")
        self.assertEqual(self.call("read", "new", "r"), "true\n")

    def test_baseline_knowledge_applies_only_to_initial_state(self):
        self.init(INPUTS + "observer r budget 0; knows r bit;")
        self.call("run", "initial", self.source)
        self.call("advance", "0", data=NEXT)
        self.call("run", "fresh", self.source, code=1)

    def test_request_strategy_can_use_previous_observation_but_not_fresh_bit(self):
        self.init(POLICY.replace("budget 1", "budget 2"), edge="assume next_fixed == prev_bit;")
        self.call("run", "seed", self.source)
        self.call("advance", "0", data="true\nfalse\n")
        known = self.file("known.ras", INPUTS + "request true by r when fixed;")
        unknown = self.file("unknown.ras", INPUTS + "request true by r when bit;")
        self.call("run", "known", known)
        self.assertEqual(self.call("read", "known", "r"), "absent\n")
        self.call("run", "unknown", unknown, code=1)

    def test_historical_targets_include_intermediate_epochs(self):
        for clause in ("preserve r bit;", "retain r 2 values of bit;"):
            with self.subTest(clause=clause):
                self.d = self.root / clause.split()[0]
                policy = INPUTS + "observer r budget 2; allow r fixed;" + clause
                self.init(policy, edge="assume next_fixed == prev_bit;")
                output = self.file("fixed.ras", INPUTS + "reveal fixed to r;")
                self.call("run", "initial", output)
                self.call("advance", "0", data="true\nfalse\n")
                self.call("advance", "1", data=START)
                # fixed at epoch 2 discloses exactly bit at epoch 1, even
                # though both the initial and current bit remain independent.
                self.call("run", "leak", output, code=1)
                self.call("read", "leak", "r", code=2)

    def test_advance_rechecks_new_epoch_retention_before_publication(self):
        # Every prior state has a legal successor, but all successors have
        # exactly one possible target value even without sending any mail.
        self.init(POLICY + "retain r 2 values of bit;", edge="assume !next_bit;")
        self.call("advance", "0", data=START, code=1)
        self.assertIn("epoch=0", self.call("status"))

    def test_two_distinct_answers_leave_both_secret_values_possible(self):
        policy = (INPUTS + "observer r budget 2; allow r bit == fixed;"
                  "retain r 2 values of bit;")
        # The secret is stable. Each possible secret has a matching sequence
        # of the other input for every pair of equality answers.
        self.init(policy, edge="assume next_bit == prev_bit;")
        src = self.file("equal.ras", INPUTS + "reveal bit == fixed to r;")
        self.call("run", "first", src)
        self.call("advance", "0", data="false\nfalse\n")
        self.call("run", "second", src)
        self.assertEqual(self.call("read", "first", "r"), "false\n")
        self.assertEqual(self.call("read", "second", "r"), "true\n")

    def test_fixed_runtime_cannot_be_advanced(self):
        self.call("init", self.file("rules.rpl", POLICY), self.d, data=START)
        self.call("advance", "0", data=NEXT, code=2)

    def test_coalition_budget_combines_different_epochs_and_recipients(self):
        policy = (POLICY + "observer s budget 1; allow s bit;"
                  "coalition pair r s budget 1; allow pair bit;")
        self.init(policy)
        self.call("run", "first", self.source)
        self.call("advance", "0", data=NEXT)
        second = self.file("other.ras", "input bit: Bool; reveal bit to s;")
        self.call("run", "second", second, code=1)

    def test_grant_required_and_revocation_survives_advance(self):
        policy = (POLICY + "capability parent to r budget 1; allow parent bit;"
                  "capability child from parent budget 1; allow child bit;")
        self.init(policy, edge="assume next_bit == prev_bit;")
        src = self.file("grant.ras", "input bit: Bool; reveal bit to r via child;")
        grant = ("--grant", "child")
        self.call("run", "one", src, code=1)
        self.call("run", "one", src, *grant)
        self.call("advance", "0", data=START)
        self.call("run", "two", src, *grant)
        self.call("revoke", "parent")
        self.call("advance", "1", data=START)
        self.call("run", "three", src, *grant, code=1)
        self.assertEqual(self.call("read", "one", "r"), "false\n")

    def test_parent_capability_budget_spans_sibling_grants_and_epochs(self):
        policy = (INPUTS + "observer r budget 2; allow r bit;"
                  "capability root to r budget 1; allow root bit;"
                  "capability left from root budget 1; allow left bit;"
                  "capability right from root budget 1; allow right bit;")
        self.init(policy)
        for name, code in (("left", 0), ("right", 1)):
            if name == "right":
                self.call("advance", "0", data=NEXT)
            src = self.file(f"{name}.ras", INPUTS + f"reveal bit to r via {name};")
            self.call("run", name, src, "--grant", name, code=code)

    def test_advance_alone_invalidates_preparation(self):
        self.init()
        self.call("prepare", "waiting", self.source)
        self.call("advance", "0", data=NEXT)
        self.call("commit", "waiting", code=2)
        self.call("read", "waiting", "r", code=2)
        self.assertIn("stale=1", self.call("status"))
        self.call("run", "fresh", self.source)
        self.assertEqual(self.call("read", "fresh", "r"), "true\n")

    def test_pinned_relation_input_validation_and_epoch_precondition(self):
        policy = "input n: Int; assume n >= 0 && n <= 10; observer r budget 0;"
        self.init(policy, "assume next_n >= prev_n;", "7\n")
        (self.root / "edge.rpl").write_text("assume true;")
        (self.root / "rules.rpl").unlink()
        for invalid in ("", "true\n", "8\n9\n", "6\n", "11\n"):
            with self.subTest(data=invalid):
                self.call("advance", "0", data=invalid, code=2)
        self.call("advance", "0", data="8\n")
        for stale in ("0", "2", "-1", "bad"):
            with self.subTest(epoch=stale):
                self.call("advance", stale, data="9\n", code=2)
        self.call("advance", "1", data="9\n")
        self.assertIn("epoch=2", self.call("status"))

    def test_non_total_or_invalid_configuration_creates_no_session(self):
        policy = "input n: Int; assume n >= 0 && n <= 10; observer r budget 0;"
        # Strict increase has a successor for the actual 7, but none for legal 10.
        for edge in ("assume next_n > prev_n;", "assume false;", "assume next_n;",
                     "assume n == prev_n;", "assume next_missing == prev_n;"):
            with self.subTest(edge=edge):
                self.init(policy, edge, "7\n", code=(1, 2))
        self.init(inputs="false\n", code=(1, 2))
        self.init(options=("--backend", "wasm"), code=(1, 2))
        rules = (ROOT / "examples/effects/temperature.rpl").read_text()
        path = self.root / "alarm.sock"
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as peer:
            peer.bind(str(path))
            self.init(rules, "assume next_occupied == prev_occupied;", "45\ntrue\n",
                      options=("--socket", "alarm", path), code=(1, 2))

    def test_concurrent_advances_have_one_winner(self):
        self.init()

        def advance(data):
            return subprocess.run([*self.cli, "advance", self.d, "0"], text=True,
                                  input=data, capture_output=True, timeout=30)

        with ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(advance, (START, NEXT)))
        codes = [r.returncode for r in results]
        self.assertEqual(sorted(codes), [0, 2], results)
        self.assertTrue(all(not r.stdout for r in results))
        self.assertIn("epoch=1", self.call("status"))
        self.call("run", "read", self.source)
        self.assertEqual(self.call("read", "read", "r"), ("false\n", "true\n")[codes.index(0)])

    def test_wallet_floor_matches_all_21_legal_paths(self):
        files = ROOT / "examples/transitions"
        paths = [(a, b) for a in range(6) for b in range(a, 6)]
        for threshold in (3, 2):
            cells = {}
            for a, b in paths:
                cells.setdefault((a >= 2, b >= threshold), []).append((a, b))
            minimum = min(len({p[i] for p in cell})
                          for cell in cells.values() for i in (0, 1))
            self.assertEqual(minimum, 1 if threshold == 3 else 2)
            self.d = self.root / str(threshold)
            self.call("init", "--transition", files/"top-up.rpt", files/"wallet.rpl",
                      self.d, data="1\n")
            self.call("run", "yesterday", files/"at-least-2.ras")
            self.call("advance", "0", data="4\n")
            self.call("run", "today", files/f"at-least-{threshold}.ras", code=int(minimum < 2))
            self.assertEqual(self.call("read", "yesterday", "shop"), "false\n")
            if minimum >= 2:
                self.assertEqual(self.call("read", "today", "shop"), "true\n")

    def test_all_boolean_transition_relations_against_finite_model(self):
        rules = "input x: Bool; observer r budget 1; allow r x;"
        program = self.file("x.ras", "input x: Bool; reveal x to r;")
        for mask in range(16):
            with self.subTest(mask=mask):
                self.d = self.root / str(mask)
                paths = [(a, b) for a in range(2) for b in range(2)
                         if mask & (1 << (2*a + b))]
                terms = [f"({'!' if not a else ''}prev_x && {'!' if not b else ''}next_x)"
                         for a, b in paths]
                relation = "assume " + (" || ".join(terms) or "false") + ";"
                total = {a for a, _ in paths} == {0, 1}
                self.init(rules, relation, "false\n", code=0 if total else 2)
                if total:
                    self.call("run", "before", program)
                    self.call("advance", "0", data="true\n" if paths[0][1] else "false\n")
                    self.call("run", "after", program, code=int(len(paths) > 2))

    def test_text_fields_and_interleaved_policy_bindings(self):
        policy = ('input note: Text; let flag = note == "flag"; assume !flag; '
                  'input other: Bool; observer r budget 1; allow r other;')
        self.init(policy, 'assume prev_note == next_note; assume prev_other != next_other;',
                  "private Ω\r\nfalse")
        self.call("advance", "0", data="different\ntrue", code=2)
        self.call("advance", "0", data="private Ω\ntrue")
        self.call("run", "observe", self.file("other.ras", "input other: Bool; reveal other to r;"))
        self.assertEqual(self.call("read", "observe", "r"), "true\n")

    def test_prior_mail_can_block_a_silent_step(self):
        policy = POLICY + "retain r 2 values of fixed;"
        edge = "assume next_fixed == prev_bit;"
        # The relation alone permits both values of next_fixed. An earlier
        # message singles one out, even when the input field names differ.
        self.init(policy, edge)
        self.call("run", "old", self.source)
        self.call("advance", "0", data="true\nfalse\n", code=1)
        self.assertIn("epoch=0", self.call("status"))
        self.assertEqual(self.call("read", "old", "r"), "false\n")
        self.d = self.root / "no-mail"
        self.init(policy, edge)
        self.call("advance", "0", data="true\nfalse\n")

    def test_stable_answer_and_free_target_transfer_without_solver(self):
        rules = POLICY + "retain r 2 values of fixed; preserve r fixed;"
        self.init(rules, "assume true && prev_bit == next_bit;")
        self.call("run", "seed", self.source)
        derived = self.file("label.ras", "input bit: Bool; reveal !bit to r;")
        for i in range(3):
            self.call("advance", str(i), data="false\nfalse\n", offline=True)
            self.call("run", f"repeat-{i}", derived, offline=True)
        self.assertIn("epoch=3 retained=1 reused=3", self.call("status"))
        self.assertEqual(self.call("read", "seed", "r"), "false\n")
        self.assertEqual(self.call("read", "repeat-2", "r"), "true\n")
        novel = self.file("novel.ras", "input fixed: Bool; reveal fixed to r;")
        self.call("run", "novel", novel, code=2, offline=True)
        self.call("run", "novel", novel, code=1)

    def test_stable_target_transfers_but_new_observation_must_recheck_it(self):
        rules = (INPUTS + "observer r budget 2; allow r fixed; allow r fixed == bit;"
                 "retain r 2 values of bit; preserve r bit;")
        self.init(rules, "assume next_bit == prev_bit && next_fixed == prev_fixed;")
        first = self.file("fixed.ras", INPUTS + "reveal fixed to r;")
        self.call("run", "first", first)
        self.call("advance", "0", data=START, offline=True)
        self.call("prepare", "other", first, offline=True)
        self.call("commit", "other", offline=True)
        self.assertIn("retained=1 reused=1", self.call("status"))
        leak = self.file("compare.ras", INPUTS + "reveal bit == fixed to r;")
        self.call("run", "leak", leak, code=1)

    def test_conditional_equality_never_pins_a_field(self):
        edge = "assume prev_bit == next_bit || !next_bit;"
        self.init(edge=edge)
        self.call("run", "first", self.source)
        self.call("advance", "0", data=START)
        # Actual bit and source are unchanged. Three transcripts are possible.
        self.call("run", "new", self.source, code=2, offline=True)
        self.call("run", "new", self.source, code=1)
        self.d = self.root / "floor"
        self.init(POLICY + "retain r 2 values of bit;", edge + "assume !next_bit;")
        self.call("advance", "0", data=START, code=2, offline=True)
        self.call("advance", "0", data=START, code=1)

    def test_novel_to_one_recipient_even_when_coalition_knows(self):
        policy = (POLICY + "observer s budget 1; allow s bit; allow s fixed;"
                  "coalition group r s budget 2; allow group bit; allow group fixed;")
        self.init(policy, "assume prev_bit == next_bit;")
        self.call("run", "first", self.source)
        self.call("advance", "0", data=START)
        second = self.file("second.ras", INPUTS + "reveal bit to s;")
        self.call("run", "second", second)
        self.assertIn("retained=2 reused=0", self.call("status"))
        self.call("run", "third", self.file("other.ras", INPUTS + "reveal fixed to s;"), code=1)

    def test_solver_proved_repeat_omitted_before_later_split(self):
        self.init(edge="assume next_bit != prev_bit;")
        self.call("run", "first", self.source)
        self.call("advance", "0", data=NEXT)
        self.call("run", "second", self.source)
        self.assertIn("retained=1 reused=1", self.call("status"))
        self.assertEqual(self.call("read", "second", "r"), "true\n")
        self.call("advance", "1", data=START)
        request = self.file("request.ras", INPUTS + "request true by r when bit;")
        self.call("run", "known", request)
        self.assertEqual(self.call("read", "known", "r"), "absent\n")
        self.assertIn("retained=1 reused=2", self.call("status"))
        leak = self.file("hidden.ras", INPUTS + "reveal true to r when fixed;")
        self.call("run", "leak", leak, code=1)

    def test_capability_cannot_inherit_observer_knowledge(self):
        policy = (POLICY + "capability a to r budget 1; allow a bit;"
                  "capability b to r budget 0; allow b bit;")
        self.init(policy, "assume prev_bit == next_bit;")
        for name, code in (("a", 0), ("b", 1)):
            if name == "b":
                self.call("advance", "0", data=START)
            src = self.file(name, INPUTS + f"reveal bit to r via {name};")
            self.call("run", name, src, "--grant", name, code=code)

    def test_compressed_views_match_full_three_epoch_paths(self):
        # Keep every column in this oracle, including exact repeats. The
        # runtime omits redundant columns between separate CLI processes.
        from itertools import product
        states = list(product((False, True), repeat=2))
        data = lambda state: "".join(f"{str(x).lower()}\n" for x in state)
        relations = [
            ("true", lambda a, b: True),
            ("prev_bit == next_bit", lambda a, b: a[0] == b[0]),
            ("prev_bit != next_bit", lambda a, b: a[0] != b[0]),
            ("prev_fixed == next_bit", lambda a, b: a[1] == b[0]),
            ("prev_bit == next_fixed", lambda a, b: a[0] == b[1]),
            ("prev_bit == next_bit || !next_bit", lambda a, b: a[0] == b[0] or not b[0]),
        ]
        rules = INPUTS + "observer r budget 2; allow r bit; allow r fixed;"
        for rule in ("retain r 2 values of bit;", "preserve r bit;"):
            for i, (edge, legal) in enumerate(relations):
                with self.subTest(rule=rule, edge=edge):
                    self.d = self.root / f"{rule.split()[0]}-{i}"
                    self.init(rules + rule, f"assume {edge};", data(states[0]))
                    paths = [(x,) for x in states]
                    history = []

                    def safe(worlds, columns):
                        cells = {}
                        for w in worlds:
                            cells.setdefault(tuple(w[t][k] for t, k in columns), []).append(w)
                        # Both secret values occur at every epoch for all
                        # these relations, so preserve and retain 2 coincide.
                        return len(cells) <= 4 and all(
                            len({row[0] for row in rows}) == 2
                            for cell in cells.values() for rows in zip(*cell))

                    for epoch in range(3):
                        if epoch:
                            paths = [w + (x,) for w in paths for x in states if legal(w[-1], x)]
                            ok = safe(paths, history)
                            self.call("advance", str(epoch-1), data=data(paths[0][-1]), code=int(not ok))
                            if not ok:
                                break
                        for attempt in range(2):
                            proposal = history + [(epoch, 1)]
                            ok = safe(paths, proposal)
                            source = self.file("signal.ras", INPUTS + "reveal fixed to r;")
                            self.call("run", f"{epoch}-{attempt}", source, code=int(not ok))
                            if ok:
                                history = proposal
