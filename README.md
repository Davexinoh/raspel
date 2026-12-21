# Raspel

**Raspel is a privacy-native programming language for humans and AI agents.**

[raspel.org](https://raspel.org) · [raspel.dev](https://raspel.dev)

[Compiler](compiler/README.md) · [Type and effect calculus](docs/type-effects.md) · [Quickstart](#try-raspel) · [Language guide](docs/checker.md) · [Examples](examples) · [Foundations paper](output/pdf/foundations.pdf) · [Read online](paper/foundations.md)

A program can reveal a secret without ever sending it. Two ordinary answers can give it away.

Raspel makes disclosure part of the program. You describe who can learn what, which facts must stay private, and how much information can accumulate across calls. The same rules apply to an agent using tools, a wallet interacting with several apps, or a service sharing records with a partner.

## Two answers, one secret

Facilities needs your building. The scheduler needs your shift. Should either be able to work out which team you belong to?

```text
observer facilities budget 1
  allow building
  preserve team

observer scheduler budget 1
  allow shift
  preserve team

coalition shared facilities scheduler budget 2
  allow building shift
  preserve team
```

In the [example schedule](examples/schedule.rsp), every building has both teams. Every shift has both teams. Only one team works the day shift in the north building.

Raspel accepts each answer in isolation. Once facilities knows the building, the next answer would let the two recipients identify the team. Raspel rejects it, even though the pair fits the two-bit budget.

## Compile a program

The [first Raspel compiler](compiler/README.md) accepts typed inputs, pure functions, local bindings, conditionals and ordered releases. It infers each output over a finite set of cases and checks the resulting history for every declared observer and group.

```text
input north: Bool;
fn depot(n: Bool) -> Text { if n { "A" } else { "B" } }
reveal depot(north) to courier;
reveal north to courier;
```

The depot reveals the zone. Sending the same fact as a Boolean costs zero additional bits. To compile the [full example](examples/programs/dispatch.ras), use Python 3.9+, stable Rust and Cargo.

```sh
out=$(mktemp -d)
python3 raspelc.py build examples/programs/dispatch.rsp examples/programs/dispatch.ras -o "$out/dispatch"
"$out/dispatch" 2
```

The output is a local native simulator. It contains the declared input cases and prints all recipient records for debugging. Use synthetic data. The compiler verifies each native trace before installing the executable.

## Try Raspel

The separate session checker runs on Python 3.9+ with no third-party dependencies. From the repository root, run these commands in a POSIX shell.

```sh
session=$(mktemp -d)
python3 raspel.py init examples/schedule.rsp "$session/demo.sqlite"
python3 raspel.py step "$session/demo.sqlite" building facilities
python3 raspel.py step "$session/demo.sqlite" shift scheduler
```

The last command intentionally exits with status 1. The first observation remains recorded.

```text
shared | step 1.000 | total 2.000/2 bits | delta 1.000 | DENY preserve team failed: at a, support is ruled out
REJECTED | state unchanged
```

## Explore the language

| Question | Runnable example |
| --- | --- |
| Can two recipients infer a fact neither knows alone? | [Shared schedules](examples/schedule.rsp) |
| What can a public reader infer from linked wallet activity? | [Wallet disclosures](examples/wallet.rsp) |
| Can two noisy answers make someone too confident? | [Posterior lift](examples/noisy.rsp) |
| Does repeating a question reveal something new tomorrow? | [Sensor readings](examples/sensor.rsp) |

## What runs today

The reference checker evaluates explicit tables of possible observations. It remembers prior releases in a local database, checks individual and group policies, and explains denials. It simulates releases without sending data. Its guarantees cover the observations and relationships you model.

The [type and effect calculus](docs/type-effects.md) explains why a branch can leak a fact even when neither output contains it. The compiler currently checks one program from its declared baseline. Cross-run histories belong to the separate session checker.

Run `cargo test --locked --offline --manifest-path compiler/Cargo.toml` and `python3 -m unittest discover -s tests -v` to exercise both layers.
