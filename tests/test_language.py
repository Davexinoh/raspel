"""Black-box language checks against a fresh Rust compiler and mailbox runtime."""
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

ROOT = Path(__file__).resolve().parents[1]
Z3 = shutil.which(os.environ.get("RASPEL_Z3", "z3"))

RULES = """
input price: Int;
let valid = price >= 0;
input limit: Int;
assume valid;
let fits = price <= limit;
let covered = valid && fits;
observer merchant budget 1;
allow merchant covered;
"""
INPUTS = "input limit: Int; input price: Int;"
FUNCTIONS = """
fn fits(limit: Int, price: Int) -> Bool { price <= limit }
fn label(ok: Bool, yes: Text, no: Text) -> Text {
    let value = if ok { yes } else { no };
    value
}
fn quote(cap: Int, cost: Int) -> Text {
    let ok = fits(cap, cost);
    let value = label(ok, "covered", "short");
    value
}
"""
QUOTE = INPUTS + FUNCTIONS + "reveal quote(limit, price) to merchant;"


@unittest.skipUnless(shutil.which("cargo"), "requires Cargo")
class Language(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        build = TemporaryDirectory()
        cls.addClassCleanup(build.cleanup)
        subprocess.run(["cargo", "build", "--offline", "--locked", "--quiet",
                        "--target-dir", build.name, "--manifest-path",
                        ROOT / "compiler/Cargo.toml"], check=True)
        cls.compiler = Path(build.name) / "debug/raspelc"

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def source(self, name, text):
        path = self.root / name
        path.write_text(text)
        return path

    def invoke(self, *args, code=0, data=None, env=None):
        result = subprocess.run([self.compiler, *args], cwd=self.root, input=data, text=True,
                                env=env, capture_output=True, timeout=30)
        self.assertEqual(result.returncode, code, result)
        return result.stdout

    def ir(self, text, code=0):
        return self.invoke(self.source("in.ras", text), code=code)

    def test_parameter_results_nested_calls_and_repeated_arguments(self):
        # Keep both programs on one line so source locations match in the IR.
        inputs = "input a: Int; input b: Int;"
        functions = ("fn second(x: Int, y: Int) -> Int { y }"
                     "fn le(x: Int, y: Int) -> Bool { let ok = x <= y; ok }")
        called = ("reveal second(a, b) to r; reveal le(a, a) to r;"
                  "reveal le(second(a, b), second(b, a)) to r;")
        expanded = "reveal b to r; reveal a <= a to r; reveal b <= a to r;"
        self.assertEqual(self.ir(inputs + functions + called), self.ir(inputs + expanded))

    def test_invalid_parameters_arguments_and_result(self):
        fn = "fn f(x: Int, y: Bool) -> Bool { y }"
        for args in ("", "1", "1, true, 2", "false, true", "1, 2", "1 true", "1, true,"):
            with self.subTest(args=args):
                self.assertEqual(self.ir(fn + f"reveal f({args}) to r;", code=2), "")
        for declaration in ("fn f() -> Bool { true }",
                            "fn f(a: Bool,) -> Bool { a }",
                            "fn f(a: Bool b: Bool) -> Bool { b }",
                            "fn f(a: Bool, a: Int) -> Int { a }",
                            "fn f(a: Int, b: Bool) -> Int { b }"):
            with self.subTest(declaration=declaration):
                self.ir(declaration + "reveal true to r;", code=2)

    def test_function_locals_are_sequential_private_and_pure(self):
        for body in ("let v = b; let v = a; v", "let a = b; a", "let v = v; v",
                     "let v = later; let later = a; v", "let v = outer; v", "secret",
                     "later(a, b)", "f(a, b)", "let v = a; reveal v to r; v", "let v = b;"):
            with self.subTest(body=body):
                self.ir("input secret: Bool; let outer = true;"
                        "fn f(a: Bool, b: Bool) -> Bool {" + body + "}"
                        "fn later(x: Bool, y: Bool) -> Bool { x } reveal true to r;", code=2)
        fn = "fn f(a: Bool, b: Bool) -> Bool { let local = a && b; local }"
        for name in ("a", "b", "local"):
            with self.subTest(name=name):
                self.ir(fn + f"reveal {name} to r;", code=2)

    @unittest.skipUnless(Z3, "requires Z3")
    def test_policy_lets_do_not_export_values_or_accept_guest_definitions(self):
        rules = self.source("rules.rpl", RULES)
        for text in ("reveal covered to merchant;", "input covered: Bool; reveal covered to merchant;"):
            with self.subTest(text=text):
                self.invoke("prove", rules, self.source("guest.ras", text), code=2)
        guest = self.source("guest.ras", "let guest = true; reveal guest to merchant;")
        for binding in ("let x = guest;", "let x = y; input y: Bool;", "let x = y; let y = true;",
                        "let x = true; let x = false;", "input x: Bool; let x = false;",
                        "let x = true; input x: Bool;", "fn f(x: Bool) -> Bool { x }"):
            with self.subTest(binding=binding):
                bad = self.source("bad.rpl", binding + " observer merchant budget 0;")
                self.invoke("prove", bad, guest, code=2)

    @unittest.skipUnless(Z3, "requires Z3")
    def test_policy_aliases_authorize_only_the_declared_predicate(self):
        rules = self.source("rules.rpl", RULES)
        self.invoke("prove", rules, self.source("ok.ras", QUOTE))
        # Same identifier, different expression. The guest cannot redefine the policy.
        leak = INPUTS + FUNCTIONS + "let covered = fits(price, limit); reveal covered to merchant;"
        log = self.invoke("prove", rules, self.source("leak.ras", leak), code=1)
        self.assertIn("DENY merchant | authority", log)

    @unittest.skipUnless(os.name == "posix" and Z3, "requires Unix and Z3")
    def test_runtime_policy_input_order_and_fresh_derived_release(self):
        rules = self.source("rules.rpl", RULES)
        seed = self.source("seed.ras", INPUTS + "reveal price <= limit to merchant;")
        quote = self.source("quote.ras", QUOTE)
        offline = dict(os.environ, RASPEL_Z3=str(self.root / "missing"))
        self.invoke("runtime", "init", rules, "invalid", data="-1\n10\n", code=2)
        for price, expected in ((9, '"covered"'), (10, '"covered"'), (11, '"short"')):
            with self.subTest(price=price):
                directory = self.root / str(price)
                self.invoke("runtime", "init", rules, directory, data=f"{price}\n10\n")
                self.invoke("runtime", "run", directory, "seed", seed)
                self.invoke("runtime", "run", directory, "quote", quote,
                            "--specialize-known", env=offline)
                mail = self.invoke("runtime", "read", directory, "quote", "merchant")
                self.assertEqual(mail, expected + "\n")

    def test_argument_diagnostic_points_to_argument_and_names_parameter(self):
        fn = "fn fits(limit: Int, price: Int) -> Bool { price <= limit }"
        line = "reveal fits(20, true) to buyer;"
        p = self.source("bad.ras", fn + "\n" + line)
        result = subprocess.run([self.compiler, p], cwd=self.root, text=True,
                                capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 2)
        self.assertIn("expected Int, found Bool for 'price' in 'fits'", result.stderr)
        self.assertIn(" 2 | " + line + "\n   | " + " " * line.index("true") + "^", result.stderr)

    @unittest.skipUnless(Z3, "requires Z3")
    def test_preview_uses_accepted_prefix_but_never_writes_history(self):
        app = ROOT / "apps/reserve"
        policy = app / "rules.rpl"
        store, probe, match = (app / f"{name}.ras" for name in ("store", "partner", "match"))
        self.invoke("preview", policy, probe)
        output = self.invoke("preview", policy, store, probe, match, code=1)
        self.assertIn("DENY network", output)
        self.assertIn("REFINES network | widths before=2 step=2 proposed=3", output)
        self.assertIn("UNCHANGED network | widths before=2 step=1 proposed=2", output)
        self.assertIn("2 allowed, 1 blocked, no messages sent", output)
        self.assertIn("no new distinctions", self.invoke("preview", policy, store, store))
        self.invoke("preview", policy, code=2)
        self.assertEqual(list(self.root.iterdir()), [])
