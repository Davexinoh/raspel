# Offline sBPF execution benchmark

Compile eight public predicates twice, load each ELF into a fresh LiteSVM instance, and simulate an identical set of signed, single-instruction transactions with both builds. The default compiler is compared with `--no-rewrite`. Each payer is generated and funded inside the local VM. This benchmark uses no wallet, RPC endpoint or deployment.

## Run

From the repository root, use a Rust toolchain, Z3 on your PATH, and a Python interpreter with a compatible solders wheel. The harness was tested with Python 3.14.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
python3.14 -m venv tmp/sbpf-svm
tmp/sbpf-svm/bin/python -m pip install --only-binary=:all: -r benchmarks/sbpf/requirements.txt
tmp/sbpf-svm/bin/python benchmarks/sbpf/run.py
```

Dependency installation may require a network connection. The benchmark runs offline. Use `--compiler PATH` for a different raspelc binary or `--json` for counts, totals and per-case distributions.

## What the harness checks

All inputs are public to the chain. Instruction data consists of eight-byte little-endian words in policy declaration order. Integers are signed. Booleans must be 0 or 1. Guest declarations appear in reverse order to test that the ABI follows the policy.

For each compiler mode the harness verifies 90 accepting calls, 178 predicate or assumption failures, and 55 malformed calls. A rejection must be instruction zero returning exactly `Custom(1)`. Loader failures, account errors, VM traps, zero compute consumption and inner invocations fail the benchmark.

Cases cover signed comparisons, 64-bit constants, Boolean logic, conditional selection, policy assumptions, ten simultaneously live inputs, and a Boolean removed from the predicate. Malformed calls start from an accepting input, then change the instruction length, pass an extra account or use a noncanonical Boolean word.

The table reports ELF bytes and LiteSVM compute units per simulated transaction, grouped by outcome. Compare the same predicate and outcome across builds. These measurements exclude host compilation time and do not predict network latency or transaction fees.

## Paired Rootbit comparison

How much does a **standalone account-free guard** cost? Run this separate experiment with the same environment as above and a clean trusted checkout of [Rootbit 3.5.0](https://github.com/SrMessiSOL/rootbit/tree/ec5fd4d5fce63b28d5b73841d6b2885266edd277). The runner invokes that checkout's Python compiler. It neither installs Rootbit nor sends transactions to a network.

```sh
git clone https://github.com/SrMessiSOL/rootbit.git tmp/rootbit-comparison
git -C tmp/rootbit-comparison checkout --detach ec5fd4d5fce63b28d5b73841d6b2885266edd277
tmp/sbpf-svm/bin/python -B benchmarks/sbpf/paired.py tmp/rootbit-comparison > tmp/paired.json
diff -u benchmarks/sbpf/paired.json tmp/paired.json
```

[Source and vectors](paired.py) · [Results and ELF hashes](paired.json)

| Standalone check | Raspel CU | Rootbit CU | Raspel ELF bytes | Rootbit ELF bytes |
| --- | ---: | ---: | ---: | ---: |
| Tag equals 7 | 8 | 14 | 200 | 248 |
| Two words match | 9 | 15 | 208 | 256 |
| Two words differ | 9 | 15 | 208 | 256 |
| Amount within an inclusive band | 9 | 15 | 208 | 256 |
| Five matching pairs | 21 | 27 | 304 | 352 |

For each predicate, all successful transactions had the same CU, so the mean, median, P95 and maximum agree. Giving each row equal weight yields 11.2 versus 17.2 CU, a 34.9% reduction. These five checks are small and closely related. The six-CU difference is consistent with a fixed difference in input handling. Each Raspel ELF addresses fields directly from the original loader pointer. The ten-input case originally used 31 CU before single-use integer loads were moved to the point of consumption. We tuned on these workloads.

- The runner generates both sources from the same conditions. Each ELF checks zero accounts and the exact instruction length. Each failure must return the same custom error. The paired cases use equality, inequality and a positive closed interval where signed and unsigned interpretations agree on all bit patterns. This equivalence would fail for a general unsigned threshold.
- Each case has 1,024 well-formed calls and five malformed calls per build. The seed is 1701. Cases include high-bit values. Solana instruction bytes and account lists match across builds. Each local VM has its own ephemeral program address and payer. The result file separates successes, predicate failures and malformed requests. No failed check contributes to the success average.
- We tested Rootbit with `--compact-errors` to unify error codes and again with `--compact-errors --fast-returns --fused`. The two builds produced identical ELFs per case. There were 5,145 vectors across three builds, or 15,435 simulations. The harness uses solders 0.29.0.
- This experiment does **not** enter [Rootbit's financial challenge](https://github.com/SrMessiSOL/rootbit/blob/ec5fd4d5fce63b28d5b73841d6b2885266edd277/CHALLENGE.md). There is no shared dispatcher, state mutation, checked financial arithmetic, PDA validation or CPI. A comparison of those programs needs those operations and all their failure paths in both implementations.
