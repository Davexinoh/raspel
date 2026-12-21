# What can two apps learn from a wallet?

A wallet could answer “does my spending allocation cover this?” with a Boolean. A second app might ask almost the same question at a slightly higher price. If the apps share their answers they can sometimes infer a narrow range for the private amount.

This local demo models the **application replies** of a wallet using ZEC. [Zcash shielding](https://z.cash/learn/what-is-the-difference-between-shielded-and-transparent-zcash/) concerns information visible from transactions. The questions here happen outside the blockchain. The example needs no node, network connection, viewing key, private key or funds. It uses an invented spending allocation and makes no payment or proof of funds.

## Try it

From the repository root, with Rust and Z3 installed, run the following.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
./examples/zcash/demo.sh
```

The host starts a temporary Rust runtime with one synthetic allocation of 1.1 ZEC. It grants only the named capability for each operation. After each denial the script compares the saved runtime snapshot byte for byte.

| Question | Result | Reason |
| --- | --- | --- |
| Shop asks if 1 ZEC fits | Yes | The smaller possible group still has 100,000,000 values. |
| Booking asks if 1.2 ZEC fits | Blocked | Combined answers would single out a group of 20,000,000 values. |
| Booking asks if 2 ZEC fits | No | The smallest group has 100,000,000 values. A negative answer still counts. |
| Shop asks for the raw amount | Blocked | Revealing the amount exceeds its authority. |

The second request is blocked **even if the allocation is 3.5 ZEC**. Raspel checks every outcome before committing a release. The live runtime never tells the caller which group would have contained the actual allocation on a denial.

## Inspect the policy

The [wallet contract](wallet.rpl) uses the [ZEC base unit](https://github.com/zcash/zcash/blob/master/src/amount.h) of 100,000,000 zatoshis per ZEC. The domain has 500,000,001 possible values from 0 through 5 ZEC inclusive. The prices, domain and floor are illustrative choices.

```raspel
coalition apps shop booking budget 2;
allow apps covers_order;
allow apps covers_upgrade;
allow apps covers_deposit;
retain apps 50000000 values of available;
```

Each observer and capability has an additional individual contract. The shop cannot ask the booking question. The two-bit group budget permits four transcripts. Both pairs of thresholds produce just three. The lower bound on remaining possibilities is what distinguishes them.

| Public cuts in ZEC | Possible group sizes in zatoshis | Minimum |
| --- | --- | ---: |
| 1 | 100,000,000 and 400,000,001 | 100,000,000 |
| 1 and 1.2 | 100,000,000, 20,000,000 and 380,000,001 | 20,000,000 |
| 1 and 2 | 100,000,000, 100,000,000 and 300,000,001 | 100,000,000 |

To verify the sequence without providing any amount, run this from the repository root.

```sh
cd examples/zcash
../../compiler/target/release/raspelc preview wallet.rpl order.ras upgrade.ras deposit.ras
```

Expect two allowed programs and one denial, with exit status 1. The denied program contributes nothing to the next check. The compiler counts intervals bounded by the prices. It does not enumerate half a billion balances.

## What if the allocation changes?

Run `./examples/zcash/temporal.sh` from the repository root after building. This second demo checks the same policy with a [nondecreasing allocation](top-up.rpt). The [bounded checker](../../docs/bounded-memory.md) covers all 500,000,001 values in nine regions without Z3.

The booking question about 1.2 ZEC passes alone. After the shop asks about 1 ZEC, a yes yesterday followed by a no today would put **both** allocations between 100,000,000 and 119,999,999 inclusive. Only 20 million values would remain for each day. The question is blocked. The 2 ZEC alternative leaves at least 100 million possible values for each day. With changes allowed, four answer pairs can occur and fit the two-bit budget. This model excludes withdrawals.

## Read two offline Zcash fixtures

The [Python adapter](shielded.py) takes two invented account snapshots and runs the Rust mailbox with `--bounded`, [the same policy](wallet.rpl) and [the top-up rule](top-up.rpt). It needs Python 3.9+ and the release build above. It uses only the standard library and sets the solver path to a missing file so an accidental Z3 dependency fails the demo.

From the repository root, run

```sh
python3 examples/zcash/shielded.py
python3 -B examples/zcash/test_shielded.py -v
```

The adapter reads [day one](before.json) and [day two](after.json) before starting a single temporary wallet. It passes only the sum of Sapling and Orchard funds to the runtime over standard input. Each question, read and update starts a fresh CLI process.

| Synthetic fixture | Sapling | Orchard | Transparent, excluded | Allocation in zatoshis |
| --- | ---: | ---: | ---: | ---: |
| Day 1 | 60,000,001 | 49,999,999 | 75,000,000 | 110,000,000 |
| Day 2 | 60,000,001 | 90,000,000 | 75,000,000 | 150,000,001 |

```text
Day 1   Shop      1.0 ZEC   true
Day 2   Booking   1.2 ZEC   blocked
Day 2   Booking   2.0 ZEC   false
```

The second allocation actually covers 1.2 ZEC. Answering would violate the policy on other legal histories, so the runtime refuses the question. The adapter verifies that the denial leaves the snapshot byte-for-byte unchanged and reads the day-one answer again after the follow-up. Counting the transparent pool would incorrectly flip the final answer.

### Fixture format and trust

Each fixture follows the **result object** in the [zcashd 6.12.2 `z_getbalanceforaccount` reference](https://zcash.github.io/rpc/z_getbalanceforaccount.html). The reference specifies integer units of zatoshis and omission of empty pools. This example narrows that format to `minimum_confirmations` equal to the integer 1. Each present pool must contain exactly one positive integer `valueZat`. Missing pools contribute zero. The adapter checks the combined total against [zcashd’s amount limit](https://github.com/zcash/zcash/blob/master/src/amount.h) and rejects shielded sums above the policy’s 5 ZEC ceiling. It rejects duplicate fields, unknown pools or fields, fractions, exponent notation, JSON-RPC envelopes and decreases in the shielded sum.

To try another synthetic pair, pass exactly two UTF-8 JSON lines of at most 4,096 bytes each, including the newline. For example, these records model crossing both price thresholds.

```sh
python3 examples/zcash/shielded.py --stdin <<'EOF'
{"minimum_confirmations":1,"pools":{"sapling":{"valueZat":99999999}}}
{"minimum_confirmations":1,"pools":{"orchard":{"valueZat":200000000}}}
EOF
```

Use invented data only. The adapter trusts the input order and assumes both records describe one account. These result objects carry no account identity, height or proof of freshness. The host sees the fixtures and stores the derived allocation and mail in temporary plaintext files. Each invocation starts a new history. There is no RPC connection, account access, fee calculation, signing or payment.

## Boundaries for a real wallet

The [minimum support rule](../../docs/minimum-support.md) counts possible amounts within a declared domain. It cannot hide data already public on a chain, protect against timing and external priors, certify ownership, guarantee equal probabilities or guarantee transaction success. No wallet SDK or chain is connected. The host stores synthetic inputs and mail in plaintext.

A real wallet integration needs a defined amount such as a policy-controlled spending allocation, stable identification of the apps that may combine observations, authenticated delivery, protected persistent storage and a model relating balances over time. Reinitializing on every transfer would forget past disclosures. A wallet can keep key handling and payment authorization separate from this decision interface.
