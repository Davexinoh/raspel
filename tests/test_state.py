"""End-to-end source and artifact tests for checked public transitions."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FINANCE = ROOT / 'examples/finance'
DEPOSIT = FINANCE / 'deposit.ras'
FULL = FINANCE / 'full.ras'
MAX = 2**64 - 1


@unittest.skipUnless(shutil.which('cargo'), 'needs Cargo')
class State(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        out = tempfile.TemporaryDirectory()
        cls.addClassCleanup(out.cleanup)
        if 'RASPELC' in os.environ:
            cls.cli = Path(os.environ['RASPELC']).resolve()
        else:
            subprocess.run(['cargo', 'build', '--locked', '--offline',
                            '--manifest-path', ROOT/'compiler/Cargo.toml',
                            '--target-dir', out.name], check=True)
            cls.cli = Path(out.name)/'debug/raspelc'

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def cli_state(self, *args, data='', status=0):
        result = subprocess.run([self.cli, 'state', *args], input=data, text=True,
                                capture_output=True, timeout=15)
        self.assertEqual(result.returncode, status, result)
        if status:
            self.assertFalse(result.stdout)
        return result.stdout.strip()

    def test_deposit_and_atomic_rejection(self):
        self.assertEqual(self.cli_state('eval', DEPOSIT, data='25 100 60 3'), '85 4')
        for words in ('0 1 0 0', '1 10 10 0', f'1 {MAX} {MAX} 0', f'25 100 60 {MAX}'):
            self.cli_state('eval', DEPOSIT, data=words, status=1)
        for words in ('', '-1 1 0 0', '1 2 0 0 0', f'{MAX+1} 2 0 0'):
            self.cli_state('eval', DEPOSIT, data=words, status=2)

    def test_full_dispatch(self):
        data = '2 50 100 30 80 0 0 0 0 0 ' + f'{MAX} '*6
        self.assertEqual(self.cli_state('eval', FULL, data=data), '1 40 35 0 0 0')
        for op in (0, 15, MAX):
            self.cli_state('eval', FULL, data=str(op)+data[1:], status=1)

    def test_only_public_words_cross_this_interface(self):
        source = self.dir/'p.ras'
        output = self.dir/'artifact'
        for bad in ('input', 'private input', 'secret input', 'public input'):
            data = DEPOSIT.read_text().replace('public input', bad, 1)
            if bad == 'public input':
                data = data.replace('public account', 'account')
            source.write_text(data)
            for target in ('build', 'evm'):
                self.cli_state(target, source, '-o', output, status=2)
                self.assertFalse(output.exists())
        self.cli_state('evm', FULL, '-o', output, status=2)
        self.assertFalse(output.exists())

    def test_reproducible_artifacts_and_no_clobber(self):
        for target, source in [('build', FULL), ('build', DEPOSIT), ('evm', DEPOSIT)]:
            out = self.dir/'program'
            self.cli_state(target, source, '-o', out)
            first = out.read_bytes()
            self.assertEqual(first.startswith(b'\x7fELF'), target == 'build')
            self.assertGreater(len(first), 64)
            out.write_bytes(b'keep')
            self.cli_state(target, source, '-o', out, status=2)
            self.assertEqual(out.read_bytes(), b'keep')
            out.unlink()
            self.cli_state(target, source, '-o', out)
            self.assertEqual(out.read_bytes(), first)
            out.unlink()

    @unittest.skipUnless(shutil.which('z3'), 'needs Z3')
    def test_trade_minimum_disclosure(self):
        g = ROOT/'examples/gloam'
        for src, status in [('floor.ras', 0), ('tight.ras', 1)]:
            result = subprocess.run([self.cli, 'prove', g/'size.rpl', g/src],
                                    text=True, capture_output=True, timeout=20)
            self.assertEqual(result.returncode, status, result)
            self.assertIn('DENY' if status else 'VERIFIED', result.stdout + result.stderr)
