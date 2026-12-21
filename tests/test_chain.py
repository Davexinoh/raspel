"""Public payload admission, proof ordering, and reproducible artifacts."""
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "examples/chain"
POLICY = "input x: Int; observer chain budget 0; knows chain x;"
GUEST = "input x: Int; reveal x == 42 to chain;"


@unittest.skipUnless(shutil.which("cargo") and shutil.which("z3"), "needs Cargo and Z3")
class Chain(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        if "RASPELC" in os.environ:
            cls.cli = Path(os.environ["RASPELC"]).resolve()
        else:
            subprocess.run(["cargo", "build", "--manifest-path", ROOT / "compiler/Cargo.toml",
                            "--locked", "--offline", "--target-dir", directory.name], check=True)
            cls.cli = Path(directory.name) / "debug/raspelc"

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.d = Path(tmp.name)

    def build(self, target, policy=POLICY, guest=GUEST, flags=(), expect=0, no_z3=False):
        rules = self.d / "policy.rpl"
        source = self.d / "program.ras"
        out = self.d / "artifact"
        rules.write_text(policy)
        source.write_text(guest)
        env = dict(os.environ, PATH="", RASPEL_Z3=str(self.d/"missing") if no_z3 else
                   os.environ.get("RASPEL_Z3", shutil.which("z3")))
        result = subprocess.run([self.cli, target, *flags, rules, source, "-o", out],
                                env=env, text=True, capture_output=True, timeout=30)
        self.assertEqual(result.returncode, expect, result)
        if expect:
            self.assertFalse(out.exists())
            return result.stderr
        artifact = out.read_bytes()
        out.unlink()
        return artifact, result.stdout

    def test_authorized_predicate_does_not_authorize_its_input(self):
        p, s = (EXAMPLES/"private.rpl").read_text(), (EXAMPLES/"private.ras").read_text()
        subprocess.run([self.cli, "prove", EXAMPLES/"private.rpl", EXAMPLES/"private.ras"],
                       check=True, capture_output=True)
        for target in ("sbpf", "evm"):
            for flags in ((), ("--no-rewrite",)):
                for extra in ("", "knows chain balance >= 1000000000;"):
                    message = self.build(target, p+extra, s, flags, expect=2, no_z3=True)
                    self.assertIn("public transaction would expose", message)

    def test_dead_secret_cannot_cross_the_abi(self):
        for target in ("sbpf", "evm"):
            self.assertIn("secret", self.build(target, "input secret: Bool;" + POLICY,
                                                expect=2, no_z3=True))

    def test_unsupported_contracts_never_produce_artifacts(self):
        for target in ("sbpf", "evm"):
            for policy, source in [
                (POLICY, "input x: Int; reveal x to chain;"),
                (POLICY, GUEST + "reveal true to chain;"),
                (POLICY, "input x: Int; reveal true to chain when x == 0;"),
                (POLICY + "observer second budget 0;", GUEST),
                (POLICY.replace("Int", "Text"), "reveal true to chain;"),
                (POLICY + "capability c to chain budget 1;", "reveal true to chain via c;"),
                (POLICY.replace("chain", "peer"), GUEST.replace("chain", "peer")),
            ]:
                self.build(target, policy, source, expect=2)
            self.build(target, flags=("--specialize-known",), expect=2)
            self.build(target, expect=2, no_z3=True)

    def test_public_proof_denial_is_not_ignored(self):
        for target in ("sbpf", "evm"):
            self.build(target, POLICY + "retain chain 2 values of x;", expect=1)

    def test_direct_artifacts_are_reproducible_without_toolchains(self):
        for target in ("sbpf", "evm"):
            data, _ = self.build(target)
            self.assertEqual(data, self.build(target)[0])
            if target == "sbpf":
                self.assertEqual(data[:7], b"\x7fELF\x02\x01\x01")
                self.assertEqual(struct.unpack_from("<I", data, 48), (3,))
                self.assertEqual(struct.unpack_from("<IIQQQQQQ", data, 64),
                                 (1, 1, 120, 1 << 32, 1 << 32, len(data)-120, len(data)-120, 8))
                self.assertLess(len(data), len(self.build(target, flags=("--no-rewrite",))[0]))
            else:
                self.assertEqual(data[-1], 0xf3)

    def test_assumption_rewrite_and_no_overwrite(self):
        p, s = (EXAMPLES/"quote.rpl").read_text(), (EXAMPLES/"quote.ras").read_text()
        for target in ("sbpf", "evm"):
            data, info = self.build(target, p, s)
            self.assertIn("rewrites=1", info)
            self.assertLess(len(data), len(self.build(target, p, s, ("--no-rewrite",))[0]))
            out = self.d / "existing"
            out.write_bytes(b"original")
            r = subprocess.run([self.cli, target, EXAMPLES/"quote.rpl", EXAMPLES/"quote.ras",
                                "-o", out], capture_output=True, timeout=30)
            self.assertEqual(r.returncode, 2)
            self.assertEqual(out.read_bytes(), b"original")
