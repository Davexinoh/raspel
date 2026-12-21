"""Four CPU kernels, six implementations per kernel, one checked C driver. No LTO."""
from argparse import ArgumentParser
import json
from math import ceil
import os
from pathlib import Path
import platform
from random import Random
import re
from statistics import median
from subprocess import run
from tempfile import TemporaryDirectory
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[1]
SOURCES = ROOT / "benchmarks/native"
EXAMPLE = ROOT / "examples/native"
INCLUDES = ROOT / "compiler/include"
COMPILER = ROOT / "compiler/target/release/raspelc"
KERNELS = ("clearance", "temperature", "bands", "fanout")


def call(*args):
    return run(args, check=True, capture_output=True, text=True, timeout=90).stdout.strip()


def compile_one(kernel, name, obj):
    lang, mode = name.split("/")
    source = "clearance" if kernel == "fanout" else kernel
    if lang == "raspel":
        flags = ["--no-rewrite"] if mode == "plain" else []
        program = (obj.parent if kernel == "fanout" else EXAMPLE) / f"{kernel}.ras"
        cmd = [COMPILER, "object", *flags, EXAMPLE / f"{source}.rpl", program]
    elif lang == "c":
        flags = ["-DROUTED"] if mode == "routed" else []
        if kernel == "fanout":
            flags.append("-DFANOUT")
        cmd = ["clang", "-std=c11", "-O3", *flags, "-I", INCLUDES, "-c", SOURCES / f"{source}.c"]
    else:
        flags = ["--cfg", "routed"] if mode == "routed" else []
        if kernel == "fanout":
            flags.extend(["--cfg", "fanout"])
        cmd = ["rustc", "--edition=2021", "--crate-type=lib", "-C", "opt-level=3",
               "-C", "panic=abort", *flags, "--emit=obj", SOURCES / f"{source}.rs"]
    start = perf_counter_ns()
    log = call(*cmd, "-o", obj)
    elapsed = (perf_counter_ns() - start) / 1_000_000
    stats = {"wall_ms": elapsed, "bytes": obj.stat().st_size}
    if lang == "raspel":
        stats.update({k: int(v) for k, v in re.findall(r"([a-z_]+)=(\d+)", log)})
        expected = {"clearance": 1, "temperature": 1, "bands": 16, "fanout": 128}
        if stats["rewrites"] != (expected[kernel] if mode == "optimized" else 0):
            raise RuntimeError(f"unexpected plan for {name}: {log}")
    return stats


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--builds", type=int, default=5)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--kernel", choices=KERNELS, help="benchmark only this workload")
    args = parser.parse_args()
    if min(args.samples, args.builds) < 1:
        parser.error("sample and build counts must be positive")
    names = ["raspel/optimized", "raspel/plain", "rust/direct", "rust/routed", "c/direct", "c/routed"]
    kernels = [args.kernel] if args.kernel else KERNELS
    data = {kernel: measure(args, names, kernel) for kernel in kernels}
    if args.json:
        env = {"os": platform.platform(), "rustc": call("rustc", "-Vv"),
               "clang": call("clang", "--version").splitlines()[0],
               "z3": call(os.getenv("RASPEL_Z3", "z3"), "-version"),
               "rows": 8192, "passes": 512, "warmups": 1, "shuffle_seed": 1138}
        args.json.write_text(json.dumps({"environment": env, "results": data}, indent=2) + "\n")


def measure(args, names, kernel):
    print(kernel)
    data = {name: {"compile": [], "ns_per_call": []} for name in names}
    rng = Random(1138)
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        if kernel == "fanout":
            # Reuse the clearance decision and its policy. All 128 copies
            # must be present in the output, regardless of optimization.
            clearance = (EXAMPLE / "clearance.ras").read_text()
            (root / "fanout.ras").write_text(clearance + "\n" + "reveal clears to auction;\n" * 127)
        driver = root / "driver.o"
        flags = [f"-D{kernel.upper()}"]
        call("clang", "-std=c11", "-O3", *flags, "-I", INCLUDES, "-c", SOURCES / "driver.c", "-o", driver)
        bins = {}
        for rep in range(-1, args.builds):
            for name in rng.sample(names, len(names)):
                binary = root / name.replace("/", "-")
                obj = binary.with_suffix(".o")
                obj.unlink(missing_ok=True)
                stats = compile_one(kernel, name, obj)
                if rep >= 0:
                    data[name]["compile"].append(stats)
                if rep == args.builds - 1:
                    call("clang", driver, obj, "-o", binary)
                    bins[name] = binary
        for rep in range(-1, args.samples):
            for name in rng.sample(names, len(names)):
                value = float(call(bins[name]))
                if rep >= 0:
                    data[name]["ns_per_call"].append(value)

    print("implementation       median ns/call    p95 ns/call    object build ms")
    for name in names:
        times = sorted(data[name]["ns_per_call"])
        build = median(s["wall_ms"] for s in data[name]["compile"])
        print(f"{name:20} {median(times):14.3f} {times[ceil(.95*len(times))-1]:14.3f} {build:18.2f}")
    return data


if __name__ == "__main__":
    main()
