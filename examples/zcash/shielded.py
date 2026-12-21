"""Run two synthetic z_getbalanceforaccount results through one Rust mailbox."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
DEFAULT_CLI = HERE.parents[1] / "compiler/target/release/raspelc"
MAX_BYTES = 4096
COIN = 100_000_000
MAX_MONEY = 21_000_000 * COIN


def unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("duplicate field")
    return obj


def reject_number(_):
    raise ValueError("expected an integer")


def snapshot(raw):
    """Strict zcashd result object, without the JSON-RPC envelope."""
    if len(raw) > MAX_BYTES:
        raise ValueError("oversize fixture")
    obj = json.loads(raw.decode("utf-8"), object_pairs_hook=unique,
                     parse_float=reject_number, parse_constant=reject_number)
    if (not isinstance(obj, dict) or set(obj) != {"pools", "minimum_confirmations"}
            or type(obj["minimum_confirmations"]) is not int or obj["minimum_confirmations"] != 1):
        raise ValueError("expected one confirmation")
    pools = obj["pools"]
    if not isinstance(pools, dict) or set(pools) - {"sapling", "orchard", "transparent"}:
        raise ValueError("unknown pool")
    # zcashd omits empty pools. Validate transparent funds but exclude them.
    amounts = {}
    for name, pool in pools.items():
        if (not isinstance(pool, dict) or set(pool) != {"valueZat"}
                or type(pool["valueZat"]) is not int or pool["valueZat"] <= 0):
            raise ValueError("invalid pool")
        amounts[name] = pool["valueZat"]
    available = amounts.get("sapling", 0) + amounts.get("orchard", 0)
    if sum(amounts.values()) > MAX_MONEY or available > 5 * COIN:
        raise ValueError("amount out of range")
    return available


def inputs(stream=None):
    if stream is None:
        with (HERE / "before.json").open("rb") as a, (HERE / "after.json").open("rb") as b:
            rows = a.read(MAX_BYTES + 1), b.read(MAX_BYTES + 1)
    else:
        rows = stream.readline(MAX_BYTES + 1), stream.readline(MAX_BYTES + 1)
        if stream.read(1):
            raise ValueError("expected two records")
    first, second = map(snapshot, rows)
    if second < first:
        raise ValueError("outside top-up model")
    return first, second


def run(cli, directory, first, second):
    state = directory / "wallet"
    env = dict(os.environ, RASPEL_Z3=str(directory / "no-solver"))

    def invoke(*args, value=None, output=b"", denied=False):
        data = b"" if value is None else f"{value}\n".encode()
        result = subprocess.run([cli, "runtime", *args], input=data, capture_output=True,
                                env=env, timeout=15)
        if (result.returncode != int(denied) or result.stdout != output
                or (denied and result.stderr.strip() != b"DENIED | no release committed")):
            raise RuntimeError("unexpected runtime result")
        return result.stdout

    def read(name, recipient, expected):
        answer = "true" if expected else "false"
        record = invoke("read", state, name, recipient, output=(answer + "\n").encode())
        return record.decode().strip()

    invoke("init", "--bounded", "--transition", HERE / "top-up.rpt", "--require-capabilities",
           HERE / "wallet.rpl", state, value=first)
    invoke("run", state, "order", HERE / "order.ras", "--grant", "checkout")
    order = read("order", "shop", first >= COIN)
    invoke("advance", state, "0", value=second)
    saved = state / "state.rruntime"
    before = saved.read_bytes()
    invoke("run", state, "upgrade", HERE / "upgrade.ras", "--grant", "quote", denied=True)
    if saved.read_bytes() != before:
        raise RuntimeError("denial changed the mailbox")
    invoke("run", state, "deposit", HERE / "deposit.ras", "--grant", "quote")
    deposit = read("deposit", "booking", second >= 2 * COIN)
    read("order", "shop", first >= COIN)
    return order, deposit


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stdin", action="store_true", help="two synthetic result objects, one per line")
    args = parser.parse_args()
    try:
        first, second = inputs(sys.stdin.buffer if args.stdin else None)
    except (ValueError, RecursionError, OSError):
        return "Invalid synthetic pair. See the fixture rules in README.md."
    try:
        with tempfile.TemporaryDirectory() as tmp:
            order, deposit = run(os.environ.get("RASPELC", DEFAULT_CLI), Path(tmp), first, second)
    except (RuntimeError, OSError, subprocess.TimeoutExpired):
        return "Mailbox verification failed. Check the release build and RASPELC."
    print(f"Day 1   Shop      1.0 ZEC   {order}")
    print("Day 2   Booking   1.2 ZEC   blocked")
    print(f"Day 2   Booking   2.0 ZEC   {deposit}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
