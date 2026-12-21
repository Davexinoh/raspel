# Raspel compiler · Finite core

[Type and effect calculus](../docs/type-effects.md) · [Programs](../examples/programs) · [Reference model](../docs/checker.md)

The first compiler turns a typed `.ras` program and a trusted `.rsp` model into a **native simulator for the declared finite worlds**. It infers output tables from expressions. A programmer no longer has to hand-author a table for every proposed release.

The compiler checks one execution starting from the model's declared baseline. There is no network I/O in the source language. The simulator prints the complete trace, including all recipients, to the developer's terminal. Use synthetic inputs. The executable embeds model data and is unsuitable for distribution to observers.

## First build

Requirements are Python 3.9+, a current stable Rust toolchain with Cargo, and a native linker. No third-party libraries are needed. Run from the repository root on macOS or Linux.

```sh
out=$(mktemp -d)
python3 raspelc.py build examples/programs/dispatch.rsp examples/programs/dispatch.ras --dump-ir -o "$out/dispatch"
"$out/dispatch" 2
```

World 2 is the third column, SW. It prints the following three records, with a tab between the recipient and value.

```text
courier	B
courier	false
courier	ready
```

Use `--all` on the generated executable to simulate all cases in model order. The driver already checks those native traces against its inferred values before installing the file. `build` refuses to overwrite an existing path.

## An actual program

```text
input north: Bool;
input east: Bool;

fn depot(n: Bool) -> Text {
    if n { "A" } else { "B" }
}

let code = depot(north);
reveal code to courier;
reveal north to courier;
reveal if east { "ready" } else { "ready" } to courier;
```

In [the model](../examples/programs/dispatch.rsp), the courier may learn north versus south. The depot label costs one bit. Revealing `north` then costs zero. Both branches of the last expression give the same string, so that release also costs zero. Change the last expression to `if east { "van" } else { "bike" }` and the program fails because NW and NE can now be distinguished.

## Three expected denials

Run separately. Each command exits with status 1.

```sh
python3 raspelc.py check examples/programs/dispatch.rsp examples/programs/implicit.ras
python3 raspelc.py check examples/programs/eligibility.rsp examples/programs/eligibility.ras
python3 raspelc.py check examples/noisy.rsp examples/programs/occupancy.ras
```

| Source | First failing release | Reason |
| --- | --- | --- |
| `implicit.ras` | line 2 | East and west are distinguished without authority. The one-bit cap alone passes. |
| `eligibility.ras` | line 4 | Two linked age tests yield three answer pairs. The public group is limited to two. |
| `occupancy.ras` | line 5 | Both noisy readings preserve the possibility of presence and absence. The peak posterior lift of the group reaches 9/5, over 3/2. |

Status 0 means success, 1 means disclosure denial and 2 means invalid input or a build error. Check the exit status before using an output path. A failed build does not remove a pre-existing executable.

## Grammar

```text
program    ::= declaration+
declaration::= "input" name ":" type ";"
             | "fn" name "(" name ":" type ")" "->" type "{" expr "}"
             | "let" name "=" expr ";"
             | "reveal" expr "to" name ";"
type       ::= "Bool" | "Int" | "Text"
expr       ::= literal | name | name "(" expr ")" | "(" expr ")"
             | "!" expr | expr operator expr
             | "if" expr "{" expr "}" "else" "{" expr "}"
operator   ::= "||" | "&&" | "==" | "!=" | "<" | ">" | "<=" | ">="
```

Operators above are grouped from low to high precedence as disjunction, conjunction, equality, ordering, then unary negation. Binary operators associate left. Source literals are `true`, `false`, nonnegative decimal integers within signed 64-bit range and double-quoted printable ASCII text without escapes. Use `#` for a line comment. Identifiers use ASCII letters, digits and underscores, starting with a letter or underscore.

An input name must match a view in the model. A Bool input uses `true` or `false`. Int accepts signed 64-bit decimal values with an optional leading minus. Text retains each model token verbatim. Functions are pure, single-argument, non-recursive and may call earlier functions. They do not capture top-level values. A program has at least one release. Its order and recipients are fixed. Conditional release, loops, external calls and persistent runtime sessions are outside this fragment.

## Implementation

1. [Rust front end](src/main.rs) lexes, resolves names, checks types and lowers to immutable registers. Function bodies are type-checked even when unused. Calls inline their register graphs using a fresh argument mapping.
2. [Driver](../raspelc.py) evaluates each register over feasible rows and produces one column per release. The raw Cargo executable emits intermediate code only. Use the Python driver for policy checking.
3. [Policy engine](../raspel.py) checks each prefix for individuals and declared groups. [Weighted analysis](../risk.py) uses exact fractions for lift limits.
4. The driver lowers the same registers to Rust expressions and uses `rustc` to produce the host executable. Every finite output is compared before installation. No executable is generated on policy denial.

With n worlds, r inlined registers and e releases, evaluating the pure register graph takes O(nr) scalar operations and memory slots, plus the policy checks for e prefixes. Text length, integer mass arithmetic, code generation and inlining can add substantial costs. A function called many times can expand into a much larger graph.

## Tests

```sh
cargo test --offline --locked --manifest-path compiler/Cargo.toml
python3 -m unittest discover -s tests -v
```

The integration tests require Cargo and rustc. Without them, Python reports the compiler tests as skipped. The suite compiles all 16 Boolean functions on the dispatch model's two inputs and compares each inferred result and verdict with the defining truth table.
