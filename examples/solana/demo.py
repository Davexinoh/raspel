"""Two offline Solana getBalance responses, one Raspel wallet history."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
DEFAULT_CLI = HERE.parents[1] / "compiler/target/release/raspelc"
BASE_RESERVE = 10_000_000
MAX_BYTES = 16_384


def unsigned(text):
    # Decode JSON integers directly, including values above 2**53.
    if text.startswith("-") or len(text) > 20 or int(text) >= 2**64:
        raise ValueError("expected an unsigned 64-bit integer")
    return int(text)


def reject_number(_):
    raise ValueError("expected integer lamports and slots")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON field")
        result[key] = value
    return result


def snapshot(raw, request_id):
    """Validate this client's success envelope and return (slot, available)."""
    if len(raw) > MAX_BYTES:
        raise ValueError("response too large")
    reply = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object,
                       parse_int=unsigned, parse_float=reject_number, parse_constant=reject_number)
    if (not isinstance(reply, dict) or set(reply) != {"jsonrpc", "id", "result"}
            or reply["jsonrpc"] != "2.0" or type(reply["id"]) is not int or reply["id"] != request_id):
        raise ValueError("unexpected RPC envelope")
    result = reply["result"]
    if not isinstance(result, dict) or set(result) != {"context", "value"}:
        raise ValueError("unexpected RPC result")
    ctx, balance = result["context"], result["value"]
    if (not isinstance(ctx, dict) or set(ctx) - {"slot", "apiVersion"}
            or type(ctx.get("slot")) is not int or type(balance) is not int
            or ("apiVersion" in ctx and not isinstance(ctx["apiVersion"], str))):
        raise ValueError("invalid balance or context")
    if balance < BASE_RESERVE or balance - BASE_RESERVE >= 2**63:
        raise ValueError("outside the policy domain")
    return ctx["slot"], balance - BASE_RESERVE


def inputs(stream):
    if stream is None:
        with (HERE / "before.json").open("rb") as before, (HERE / "after.json").open("rb") as after:
            rows = before.read(MAX_BYTES + 1), after.read(MAX_BYTES + 1)
    else:
        rows = stream.readline(MAX_BYTES + 1), stream.readline(MAX_BYTES + 1)
        if stream.read(1):
            raise ValueError("expected exactly two lines")
    first_slot, first = snapshot(rows[0], 1)
    next_slot, second = snapshot(rows[1], 2)
    if next_slot <= first_slot or second < first:
        raise ValueError("expected a later slot and a nondecreasing balance")
    return first, second


def run(cli, directory, first, second, hold):
    state = directory / "wallet"

    def invoke(*args, available=None, deny=False):
        data = None if available is None else f"{available}\n{str(hold).lower()}\n"
        result = subprocess.run([cli, "runtime", *args], input=data, capture_output=True,
                                text=True, timeout=15)
        if deny:
            if (result.returncode != 1 or result.stdout
                    or result.stderr.strip() != "DENIED | no release committed"):
                raise RuntimeError("expected policy denial")
        elif result.returncode != 0:
            raise RuntimeError("runtime command failed")
        return result.stdout

    def answer(name, recipient, grant):
        invoke("run", state, name, HERE / (name + ".ras"), "--grant", grant)
        value = invoke("read", state, name, recipient)
        if value not in ("true\n", "false\n"):
            raise RuntimeError("invalid mailbox record")
        return value.strip()

    invoke("init", "--bounded", "--transition", HERE / "top-up.rpt", "--require-capabilities",
           HERE / "wallet.rpl", state, available=first)
    print("Shop     1.00 SOL   " + answer("order", "shop", "checkout"))
    invoke("advance", state, "0", available=second)
    saved = state / "state.rruntime"
    before = saved.read_bytes()
    invoke("run", state, "upgrade", HERE / "upgrade.ras", "--grant", "quote", deny=True)
    if saved.read_bytes() != before:
        raise RuntimeError("denial changed the snapshot")
    print("Partner  1.01 SOL   blocked")
    print("Partner  1.00 SOL   " + answer("match", "partner", "quote"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stdin", action="store_true", help="read two JSON lines instead of fixtures")
    parser.add_argument("--no-hold", action="store_true", help="disable the private extra reserve")
    args = parser.parse_args()
    try:
        first, second = inputs(sys.stdin.buffer if args.stdin else None)
    except (ValueError, RecursionError, OSError):
        return "Expected two valid getBalance replies for the top-up model. See README.md."
    try:
        with tempfile.TemporaryDirectory() as tmp:
            run(os.environ.get("RASPELC", DEFAULT_CLI), Path(tmp), first, second, not args.no_hold)
    except (RuntimeError, OSError, subprocess.TimeoutExpired):
        return "Raspel check failed. Verify the compiler build and RASPELC path."
    return 0


if __name__ == "__main__":
    sys.exit(main())
