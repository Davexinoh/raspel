"""CPU kernels with a shared checked C driver and optional table and block baselines. No LTO."""
from argparse import ArgumentParser
import json
from math import ceil
import os
from pathlib import Path
import platform
from random import Random
import re
from shutil import copyfile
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
RECORDS = ("redact", "clip")
CHOICE_NAMES = ("raspel/optimized", "raspel/plain", "raspel/selector",
                "rust/direct", "rust/selector", "rust/helpers",
                "c/direct", "c/selector", "c/helpers")


def write_choices(root):
    """Build the same unrolled 64 decisions in all three languages."""
    inputs = ["a", "b"] + [f"x{i}" for i in range(126)]
    prefix = "".join(f"input {x}: {'Bool' if i < 2 else 'Int'};\n" for i, x in enumerate(inputs))
    (root / "choices.rpl").write_text(prefix + "observer r budget 64;\n"
                                      + "".join(f"allow r {x};\n" for x in inputs))
    for selector in (False, True):
        mode = "selector" if selector else "direct"
        ras = [prefix]
        c = ['#include "raspel.h"',
             'int32_t raspel_eval(const int64_t *p, uint64_t n, int64_t *out, uint64_t words) {',
             'if (!p || !out || n != 128 || words != 128) return 2;',
             'if ((uint64_t)p[0] > 1 || (uint64_t)p[1] > 1) return 2;']
        rs = ['#![no_std]', '#[no_mangle]',
              'pub unsafe extern "C" fn raspel_eval(p: *const i64, n: u64, out: *mut i64, words: u64) -> i32 {',
              'if p.is_null() || out.is_null() || n != 128 || words != 128 { return 2; }',
              'if (*p as u64) > 1 || (*p.add(1) as u64) > 1 { return 2; }']
        # The ABI permits overlapping buffers. Capture every input first.
        c_loads = [f"const int64_t {x} = p[{j}];" for j, x in enumerate(inputs)]
        rs_loads = [f"let {x} = *p.add({j});" for j, x in enumerate(inputs)]
        if selector:
            # Keep the same validation and decision bodies for a second
            # control that limits register pressure to one slot at a time.
            c_helpers = [c[0], '#include <string.h>']
            rs_helpers = [rs[0]]
            c_main = c[1:] + ["int64_t snap[128]; memcpy(snap, p, sizeof snap);"]
            rs_main = rs[1:] + ["let snap = *(p as *const [i64; 128]);"]
        c.extend(c_loads)
        rs.extend(rs_loads)
        for i in range(64):
            # Coprime stride for distinct windows. Each comparison has
            # a fresh right operand, so any level can be the first miss.
            start = 5 * i
            c_start, rs_start = len(c), len(rs)
            value = "a"
            for j in reversed(range(30)):
                left = (start + j % 2) % 126
                right = (start + 2 + j) % 126
                guard = f"x{left} >= x{right}"
                name = f"v{i}_{j}"
                if selector:
                    # Compute whether a wins. Failing an even comparison
                    # chooses a immediately, failing an odd one chooses b.
                    if j == 29:
                        expr = guard
                    elif j % 2:
                        expr = f"({guard}) & {value}"
                    else:
                        expr = f"(x{left} < x{right}) | {value}"
                    ras.append(f"let {name} = {expr.replace('&', '&&').replace('|', '||')};")
                    c.append(f"const int {name} = {expr};")
                    rs.append(f"let {name} = {expr};")
                else:
                    leaf = "b" if j % 2 else "a"
                    expr = f"if {guard} {{ {value} }} else {{ {leaf} }}"
                    ras.append(f"let {name} = {expr};")
                    c.append(f"const int64_t {name} = {guard} ? {value} : {leaf};")
                    rs.append(f"let {name} = {expr};")
                value = name
            result = f"if {value} {{ a }} else {{ b }}" if selector else value
            c_result = f"{value} ? a : b" if selector else value
            ras.append(f"reveal {result} to r;")
            c.append(f"out[{2*i}] = 1; out[{2*i+1}] = {c_result};")
            rs.append(f"*out.add({2*i}) = 1; *out.add({2*i+1}) = {result};")
            if selector:
                reads = [0, 1] + [2 + (start + k) % 126 for k in range(32)]
                c_helpers.append(f"static __attribute__((noinline)) void slot{i}(const int64_t *p, int64_t *out) {{")
                rs_helpers.append(f"#[inline(never)] unsafe fn slot{i}(p: *const i64, out: *mut i64) {{")
                c_helpers.extend(c_loads[k] for k in sorted(reads))
                rs_helpers.extend(rs_loads[k] for k in sorted(reads))
                c_helpers.extend(c[c_start:] + ["}"])
                rs_helpers.extend(rs[rs_start:] + ["}"])
                c_main.append(f"slot{i}(snap, out);")
                rs_main.append(f"slot{i}(snap.as_ptr(), out);")
        if selector:
            (root / "choices_helpers.c").write_text("\n".join(c_helpers + c_main + ["return 0; }"]) + "\n")
            (root / "choices_helpers.rs").write_text("\n".join(rs_helpers + rs_main + ["0 }"]) + "\n")
        for ext, lines in (("ras", ras), ("c", c + ["return 0; }"]), ("rs", rs + ["0 }"])):
            (root / f"choices_{mode}.{ext}").write_text("\n".join(lines) + "\n")


