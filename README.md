# Raspel

**Raspel is a privacy-native programming language for humans and AI agents.**

[raspel.org](https://raspel.org) · [raspel.dev](https://raspel.dev)

[Quickstart](#try-raspel) · [Language guide](docs/checker.md) · [Examples](examples) · [Foundations paper](output/pdf/foundations.pdf) · [Read online](paper/foundations.md)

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

## Try Raspel

The current prototype runs on Python 3.9+ with no third-party dependencies. From the repository root, run these commands in a POSIX shell.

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
| Does repeating a question reveal something new tomorrow? | [Sensor readings](examples/sensor.rsp) |

## What runs today

The reference checker evaluates explicit tables of possible observations. It remembers prior releases in a local database, checks individual and group policies, and explains denials. It simulates releases without sending data. Its guarantees cover the observations and relationships you model.

The next compiler milestone is to infer these observations from ordinary functions and control flow. The [mathematical foundations](paper/foundations.md) specify how to check that inference against the reference implementation.

Run the test suite with `python3 -m unittest discover -s tests -v`.
