"""Receive actual synthetic alarm datagrams. No network service or credentials."""
from argparse import ArgumentParser
from pathlib import Path
import socket
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
CLI = HERE.parents[1] / "compiler/target/release/raspelc"


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--backend", default="rust", choices=("rust", "wasm", "wasm-process"))
    args = parser.parse_args()
    with TemporaryDirectory(dir="/tmp") as tmp, socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as peer:
        path = str(Path(tmp) / "alarm.sock")
        peer.bind(path)
        peer.setblocking(False)
        state = Path(tmp) / "state"

        def command(*argv, code=0, expected=None):
            result = subprocess.run([CLI, "runtime", *argv], capture_output=True,
                                    input=b"45\ntrue\n" if argv[0] == "init" else b"")
            print(result.stderr.decode().strip())
            if result.returncode != code or result.stdout:
                raise RuntimeError(f"unexpected runtime result {result}")
            if expected is not None:
                frame = peer.recv(32)
                if frame != expected:
                    raise RuntimeError("wrong datagram")
                print(f"listener received {frame.hex()} (high temperature)")
            try:
                peer.recv(32)
            except BlockingIOError:
                return
            raise RuntimeError("unexpected extra datagram")

        command("init", "--backend", args.backend, "--socket", "alarm", path,
                HERE / "temperature.rpl", state)
        grant = ("--grant", "alarm")
        command("run", state, "leak", HERE / "leak.ras", *grant, code=1)
        command("prepare", state, "first", HERE / "alarm.ras", *grant)
        command("commit", state, "first", *grant, expected=b"\x02")
        command("receipt", state, "first")
        command("commit", state, "first", *grant)
        command("run", state, "other", HERE / "attendance.ras", "--grant", "attendance", code=1)
        command("run", state, "second", HERE / "alarm.ras", *grant, expected=b"\x02")
        command("run", state, "third", HERE / "alarm.ras", *grant, code=1)
        command("status", state)


if __name__ == "__main__":
    main()