def call(*args):
    return run(args, check=True, capture_output=True, text=True, timeout=90).stdout.strip()


def write_tables(root, cuts):
    """Store exact thresholds in output order, using the narrowest unsigned type."""
    largest = max(cuts)
    bits = next(width for width in (8, 16, 32, 64) if largest < 1 << width)
    values = ", ".join(map(str, cuts))
    (root / "cuts.h").write_text(f"static const uint{bits}_t CUTS[SLOTS] = {{{values}}};\n")
    (root / "cuts.rs").write_text(f"static CUTS: [u{bits}; SLOTS] = [{values}];\n")
    (root / "table_width.rs").write_text(f"{table_block_width(len(cuts))}\n")
    return bits


def block_width(slots, period):
    """Match the compiler's preferred widths when the period fits."""
    width = 32 if 32 % period == 0 else period * ((8 + period - 1) // period)
    return min(slots, width)


def table_block_width(slots):
    """Minimize the tail, breaking ties in favor of the widest table loop."""
    if slots < 16:
        return slots
    return min(range(32, 15, -1), key=lambda width: slots % width)


def prepare(root, kernel, slots, descending=False, stride=1, period=1, tables=False, guarded=False,
            guarded_routed=False, known_guard=False):
    """Generate matching inputs before the compiler timers start."""
    guarded = guarded or guarded_routed
    if kernel == "choices":
        return write_choices(root)
    if kernel in RECORDS:
        fields = [f"x{i}" for i in range(slots)]
        redact = kernel == "redact"
        prefix = "input show: Bool;\n" if redact else "input lo: Int; input hi: Int;\n"
        prefix += "".join(f"input {x}: Int;\n" for x in fields)
        names = (["show"] if redact else ["lo", "hi"]) + fields
        domain = "" if redact else "assume lo <= hi;\n"
        # One additional absent tuple is possible under redaction.
        rules = domain + f"observer sink budget {64 * slots + int(redact)};\n"
        if known_guard:
            rules += "knows sink show;\n"
            # Give both controls the same opportunity to expand a fixed
            # layout. Generate source before any compiler clock starts.
            (root / "unrolled.h").write_text("".join(
                f"out[{2*i}] = 1; out[{2*i+1}] = fields[{i}];\n" for i in range(slots)))
            (root / "unrolled.rs").write_text("{\n" + "".join(
                f"*out.add({2*i}) = 1; *out.add({2*i+1}) = *fields.add({i});\n"
                for i in range(slots)) + "}\n")
        (root / f"{kernel}.rpl").write_text(prefix + rules + "".join(f"allow sink {x};\n" for x in names))
        (root / f"{kernel}.ras").write_text(prefix + "".join(
            f"reveal {x} to sink when show;\n" if redact else
            f"reveal if {x} < lo {{ lo }} else {{ if {x} > hi {{ hi }} else {{ {x} }} }} to sink;\n"
            for x in fields))
        copyfile(SOURCES / "records.rs", root / "records.rs")
        (root / "slots.rs").write_text(f"{slots}\n")
        return
    if kernel not in ("bands", "fanout"):
        return
    source = "clearance" if kernel == "fanout" else kernel
    copyfile(SOURCES / f"{source}.rs", root / f"{source}.rs")
    (root / "slots.rs").write_text(f"{slots}\n")
    if kernel == "bands":
        (root / "width.rs").write_text(f"{block_width(slots, period)}\n")
        (root / "period.rs").write_text(f"{period}\n")
        (root / "stride.rs").write_text(f"{stride}\n")
    if kernel == "fanout":
        clearance = (EXAMPLE / "clearance.ras").read_text()
        (root / "fanout.ras").write_text(clearance + "\n" + "reveal clears to auction;\n" * (slots - 1))
        return
    cuts = [stride * (i + 1) + i % period for i in range(slots)]
    if descending:
        cuts.reverse()
    prefix = "input reading: Int; input pivot: Int; input ceiling: Int;\n"
    if guarded:
        (root / ("direct.ras" if guarded_routed else "bands.ras")).write_text(
            prefix + "let active = reading >= pivot;\n" + "".join(
                f"reveal reading >= {i} to panel when active;\n" for i in cuts))
    if guarded and not guarded_routed:
        # n + 1 possible present patterns and one absent vector.
        (root / "bands.rpl").write_text(
            prefix + f"assume reading <= ceiling; observer panel budget {(slots + 1).bit_length()};\n"
            + "allow panel reading; allow panel pivot;\n")
    elif guarded_routed or slots != 16 or descending or stride != 1:
        # With a known guard, each baseline cell contains either a
        # constant absence or at most slots + 1 threshold patterns.
        permissions = ("knows panel reading >= pivot; allow panel reading;\n" if guarded_routed else
                       "".join(f"allow panel reading >= {i};\n" for i in cuts))
        suffix = " when upper" if guarded_routed else ""
        (root / "bands.rpl").write_text(
            prefix + f"assume reading <= ceiling; observer panel budget {slots.bit_length()};\n"
            + permissions)
        (root / "bands.ras").write_text(
            prefix + "let upper = reading >= pivot;\n" + "".join(
                f"reveal if upper {{ pivot >= {i} || reading >= {i} }} "
                f"else {{ pivot >= {i} && reading >= {i} }} to panel{suffix};\n" for i in cuts))
    if tables:
        return write_tables(root, cuts)


def compile_one(kernel, name, obj, slots, descending=False, stride=1, period=1, guarded=False,
                guarded_routed=False):
    guarded = guarded or guarded_routed
    lang, mode = name.split("/")
    table = mode.startswith("table-")
    mode = mode.removeprefix("table-")
    width = None
    if mode in ("translated", "blocked", "hinted"):
        width = table_block_width(slots) if table else block_width(slots, period)
    source = "clearance" if kernel == "fanout" else kernel
    if lang == "raspel":
        flags = ["--no-rewrite"] if mode in ("plain", "selector") else []
        if mode == "known":
            flags.append("--specialize-known")
        custom = kernel == "bands" and (guarded or slots != 16 or descending or stride != 1)
        rules = obj.parent if custom or kernel in RECORDS else EXAMPLE
        program = (obj.parent if kernel == "fanout" else rules) / f"{kernel}.ras"
        if mode == "direct":
            program = obj.parent / "direct.ras"
        if kernel == "choices":
            rules = obj.parent
            program = rules / ("choices_selector.ras" if mode == "selector" else "choices_direct.ras")
        cmd = [COMPILER, "object", *flags, rules / f"{source}.rpl", program]
    elif lang == "c":
        flags = ["-DROUTED"] if mode == "routed" else []
        if kernel in RECORDS:
            source = "records"
            flags.append(f"-D{kernel.upper()}")
            if mode == "unrolled":
                flags.extend(["-DSTREAM", "-DUNROLLED", "-I", obj.parent])
            elif mode in ("mask", "stream"):
                flags.append("-D" + mode.upper())
        if kernel in ("bands", "fanout", *RECORDS):
            flags.append(f"-DSLOTS={slots}")
        if kernel == "bands":
            flags.extend([f"-DSTRIDE={stride}LL", f"-DPERIOD={period}"])
        if guarded:
            flags.append("-DGUARDED")
        if width is not None:
            flags.append(f"-DBLOCK={width}")
        if mode == "hinted":
            flags.append("-DLOOP_HINTS")
        if table:
            flags.extend(["-DTABLE", "-I", obj.parent])
        elif descending:
            flags.append("-DDESCENDING")
        path = obj.parent / f"choices_{mode}.c" if kernel == "choices" else SOURCES / f"{source}.c"
        cmd = ["clang", "-std=c11", "-O3", *flags, "-I", INCLUDES, "-c", path]
    else:
        flags = ["--cfg", "routed"] if mode == "routed" else []
        if guarded:
            flags.extend(["--cfg", "guarded"])
        if width is not None:
            flags.extend(["--cfg", "table_blocked" if table else "translated"])
        if table:
            flags.extend(["--cfg", "table"])
        elif kernel == "bands":
            flags.extend(["--cfg", "custom_stride"])
        if descending:
            flags.extend(["--cfg", "descending"])
        rust = SOURCES
        if kernel in RECORDS:
            source = "records"
            rust = obj.parent
            flags.extend(["--cfg", kernel])
            if mode == "unrolled":
                flags.extend(["--cfg", "stream", "--cfg", "unrolled"])
            elif mode in ("mask", "stream"):
                flags.extend(["--cfg", mode])
        if kernel in ("bands", "fanout"):
            flags.extend(["--cfg", "custom_slots"])
            rust = obj.parent
        path = obj.parent / f"choices_{mode}.rs" if kernel == "choices" else rust / f"{source}.rs"
        cmd = ["rustc", "--edition=2021", "--crate-type=lib", "-C", "opt-level=3",
               "-C", "panic=abort", *flags, "--emit=obj", path]
    start = perf_counter_ns()
    log = call(*cmd, "-o", obj)
    elapsed = (perf_counter_ns() - start) / 1_000_000
    stats = {"wall_ms": elapsed, "bytes": obj.stat().st_size}
    if width is not None:
        stats["block_width"] = width
    if lang == "raspel":
        stats.update({k: int(v) for k, v in re.findall(r"([a-z_]+)=(\d+)", log)})
        # Direct guarded tests require no substitutions. Masked choices
        # become eligible for the shared proof at 64 slots.
        bands = slots if not guarded or (guarded_routed and slots >= 64) else 0
        expected = {"clearance": 1, "temperature": 1, "bands": bands, "fanout": slots,
                    "choices": 0, "redact": min(32, slots), "clip": 0}
        rewrites = expected[kernel] if mode in ("optimized", "known") else 0
        if mode == "known":
            active = 64 <= slots <= 256
            if stats.get("specialized") != int(active) or (active and stats["queries"] != 0):
                raise RuntimeError(f"unexpected guard specialization: {log}")
            if active:
                rewrites = slots
        shared = guarded_routed and rewrites > 0
        if (stats["slots"] != slots or stats["rewrites"] != rewrites
                or (shared and stats["queries"] != 1)):
            raise RuntimeError(f"unexpected plan for {name}: {log}")
    return stats


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--builds", type=int, default=5)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--kernel", choices=(*KERNELS, "choices", *RECORDS), help="benchmark only this workload")
    parser.add_argument("--slots", type=int, help="outputs for bands (1–1024), fanout (1–8192), redact or clip (1–256)")
    parser.add_argument("--stride", type=int, help="base spacing between bands (default 1)")
    parser.add_argument("--period", type=int, help="add repeating offsets 0 through period-1 to bands")
    parser.add_argument("--tables", action="store_true", help="also time Rust and C with precomputed bands")
    guards = parser.add_mutually_exclusive_group()
    guards.add_argument("--guarded", action="store_true", help="release bands only when reading >= pivot")
    guards.add_argument("--guarded-routed", action="store_true",
                        help="route bands through a pivot when the observer knows the guard")
    parser.add_argument("--known-guard", action="store_true",
                        help="declare the redaction flag known and test specialization and streaming controls")
    parser.add_argument("--guard-percent", type=int, metavar="N",
                        help="target percent of timed rows with a true guard (0–100)")
    parser.add_argument("--translated", action="store_true",
                        help="add Rust and C block loops and a hinted C loop, also for --tables")
    parser.add_argument("--descending", action="store_true", help="emit bands in descending threshold order")
    parser.add_argument("--passes", type=int, help="passes over 8192 rows (default 512, choices 8, records 32)")
    args = parser.parse_args()
    if args.passes is None:
        args.passes = {"choices": 8, "redact": 32, "clip": 32}.get(args.kernel, 512)
    if args.stride is not None and args.kernel != "bands":
        parser.error("--stride requires --kernel bands")
    if args.stride is None:
        args.stride = 1
    if args.period is not None and args.kernel != "bands":
        parser.error("--period requires --kernel bands")
    if args.period is None:
        args.period = 1
    for option in ("guarded", "guarded-routed", "translated", "tables", "descending"):
        if getattr(args, option.replace("-", "_")) and args.kernel != "bands":
            parser.error(f"--{option} requires --kernel bands")
    args.guarded = args.guarded or args.guarded_routed or args.kernel == "redact"
    if args.known_guard and args.kernel != "redact":
        parser.error("--known-guard requires --kernel redact")
    if args.guard_percent is not None:
        if not args.guarded:
            parser.error("--guard-percent requires --guarded or --guarded-routed or --kernel redact")
        if not 0 <= args.guard_percent <= 100:
            parser.error("--guard-percent must be between 0 and 100")
    if args.slots is not None:
        limit = {"bands": 1024, "fanout": 8192, "redact": 256, "clip": 256}.get(args.kernel)
        if limit is None:
            parser.error("--slots requires --kernel bands, fanout, redact or clip")
        if not 1 <= args.slots <= limit:
            parser.error(f"{args.kernel} requires between 1 and {limit} slots")
    if not 1 <= args.passes <= 262143:
        parser.error("passes must be positive and total calls must fit a signed 32-bit integer")
    if min(args.samples, args.builds) < 1:
        parser.error("sample and build counts must be positive")
    names = ["raspel/optimized", "raspel/plain", "rust/direct", "rust/routed", "c/direct", "c/routed"]
    if args.kernel == "choices":
        names = list(CHOICE_NAMES)
    if args.kernel in RECORDS:
        names = ["raspel/optimized", "raspel/plain", "rust/direct", "c/direct"]
        if args.kernel == "redact":
            names.extend(["rust/mask", "c/mask"])
            if args.known_guard:
                names.extend(["raspel/known", "rust/stream", "c/stream", "rust/unrolled", "c/unrolled"])
    if args.tables:
        names.extend(["rust/table-direct", "rust/table-routed", "c/table-direct", "c/table-routed"])
    if args.guarded_routed:
        names.append("raspel/direct")
    elif args.guarded:
        names = [name for name in names if not name.endswith("routed")]
    if args.translated:
        names.extend(["rust/translated", "c/translated", "c/hinted"])
        if args.tables:
            names.extend(["rust/table-blocked", "c/table-blocked", "c/table-hinted"])
    kernels = [args.kernel] if args.kernel else KERNELS
    defaults = {"clearance": 1, "temperature": 2, "bands": 16, "fanout": 128,
                "choices": 64, "redact": 64, "clip": 64}
    sizes = {k: args.slots or defaults[k] for k in kernels}
    if "bands" in sizes:
        n = sizes["bands"]
        if args.stride < 1:
            parser.error("--stride must be positive")
        if not 1 <= args.period <= min(n, args.stride):
            parser.error("--period must be positive and at most both --slots and --stride")
        if n * args.stride + (n - 1) % args.period > 2**63 - 1:
            parser.error("--stride and --period must keep all thresholds in signed 64-bit range")
    data = {k: measure(args, names, k, size) for k, size in sizes.items()}
    if args.json:
        env = {"os": platform.platform(), "rustc": call("rustc", "-Vv"),
               "clang": call("clang", "--version").splitlines()[0],
               "z3": call(os.getenv("RASPEL_Z3", "z3"), "-version"),
               "rows": 8192, "passes": args.passes, "slots": sizes,
               "descending": args.descending, "stride": args.stride, "period": args.period,
               "tables": args.tables, "guarded": args.guarded, "guarded_routed": args.guarded_routed,
               "known_guard": args.known_guard, "guard_percent": args.guard_percent, "translated": args.translated,
               "warmups": 1, "shuffle_seed": 1138}
        args.json.write_text(json.dumps({"environment": env, "results": data}, indent=2) + "\n")


