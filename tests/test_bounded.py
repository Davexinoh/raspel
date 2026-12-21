"""Exact finite temporal checking across independent processes, without Z3."""
import itertools
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIELDS = "input x: Bool; input y: Bool; "
RULES = FIELDS + "observer a budget 1; allow a x;"
READ = "input x: Bool; reveal x to a;"


@unittest.skipUnless(os.name == "posix" and shutil.which("cargo"), "requires Unix and Cargo")
class Bounded(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        build = TemporaryDirectory()
        cls.addClassCleanup(build.cleanup)
        subprocess.run(["cargo", "build", "--quiet", "--locked", "--offline",
                        "--target-dir", build.name, "--manifest-path",
                        ROOT / "compiler/Cargo.toml"], check=True)
        cls.cli = Path(build.name) / "debug/raspelc"

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.mode = "session"
        self.d = self.root / "state"

    def file(self, name, text):
        path = self.root / name
        path.write_text(text)
        return path

    def call(self, cmd, *args, data="", code=0):
        path = self.d / ("state.rruntime" if self.mode == "runtime" else "history.rsession")
        old = path.read_bytes() if code and path.exists() else None
        args = (*args, self.d) if cmd == "init" else (self.d, *args)
        result = subprocess.run([self.cli, self.mode, cmd, *args], text=True, input=data,
                                capture_output=True, timeout=10,
                                env=dict(os.environ, RASPEL_Z3=str(self.root/"absent")))
        self.assertEqual(result.returncode, code, result)
        if code:
            if old is None:
                self.assertFalse(self.d.exists())
            else:
                self.assertEqual(old, path.read_bytes())
        if self.mode == "runtime" and cmd != "read":
            self.assertEqual(result.stdout, "")
            return result.stderr
        return result.stdout

    def init(self, policy=RULES, edge="assume true;", **kwargs):
        return self.call("init", "--bounded", "--transition", self.file("e", edge),
                         self.file("p", policy), **kwargs)

    def step(self, source, code=0):
        return self.call("step", self.file("s", source), code=code)

    def test_source_free_snapshot_survives_restart_and_merging(self):
        self.init()
        self.step(READ + " # UNIQUE_PROGRAM")
        self.file("p", "invalid")
        self.file("e", "assume false;")
        path = self.d / "history.rsession"
        self.assertNotIn(b"UNIQUE_PROGRAM", path.read_bytes())
        self.assertIn("representatives=1 max_transcripts=2", self.call("advance"))
        steady = path.read_bytes()
        for _ in range(4):
            self.call("advance")
            self.assertEqual(path.read_bytes(), steady)
        self.step(READ, code=1)
        path.write_bytes(steady[:-1])
        self.step(READ, code=2)

    def test_wallet_monotone_integer_pair(self):
        p = ROOT / "examples/transitions"
        self.call("init", "--bounded", "--transition", p/"top-up.rpt", p/"wallet.rpl")
        self.call("step", p/"at-least-2.ras")
        self.call("advance")
        self.call("step", p/"at-least-3.ras", code=1)
        self.assertIn("max_transcripts=3", self.call("step", p/"at-least-2.ras"))

    def test_scope_rules_and_presence(self):
        policy = (RULES + "observer b budget 1; allow b y;"
                  "coalition both a b budget 1; allow both x; allow both y;")
        self.init(policy)
        self.step(READ)
        self.call("advance")
        self.step("input y: Bool; reveal false to b when y;", code=1)
        self.step("input y: Bool; reveal y to a;", code=1)

    def test_permissions_follow_equal_allowed_histories_not_equal_endpoints(self):
        # y at time 1 is exactly an earlier allowed fact. It is disclosable
        # even though y itself is never listed and x may have changed.
        self.init(edge="assume next_y == prev_x;")
        y = "input y: Bool; reveal y to a;"
        self.step(y, code=1)
        self.call("advance")
        self.step(y)
        self.call("advance")
        self.step(y, code=1)

    def test_initial_knowledge_and_strict_request_prefix(self):
        self.init(FIELDS + "observer a budget 1; knows a x; allow a x;")
        ask = "input x: Bool; request true by a when x;"
        self.step(ask)
        self.call("advance")
        self.step(ask, code=1)
        self.step(READ + "request true by a when x;")
        self.step(ask)

    def test_idle_and_intermediate_targets(self):
        for rule in ("retain a 2 values of x;", "preserve a x;"):
            self.d = self.root / rule.split()[0]
            self.init(FIELDS + "observer a budget 2; allow a y;" + rule,
                      "assume next_y == prev_x;")
            self.call("advance")
            self.call("advance")
            self.step("input y: Bool; reveal y to a;", code=1)
        self.d = self.root / "idle"
        self.init(RULES + "retain a 2 values of y;", "assume !next_y;")
        self.call("advance", code=1)

    def test_old_answer_can_block_advance(self):
        self.init(RULES + "preserve a y;", "assume next_y == prev_x;")
        self.step(READ)
        self.call("advance", code=1)

    def test_legacy_snapshot_keeps_mask_order_until_next_transformation(self):
        # Produced by e3b4871 after revealing x >= 3 and advancing. Merging
        # repeated masks before checking canonical order flips these cells.
        self.init("input x: Int; assume x >= 0 && x <= 5; observer a budget 1; "
                  "allow a x >= 3; retain a 2 values of x;\n",
                  "assume next_x == if prev_x < 2 || prev_x == 3 { 0 } else { 1 };\n")
        path = self.d / "history.rsession"
        header = path.read_bytes().split(b"\n", 5)[:5]
        path.write_bytes(b"\n".join(header) + b"\n64\n" + b'6\n3\n3\n0\n0\n0\n0\n2\n1\n3\n2\n2\n3\n1\n1\n2\n2\n2\n1\n2\n1\n3\n2\n2\n2\n1\n2\n2\n3\n1\n2\n2\n')
        self.assertIn("representatives=2 max_transcripts=2", self.call("status"))
        self.call("advance", code=1)
        self.step("input x: Int; reveal true to a;")
        self.call("advance", code=1)

    def test_more_than_one_word_of_symbolic_regions(self):
        cuts = "".join(f"allow a x >= {i * 1000};" for i in range(35))
        status = self.init("input x: Int; observer a budget 1; retain a 1000 values of x;" + cuts,
                           "assume next_x == prev_x;")
        self.assertIn(f"states={1<<64} regions=71", status)
        self.step("input x: Int; reveal x >= 34000 to a;")
        self.call("advance")
        self.step("input x: Int; reveal x >= 34000 to a;")
        self.step("input x: Int; reveal x >= 33000 to a;", code=1)

    def test_multiword_masks_and_high_bit_authority(self):
        self.init("input x: Int; assume x >= 0 && x <= 64; observer a budget 1;"
                  "allow a x == 64;", "assume next_x == prev_x;")
        self.assertIn("states=65 regions=65", self.call("status"))
        self.step("input x: Int; reveal x == 64 to a;")
        self.call("advance")
        self.step("input x: Int; reveal x == 63 to a;", code=1)
        self.step("input x: Int; reveal x == 64 to a;")
        self.d = self.root / "bool"
        seven = "".join(f"input b{i}: Bool;" for i in range(7))
        self.assertIn("states=128", self.init(seven + "observer a budget 1; allow a b0;"))
        self.step("input b0: Bool; reveal b0 to a;")
        self.call("advance")
        self.step("input b0: Bool; reveal b0 to a;", code=1)

    def test_symbolic_full_signed_domain_and_guest_cuts(self):
        status = self.init("input x: Int; observer a budget 1; allow a x < 0;"
                           "retain a 1000000000 values of x;", "assume next_x >= prev_x;")
        self.assertIn(f"states={1<<64} regions=3", status)
        self.step("input x: Int; reveal x == 34219 to a;", code=1)
        self.step("input x: Int; reveal x == 9223372036854775807 to a;", code=1)
        self.step("input x: Int; reveal true to a when x == 33;", code=1)
        self.step("input x: Int; reveal x to a;", code=1)
        self.step("input x: Int; reveal x < 0 to a;")
        self.call("advance")
        self.step("input x: Int; reveal x < 0 to a;", code=1)
        self.d = self.root / "raw"
        self.init("input x: Int; observer a budget 1; allow a x < 0; preserve a x;")
        self.step("input x: Int; reveal x < 0 to a;", code=1)
        self.assertIn(str(1<<64), (self.d / "history.rsession").read_text())

    def test_unreachable_region_and_malformed_weight(self):
        self.init("input x: Int; observer a budget 0; preserve a x;", "assume next_x == 0;")
        self.step("input x: Int; reveal x == 50 to a;", code=1)
        self.call("advance")
        self.step("input x: Int; reveal x == 50 to a;")
        self.d = self.root / "corrupt"
        self.init("input x: Int; assume x >= 0 && x <= 999; observer a budget 1; preserve a x;")
        path = self.d / "history.rsession"
        before = path.read_bytes()
        self.assertIn(b"*998", before)
        for bad in (b"*999", b"*000", b"*997"):
            path.write_bytes(before.replace(b"*998", bad))
            self.call("advance", code=2)

    def test_zcash_top_up_uses_the_same_proof_in_the_mailbox(self):
        p = ROOT / "examples/zcash"
        self.mode = "runtime"
        self.call("init", "--bounded", "--transition", p/"top-up.rpt", p/"wallet.rpl",
                  data="110000000\n")
        self.call("run", "first", p/"order.ras", "--grant", "checkout")
        self.call("advance", "0", data="1000000\n", code=2)
        self.call("advance", "0", data="160000000\n")
        self.call("run", "bad", p/"upgrade.ras", "--grant", "quote", code=1)
        self.call("run", "safe", p/"deposit.ras", "--grant", "quote")
        self.assertEqual(self.call("read", "first", "shop"), "true\n")
        self.assertEqual(self.call("read", "safe", "booking"), "false\n")

    def test_fail_closed_domain_validation(self):
        self.init("input x: Int; observer a budget 1;", "assume next_x != prev_x;", code=2)
        self.init("input x: Int; observer a budget 1; knows a x;", code=2)
        self.init("input x: Int; observer a budget 1; allow a x;", code=2)
        for fields in ["input x: Text;", "input x: Int; input y: Int;",
                       "".join(f"input b{i}: Bool;" for i in range(10)),
                       "input x: Int; assume x > 0 && x < 1;"]:
            self.init(fields + "observer a budget 1;", code=2)
        self.init(edge="assume prev_x;", code=2)
        self.init(RULES + "retain a 3 values of x;", code=1)
        status = self.init("input n: Int; assume 0 <= n && 64 > n;"
                           "observer a budget 1; retain a 32 values of n; allow a n >= 32;")
        self.assertIn("states=64", status)
        self.step("input n: Int; reveal n >= 32 to a;")
        self.call("advance")

    def test_runtime_atomic_preparation_grants_and_revocation(self):
        self.mode = "runtime"
        self.init(RULES + "capability c to a budget 1; allow c x;",
                  data="true\nfalse\n")
        src = self.file("s", "input x: Bool; reveal x to a via c;")
        grant = ("--grant", "c")
        self.call("run", "missing", src, code=1)
        self.call("prepare", "draft", src, *grant)
        self.call("advance", "0", data="false\nfalse\n")
        self.call("commit", "draft", *grant, code=2)
        self.call("prepare", "real", src, *grant)
        self.call("commit", "real", *grant)
        self.call("advance", "1", data="true\ntrue\n")
        self.call("run", "again", src, *grant, code=1)
        self.assertIn("ALREADY COMMITTED", self.call("run", "real", src, *grant))
        self.assertEqual(self.call("read", "real", "a"), "false\n")
        self.call("revoke", "c")
        self.call("run", "revoked", src, *grant, code=1)
        self.assertIn("epoch=2 bounded", self.call("status"))

    def test_runtime_checks_actual_edge_and_old_mail(self):
        self.mode = "runtime"
        self.init(edge="assume prev_x != next_x;", data="true\nfalse\n")
        src = self.file("s", READ)
        self.call("run", "day1", src)
        self.call("advance", "0", data="true\ntrue\n", code=2)
        self.call("advance", "0", data="false\nfalse\n")
        self.call("advance", "0", data="true\ntrue\n", code=2)
        self.call("run", "day2", src)
        self.assertEqual(self.call("read", "day1", "a"), "true\n")
        self.assertEqual(self.call("read", "day2", "a"), "false\n")

    def test_boolean_paths_against_independent_enumeration(self):
        # Each pair of fields is (protected bit, released signal).
        states = list(itertools.product((0, 1), repeat=2))
        for idx, (expr, legal) in enumerate([
            ("true", lambda a, b: True),
            ("next_y == prev_y", lambda a, b: a[1] == b[1]),
            ("next_y == prev_x", lambda a, b: b[1] == a[0]),
            ("next_x == prev_y", lambda a, b: b[0] == a[1]),
            ("next_x == prev_x || next_y", lambda a, b: a[0] == b[0] or b[1]),
            ("next_y == (prev_x == prev_y)", lambda a, b: b[1] == (a[0] == a[1])),
        ]):
            self.d = self.root / str(idx)
            self.init(FIELDS + "observer a budget 2; allow a y; retain a 2 values of x;",
                      f"assume {expr};")
            paths = [(x,) for x in states]
            history = []

            def safe(worlds, columns):
                groups = {}
                for w in worlds:
                    groups.setdefault(tuple(w[i][1] for i in columns), []).append(w)
                return len(groups) <= 4 and all(
                    len({x for x, _ in row}) >= 2
                    for cell in groups.values() for row in zip(*cell))

            for epoch in range(4):
                if epoch:
                    paths = [w+(x,) for w in paths for x in states if legal(w[-1], x)]
                    ok = safe(paths, history)
                    self.call("advance", code=int(not ok))
                    if not ok:
                        break
                ok = safe(paths, history+[epoch])
                self.step("input y: Bool; reveal y to a;", code=int(not ok))
                if ok:
                    history.append(epoch)
