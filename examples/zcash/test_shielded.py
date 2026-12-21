"""Strict result decoding and integration with a prebuilt release compiler."""
from io import BytesIO
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import shielded
else:
    import shielded


def row(pools):
    return b'{"minimum_confirmations":1,"pools":{' + pools + b'}}'


class Shielded(unittest.TestCase):
    def test_exact_amounts_and_omissions(self):
        self.assertEqual(shielded.inputs(), (110_000_000, 150_000_001))
        self.assertEqual(shielded.snapshot(row(b'')), 0)
        self.assertEqual(shielded.snapshot(row(b'"transparent":{"valueZat":123456789}')), 0)
        self.assertEqual(shielded.snapshot(row(b'"sapling":{"valueZat":1}')), 1)
        self.assertEqual(shielded.snapshot(row(b'"orchard":{"valueZat":500000000}')), 500_000_000)

    def test_strict_objects(self):
        for data in [
            b'{}', b'\xff', b'{"minimum_confirmations":true,"pools":{}}',
            b'{"minimum_confirmations":2,"pools":{}}',
            b'{"minimum_confirmations":1,"pools":{},"pools":{}}',
            b'{"minimum_confirmations":1,"pools":{},"extra":{}}',
            row(b'"unknown":{"valueZat":2}'), row(b'"sapling":{}'),
            row(b'"orchard":{"valueZat":1,"valueZat":2}'),
            row(b'"orchard":{"valueZat":1,"extra":2}'),
            row(b'"transparent":{"valueZat":2100000000000000},"orchard":{"valueZat":1}'),
            row(b'"sapling":{"valueZat":1},"orchard":{"valueZat":500000000}'),
            row(b'') + b' ' * shielded.MAX_BYTES,
        ]:
            with self.subTest(data=data), self.assertRaises(ValueError):
                shielded.snapshot(data)

    def test_integer_pool_amounts(self):
        for number in [b'0', b'-1', b'true', b'1.0', b'1e1', b'NaN', b'Infinity', b'"1"', b'null']:
            with self.subTest(number=number), self.assertRaises(ValueError):
                shielded.snapshot(row(b'"transparent":{"valueZat":' + number + b'}'))

    def test_pair(self):
        zero = row(b'') + b'\n'
        one = row(b'"orchard":{"valueZat":1}') + b'\n'
        self.assertEqual(shielded.inputs(BytesIO(zero + one)), (0, 1))
        self.assertEqual(shielded.inputs(BytesIO(one + one)), (1, 1))
        for pair in [one, one + zero, one + one + one]:
            with self.assertRaises(ValueError):
                shielded.inputs(BytesIO(pair))

    def test_mailbox(self):
        cli = os.environ.get("RASPELC", shielded.DEFAULT_CLI)
        for pair, expected in [(shielded.inputs(), ("true", "false")),
                               ((99_999_999, 200_000_000), ("false", "true")),
                               ((100_000_000, 100_000_000), ("true", "false"))]:
            with self.subTest(pair=pair), TemporaryDirectory() as tmp:
                self.assertEqual(shielded.run(cli, Path(tmp), *pair), expected)


if __name__ == "__main__":
    unittest.main()
