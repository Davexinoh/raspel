"""End-to-end checks of the Rust local runtime across separate OS processes."""
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
Z3 = shutil.which(os.environ.get("RASPEL_Z3", "z3"))
PROGRAMS = ROOT / "examples/session"
ADULT = PROGRAMS / "adult.ras"
OVER21 = PROGRAMS / "over21.ras"
WALLET = ROOT / "examples/symbolic/eligibility.rpl"


@unittest.skipUnless(os.name == "posix" and Z3 and shutil.which("cargo"),
                     "requires Unix, Cargo and Z3")
class Runtime(unittest.TestCase):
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
        self.snapshot = self.d / "state.rruntime"
        self.offline = dict(os.environ, RASPEL_Z3=str(self.root / "missing"))

    def call(self, cmd, *args, code=0, data=None, env=None, timeout=30):
        paths = args if cmd == "init" else (self.d, *args)
        result = subprocess.run([*self.cli, cmd, *paths], input=data, text=True,
                                capture_output=True, timeout=timeout, env=env)
        self.assertEqual(result.returncode, code, (args, result))
        if cmd != "read" or code:
            self.assertEqual(result.stdout, "")
        return result.stdout if cmd == "read" else result.stderr

    def init(self, policy=WALLET, inputs="19\n"):
        self.call("init", policy, self.d, data=inputs)

    def source(self, name, body):
        path = self.root / name
        path.write_text(body)
        return path

    def test_idempotent_delivery_and_group_budget(self):
        self.init()
        self.call("run", "first", ADULT)
        before = self.snapshot.read_bytes()
        self.assertEqual(self.call("read", "first", "app_a"), "true\n")
        self.call("read", "first", "app_b", code=2)
        self.call("read", "first", "public", code=2)
        self.call("run", "second", OVER21, code=1)
        self.call("read", "second", "app_b", code=2)
        self.assertIn("ALREADY COMMITTED", self.call("run", "first", ADULT, env=self.offline))
        self.call("run", "first", OVER21, code=2)
        self.assertEqual(before, self.snapshot.read_bytes())
        self.call("run", "repeat", PROGRAMS / "repeat.ras")
        self.assertEqual(self.call("read", "repeat", "app_a"), '"yes"\n')

    def test_prepared_source_pinned_and_generation_checked_without_solver(self):
        self.init()
        source = self.source("action.ras", ADULT.read_text())
        self.call("prepare", "a", source)
        self.call("prepare", "b", OVER21)
        self.call("read", "a", "app_a", code=2)
        source.write_text("input age: Int; reveal age to app_a;")
        self.call("run", "a", source, code=2)
        self.call("commit", "a", env=self.offline)
        self.assertEqual(self.call("read", "a", "app_a", env=self.offline), "true\n")
        self.assertIn("stale", self.call("commit", "b", code=2, env=self.offline))
        self.assertIn("committed=1 prepared=0 stale=1", self.call("status"))
        self.call("run", "retry", OVER21, code=1)

    def test_no_partial_multi_recipient_delivery(self):
        self.init(ROOT / "examples/symbolic/team.rpl", "true\nfalse\n")
        before = self.snapshot.read_bytes()
        self.call("run", "both", ROOT / "examples/symbolic/team.ras", code=1)
        for r in ("facilities", "scheduler"):
            self.call("read", "both", r, code=2)
        self.assertEqual(before, self.snapshot.read_bytes())

    def test_outbox_separation_and_absent_tag(self):
        rules = self.source("p.rpl", "input x: Bool; observer a budget 1; allow a x;"
                            "observer b budget 0;")
        source = self.source("p.ras", 'input x: Bool; reveal "absent" to a;'
                             'reveal false to a when x; reveal "public" to b;')
        self.init(rules, "false\n")
        self.call("run", "op", source)
        self.assertEqual(self.call("read", "op", "a"), '"absent"\nabsent\n')
        self.assertEqual(self.call("read", "op", "b"), '"public"\n')

    def test_adaptive_history_and_snapshot_binding(self):
        examples = ROOT / "examples/adaptive"
        policy = self.source("p.rpl", (examples / "score.rpl").read_text())
        self.init(policy, "60\n")
        policy.unlink()
        self.call("run", "q", examples / "followup.ras", code=1)
        self.call("run", "first", examples / "first.ras")
        self.call("run", "second", examples / "followup.ras")
        self.assertEqual(self.call("read", "first", "coach"), "true\n")
        self.assertEqual(self.call("read", "second", "coach"), "false\n")
        self.call("run", "silence", examples / "silence.ras", code=1)

    def test_fail_closed_on_bad_input_solver_or_storage(self):
        for bad in ("-1\n", "1\n2\n", "text\n", "", "9223372036854775808\n"):
            self.call("init", WALLET, self.d, data=bad, code=2)
            self.assertFalse(self.d.exists())
        self.init()
        self.assertEqual(self.d.stat().st_mode & 0o077, 0)
        self.assertEqual(self.snapshot.stat().st_mode & 0o077, 0)
        before = self.snapshot.read_bytes()
        self.call("init", WALLET, self.d, data="88\n", code=2)
        self.call("run", "a", ADULT, env=self.offline, code=2)
        self.call("run", "bad/id", ADULT, code=2)
        self.assertEqual(before, self.snapshot.read_bytes())
        self.snapshot.chmod(0o644)
        self.call("run", "a", ADULT, code=2)
        self.snapshot.chmod(0o600)
        self.snapshot.write_bytes(before[:-1])
        self.call("status", code=2)
        self.call("run", "a", ADULT, code=2)
        self.assertEqual(self.snapshot.read_bytes(), before[:-1])

    def test_concurrent_spend_and_retry(self):
        self.init()
        jobs = [subprocess.Popen([*self.cli, "run", self.d, key, source],
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                for key, source in (("a", ADULT), ("b", OVER21), ("a", ADULT))]
        results = [p.communicate(timeout=30) for p in jobs]
        codes = [p.returncode for p in jobs]
        self.assertIn(codes, ([0, 1, 0], [1, 0, 1]), (codes, results))
        self.assertTrue(all(not out for out, _ in results))
        self.assertIn("committed=1", self.call("status"))

    def test_slow_proof_cannot_block_commit_or_publish_stale_result(self):
        self.init()
        self.call("prepare", "first", ADULT)
        marker, resume = self.root / "started", self.root / "resume"
        pause = self.source("paused-z3", '#!/bin/sh\ntouch "$STARTED"\n'
                            'while [ ! -e "$RESUME" ]; do sleep 0.02; done\n'
                            'exec "$SOLVER" "$@"\n')
        pause.chmod(0o700)
        env = dict(os.environ, RASPEL_Z3=str(pause), SOLVER=str(Z3),
                   STARTED=str(marker), RESUME=str(resume))
        child = subprocess.Popen([*self.cli, "run", self.d, "second", OVER21],
                                 env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            for _ in range(250):
                if marker.exists():
                    break
                time.sleep(0.02)
            self.assertTrue(marker.exists())
            self.call("commit", "first", env=self.offline, timeout=4)
            self.assertEqual(self.call("read", "first", "app_a", timeout=4), "true\n")
        finally:
            resume.touch()
            out, err = child.communicate(timeout=30)
        self.assertEqual(child.returncode, 1, err)
        self.assertEqual(out, b"")
        self.call("read", "second", "app_b", code=2)
        self.assertIn("committed=1", self.call("status"))