def measure(args, names, kernel, slots):
    guard_percent = getattr(args, "guard_percent", None)
    known_guard = getattr(args, "known_guard", False)
    direction = " descending" if args.descending else ""
    if known_guard:
        direction += " known-guard"
    if args.stride != 1:
        direction += f" stride={args.stride}"
    if args.period != 1:
        direction += f" period={args.period}"
    if args.guarded:
        direction += " guarded-routed" if args.guarded_routed else " guarded"
        if guard_percent is not None:
            direction += f" guard-percent={guard_percent}"
    print(f"{kernel}{direction} (slots={slots}, passes={args.passes})")
    data = {name: {"compile": [], "ns_per_call": []} for name in names}
    rng = Random(1138)
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        bits = prepare(root, kernel, slots, args.descending, args.stride, args.period,
                       args.tables, args.guarded, args.guarded_routed, known_guard)
        driver = root / "driver.o"
        flags = [f"-D{kernel.upper()}", f"-DSLOTS={slots}", f"-DPASSES={args.passes}"]
        if kernel == "bands":
            flags.extend([f"-DSTRIDE={args.stride}LL", f"-DPERIOD={args.period}"])
        if args.guarded:
            flags.extend(["-DGUARDED", "-DREPORT_GUARD"])
            if guard_percent is not None:
                flags.append(f"-DGUARD_PERCENT={guard_percent}")
        if args.descending:
            flags.append("-DDESCENDING")
        call("clang", "-std=c11", "-O3", *flags, "-I", INCLUDES, "-c", SOURCES / "driver.c", "-o", driver)
        bins = {}
        for rep in range(-1, args.builds):
            for name in rng.sample(names, len(names)):
                binary = root / name.replace("/", "-")
                obj = binary.with_suffix(".o")
                obj.unlink(missing_ok=True)
                stats = compile_one(kernel, name, obj, slots, args.descending,
                                    args.stride, args.period, args.guarded, args.guarded_routed)
                if "/table-" in name:
                    stats["table_bits"] = bits
                if rep >= 0:
                    data[name]["compile"].append(stats)
                if rep == args.builds - 1:
                    call("clang", driver, obj, "-o", binary)
                    bins[name] = binary
        present_rows = None
        for rep in range(-1, args.samples):
            for name in rng.sample(names, len(names)):
                result = call(bins[name])
                if args.guarded:
                    count, result = result.split()
                    if present_rows is not None and int(count) != present_rows:
                        raise RuntimeError(f"inconsistent guard counts for {name}")
                    present_rows = int(count)
                    data[name]["present_rows"] = present_rows
                value = float(result)
                if rep >= 0:
                    data[name]["ns_per_call"].append(value)

    if args.guarded:
        print(f"Guard true on {present_rows} of 8192 timed rows per pass")
    print("implementation       median ns/call    p95 ns/call    object build ms")
    for name in names:
        times = sorted(data[name]["ns_per_call"])
        build = median(s["wall_ms"] for s in data[name]["compile"])
        print(f"{name:20} {median(times):14.3f} {times[ceil(.95*len(times))-1]:14.3f} {build:18.2f}")
    return data


if __name__ == "__main__":
    main()
