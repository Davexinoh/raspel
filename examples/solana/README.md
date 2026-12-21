# Solana wallet replies across a top-up

A shop asks whether a wallet can cover 1 SOL. After a top-up, a partner asks about 1.01 SOL. Raspel blocks the higher quote because the apps could combine their answers to narrow down both balances. The partner can still ask about the original price.

The [offline adapter](demo.py) reads two synthetic [Solana getBalance responses](https://solana.com/developers/docs/rpc/http/getbalance). It starts a real Rust mailbox runtime and advances the same history between samples. No network, address, keys, wallet SDK or funds are needed.

For direct public programs, see [compiling to sBPF and the EVM](../../docs/chain-targets.md). The wallet below keeps its policy and private input on the host.

## Run it

From the repository root on macOS or Linux, use Rust 1.89+ and Python 3.9+. The bounded checker runs without Z3.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
python3 examples/solana/demo.py
```

```text
Shop     1.00 SOL   false
Partner  1.01 SOL   blocked
Partner  1.00 SOL   true
```

The host reads each answer from the recipient’s committed mailbox. It checks that the blocked operation leaves the snapshot byte-for-byte unchanged. Use `RASPELC=compiler/target/debug/raspelc` to select a debug build.

## From RPC response to policy input

One SOL equals 1,000,000,000 [lamports](https://solana.com/developers/docs/core/accounts/account-structure). The adapter works entirely in integers. It subtracts a local reserve of 10,000,000 lamports before passing `available` to Raspel. A separate private Boolean `hold` raises each price threshold by 50,000,000 lamports. Both reserves are example choices.

| Input | RPC balance | After base reserve | Required for 1 SOL with hold |
| --- | ---: | ---: | ---: |
| [Before](before.json) | 1,030,000,000 | 1,020,000,000 | 1,050,000,000 |
| [After](after.json) | 1,080,000,000 | 1,070,000,000 | 1,050,000,000 |

Try the same inputs with the extra hold disabled. The first answer changes to `true`. The higher quote stays blocked.

```sh
cat examples/solana/before.json examples/solana/after.json | python3 examples/solana/demo.py --stdin --no-hold
```

The stdin mode expects exactly two UTF-8 JSON lines, each at most 16 KiB. This client accepts JSON-RPC 2.0 success envelopes with numeric IDs 1 then 2, unsigned 64-bit `result.value` and `result.context.slot`, and an optional string `context.apiVersion`. It rejects duplicates, unknown fields, floating-point numbers and RPC errors. Slots must increase, balances must stay level or rise, and the amount after subtraction must fit in 0 through 2⁶³ − 1. The adapter never rounds or clamps a balance.

## Why the extra 0.01 SOL matters

The [policy](wallet.rpl) gives each app a one-bit grant and the pair a two-bit budget. It also requires that both hold settings and at least 50,000,000 distinct amounts remain possible at each observation. The [transition](top-up.rpt) permits any nondecreasing amount and keeps the hold fixed.

Consider a possible yes to the [original order](order.ras) followed by a no to the [upgrade](upgrade.ras). Because the amount cannot decrease, **both** amounts must fall in one of two ranges.

| Private hold | Possible amount after the base reserve, in lamports |
| --- | --- |
| Off | 1,000,000,000 through 1,009,999,999 |
| On | 1,050,000,000 through 1,059,999,999 |

Together these ranges contain only 20,000,000 distinct amounts. One unsafe answer pair is enough to block the request for everyone, even though the sample’s first answer was no. [Matching the original price](match.ras) rules out that yes-then-no sequence. The remaining answer pairs all satisfy the [minimum support rule](../../docs/minimum-support.md).

## Can one lamport change the decision?

Keep the shop price at 1 SOL. Try four **separate policies**, each authorizing a different partner price. The [boundary test](../../benchmarks/solana.py) changes the partner price in both the policy and the proposed program before starting each synthetic session. Each trial keeps its entire history through the top-up.

```sh
python3 benchmarks/solana.py
```

| Partner price | Possible amounts on each day given yes then no | Decision |
| --- | ---: | --- |
| 1.010000000 SOL | 20,000,000 | Block |
| 1.024999999 SOL | 49,999,998 | Block |
| 1.025000000 SOL | 50,000,000 | Allow |
| 1.025000001 SOL | 50,000,002 | Allow |

Why does one lamport add two possibilities? For these prices the two hold settings give disjoint ranges. In each range, the number of possible amounts equals the price difference in lamports. Increasing the quote by one lamport extends each range by one. At 1.025 SOL their union reaches the floor exactly. The other answer pairs already satisfy it.

The script computes the table's counts from this formula and checks the actual Rust decisions against them. These results apply to this specific model. A live app cannot switch its trusted policy between quotes.

## Limits

Use synthetic replies on a trusted host. Slot order alone cannot establish authenticity, finality or that the samples refer to the same account. The policy assumes the apps cannot independently read the balance. It cannot hide public chain data or certify ownership, fees, rent, spendability or payment success.

The host stores plaintext in a temporary directory. Each run starts a new history. A deployment would need authenticated inputs and recipients, protected persistent state and a transition model covering withdrawals and other changes. See [changing data](../../docs/changing-data.md), [bounded checking](../../docs/bounded-memory.md) and the [adapter tests](../../tests/test_solana.py).
