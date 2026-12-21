# A wallet check and a public relay quota

A wallet holds an output quote. It wants to submit a sealed swap. Even when the amount stays inside the proof, a public minimum output can reveal its approximate size. With a fixed 5% tolerance, quotes of 100 and 200 units give minima of 95 and 190. Anyone reading those minima can tell the trades apart.

## Before signing

The [policy](size.rpl) permits zero additional bits about a positive, private quote-derived minimum. The [floor program](floor.ras) always emits one. The [tight program](tight.ras) emits the private minimum. Running the checker gives a proof for the first and a counterexample for the second.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
c=compiler/target/release/raspelc
"$c" prove examples/gloam/size.rpl examples/gloam/floor.ras
"$c" prove examples/gloam/size.rpl examples/gloam/tight.ras  # expected exit 1
node examples/gloam/demo.mjs
```

Use Node 24 and Z3. The [offline demo](demo.mjs) also checks the proposed public value and mode. To exercise an existing trusted checkout of the SDK, pass its local `packages/sdk/src/privacy.ts` file as the last argument. This loads that module locally and calls `publicAmountOutMin` with synthetic quotes only.

The model holds rates, pair, sender and timing fixed. The proof covers a single output field in Raspel's signed 64-bit model. It cannot establish privacy for the entire calldata, wallet, JavaScript code, execution trace or proof system. The example contains no real wallet path. A live integration would have to inspect the final encoded transaction and bind approval to precisely those bytes before signing. It must also check execution quality separately. **A constant one-unit minimum can sacrifice price protection.** If the user's price limit and disclosure policy conflict, stop the request. Never silently weaken either one.

## A contract written in Raspel

[Relay quota](quota.ras) keeps two public counters. A controller can charge 1–10 credits per request and up to 1,000 over the lifetime of a state instance. An expected sequence number prevents applying the same request twice to that instance. Credits here measure a public service allowance. Never derive them from the size of a private transfer.

```sh
p=examples/gloam/quota.ras
dir=$(mktemp -d)
printf '0 4 0 0\n' | "$c" state eval "$p"   # 1 4
printf '0 4 1 4\n' | "$c" state eval "$p"   # stale, expected exit 1
"$c" state build "$p" -o "$dir/quota.so"
"$c" state evm "$p" -o "$dir/quota.bin"
```

The [Solana test](../../benchmarks/finance/transitions.py) requires the program-owned account to sign. The [EVM test](../../benchmarks/evm/state.mjs) checks the creating address. A production relay would need to select its canonical instance and authenticate requests. Creating a second instance starts a separate counter. The example has no custody, proof verification, token calls or connection to deployed Gloam contracts.
