# Compiling to Solana and the EVM

A wallet can privately answer “can I afford this?” Sending the balance to a public program to compute that answer would already give away the balance. Raspel separates **private decisions on a trusted host** from **checks over public transaction fields**.

Raspel emits [Solana sBPF v3](https://solana.com/docs/core/programs/program-execution) ELF and [EVM](https://ethereum.org/en/developers/docs/evm/opcodes/) runtime bytecode directly from the typed program in Rust. Both targets currently implement one stateless Boolean check. They require no on-chain Raspel runtime. Building the compiler requires Rust and Cargo. Generating these two artifacts then uses the compiler and Z3 without invoking Clang, LLVM, rustc, Solana platform tools or solc.

## Build a public price check

A market publishes an offer and two price thresholds. The premium threshold must be at least the ordinary floor. All three values are public.

```raspel
input offer: Int;
input floor: Int;
input premium: Int;
assume floor >= 0 && floor <= premium;
observer chain budget 0;
knows chain offer;
knows chain floor;
knows chain premium;
```

The [program](../examples/chain/quote.ras) asks whether the offer clears both thresholds.

```raspel
input offer: Int;
input floor: Int;
input premium: Int;
reveal offer >= floor && offer >= premium to chain;
```

From the repository root, install [Rust and Z3](alpha.md), then run the following commands.

```sh
cargo build --locked --release --manifest-path compiler/Cargo.toml
c=compiler/target/release/raspelc
p=examples/chain
out=$(mktemp -d)
"$c" sbpf "$p/quote.rpl" "$p/quote.ras" -o "$out/quote.so"
"$c" evm "$p/quote.rpl" "$p/quote.ras" -o "$out/quote.bin"
wc -c "$out/quote.so" "$out/quote.bin"
```

The [planner](../compiler/src/native/plan.rs) asks whether the declared assumptions imply that testing only the premium price gives the same result. Here they do. Both backends keep the assumption checks in the emitted code. With public inputs `(12, 7, 10)` the predicate succeeds. With `(12, 15, 10)` it fails even though the offer exceeds the premium threshold. Use `--no-rewrite` after the target name to compile the baseline.

## What the chain learns

Let $K(x)$ be the chain's declared initial knowledge and $D(x)$ the transaction payload. To add zero information, the payload itself must obey

$$
K(x)=K(y) \implies D(x)=D(y).
$$

Encoding the full input tuple is injective. If two private balances have the same authorized answer but different encodings, a one-bit answer policy cannot authorize the transaction. Even a failed call exposes its input. The [compiler](../compiler/src/native.rs) therefore requires a direct `knows chain` declaration for **every** input, including unused fields. A threshold on an amount is insufficient. The zero-bit budget refers to additional information under this baseline. It does not make transaction data confidential.

Try the [private policy](../examples/chain/private.rpl) with the same compiler. The first command verifies that the Boolean answer is authorized. The second exits 2 before creating an ELF. The EVM target rejects it too.

```sh
"$c" prove "$p/private.rpl" "$p/private.ras"
"$c" sbpf "$p/private.rpl" "$p/private.ras" -o "$out/private.so"
```

The trust assumption is important. A policy author could falsely declare a balance public. The compiler cannot discover what the world actually knows. Treat program constants and code as public too. The check does not cover who sends a transaction, when it is sent, transaction absence, fees, log correlation or independent side information. A local decision that triggers a transaction can itself disclose information. Neither backend currently mediates publication.

## Execution contracts

Both targets require one observer named `chain` and one unconditional Boolean release. Inputs are in policy declaration order. The supported scalar operations include signed comparisons, Boolean logic and conditional selection. Neither target accepts capabilities, multiple recipients, conditional delivery or text inputs.

| Property | Solana | EVM |
| --- | --- | --- |
| Artifact | [sBPF v3 ELF](../compiler/src/native/sbpf.rs) | [Raw runtime bytecode](../compiler/src/native/evm.rs) |
| Payload | Zero accounts, up to 128 little-endian 8-byte words | No function selector, one big-endian 32-byte word per field |
| Integers | Signed 64-bit | Signed 64-bit with canonical sign extension |
| Boolean | 0 or 1 | 0 or 1 |
| True | Program success, status 0 | Return the word 1 |
| False or violated assumption | Custom error 1 | Return the word 0 |
| Malformed input | Custom error 1 | Revert with empty data, including nonzero call value |

The Solana generator checks the loader's account count and payload size before reading fields. It emits direct comparisons, forward branches, register reuse and frame spills. It makes no syscalls. Transaction envelope size and runtime version can impose further limits. The EVM generator checks calldata and uses temporary memory. The artifact is runtime code only. It contains no deployment constructor, storage writes or external calls. A caller must check the returned Boolean. Successful EVM execution alone does not mean approval.

## Measurements and next steps

We ran [five matched public predicates](../benchmarks/sbpf/README.md) in LiteSVM against a pinned Rootbit 3.5.0 checkout. The successful-call means, weighted equally across predicates, were **11.2 CU for Raspel and 17.2 CU for Rootbit**. This measures five account-free checks selected and tuned here. Rootbit's financial suite includes much more work. A credible comparison on that suite requires the same arithmetic, checked accounts, dispatcher, state changes and rejection behavior. The [results](../benchmarks/sbpf/paired.json) include ELF hashes and separate failure measurements.

Run the [LiteSVM harness](../benchmarks/sbpf/README.md) and [EthereumJS test](../benchmarks/evm/README.md) to execute the artifacts locally. The [admission tests](../tests/test_chain.py) check rejection before code generation. The proof covers the typed model and substitutions. The emitters have execution tests and no end-to-end machine-code proof.

For private amounts, use the [Solana wallet adapter](../examples/solana/README.md) or the [Zcash shielded pool adapter](../examples/zcash/README.md) with synthetic fixtures. Both pass amounts to the local Rust mailbox. Neither deploys code, signs a payment or submits a transaction. Zcash integration here reads shielded pool results and has no Zcash bytecode target.
