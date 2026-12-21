# Raspel use cases

A calendar can answer “Am I free?” without sharing a meeting title. A second shop can learn a spending range by combining its answer with the first shop’s. Start with a single decision, then check what recipients can infer across requests.

Use synthetic data on a trusted macOS or Linux machine. Run the commands from the repository root. The [developer setup](alpha.md) covers Rust 1.89+, Cargo, a system linker and Z3. The browser demo also needs Node.js 22+. The Python examples use Python 3.9+.

## Run three small programs

Each `.rpl` file defines the policy, each `.ras` file proposes an answer, and each `.input` file provides one value per line in **policy declaration order**. The compiler checks all legal inputs using signed 64-bit integers before building an executable. The sample input exercises one case.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
c=compiler/target/release/raspelc
out=$(mktemp -d)
for name in agent sensor wallet; do
  p="examples/use-cases/$name"
  "$c" build "$p.rpl" "$p.ras" -o "$out/$name" && "$out/$name" < "$p.input"
done
```

| Decision | Policy and sample | Expected output |
| --- | --- | --- |
| [Calendar availability](../examples/use-cases/agent.ras) | The [policy](../examples/use-cases/agent.rpl) allows the agent to learn whether the calendar is free. Every possible title must remain possible. The [sample](../examples/use-cases/agent.input) has `busy = false` and title `Planning`. | `agent true` |
| [Sensor alert](../examples/use-cases/sensor.ras) | The [operator policy](../examples/use-cases/sensor.rpl) permits reporting whether the reading reaches 80. The [sample](../examples/use-cases/sensor.input) reads 82. | `operator true` |
| [Wallet coverage](../examples/use-cases/wallet.ras) | The [merchant](../examples/use-cases/wallet.rpl) already knows the price and may learn whether the balance covers it. The [sample](../examples/use-cases/wallet.input) has a balance of 215 and a price of 180. | `merchant true` |

The executable separates the recipient and result with a tab. Try `printf '179\n180\n' | "$out/wallet"` to see `merchant false`. These executables print to one console. They carry no history between runs and connect to no external service.

## Check what two recipients learn together

[App A](../examples/session/adult.ras) asks whether someone is at least 18. [App B](../examples/session/over21.ras) asks whether the same person is at least 21. The [policy](../examples/symbolic/eligibility.rpl) allows each question but limits a reader of both answers to one bit.

```sh
compiler/target/release/raspelc preview examples/symbolic/eligibility.rpl \
  examples/session/adult.ras examples/session/over21.ras examples/session/repeat.ras
```

Expect `2 allowed, 1 blocked, no messages sent` and exit status 1. The first answer distinguishes two groups. The second would distinguish three age ranges. The rejection leaves the first answer in history, so a [different label for the same decision](../examples/session/repeat.ras) still passes. The [linked wallet model](../examples/linked-wallet.flow) shows all three answer pairs explicitly.

Use [preview](../compiler/README.md#preview-a-conversation) or [saved sessions](persistent.md) to check proposed answers. Use the [local runtime](runtime.md) to commit actual answers and read mailboxes. Declare each group that can pool observations. Raspel cannot discover links between accounts for you.

## Follow a changing balance

A shop asks whether a balance covers 2 units. After a top-up, asking about 3 would identify both balances for one possible pair of answers. Asking about 2 again passes and can give a different answer. After the Rust build, run `./examples/transitions/demo.sh`. [Check the compact proof](bounded-memory.md) or [run the two-day wallet step by step](changing-data.md) and inspect the [transition rule](../examples/transitions/top-up.rpt).

## Try a local demo

| Run from the repository root after building | What to observe |
| --- | --- |
| `node apps/reserve/server.mjs` | Open the printed address. In [Reserve](../apps/reserve/README.md), try Store, Partner, then Match the store. The second price is blocked. A matching offer passes. The [extra rule](../apps/reserve/protect.rpl) keeps at least 51 limits possible after every joint answer. Stop with Ctrl+C. |
| `python3 examples/zcash/shielded.py` | Read [synthetic Sapling and Orchard pools](../examples/zcash/README.md) and check a quote after a top-up. |
| `python3 examples/solana/demo.py` | The [Solana adapter](../examples/solana/README.md) reads two offline RPC samples. Watch the Rust mailbox block 1.01 SOL and answer a matching 1 SOL quote. |
| `./examples/zcash/temporal.sh` | Check a [changing allocation](bounded-memory.md) across 500,000,001 possible values, with no solver or network. |
| `./examples/zcash/demo.sh` | The [synthetic Zcash wallet](../examples/zcash/README.md) answers yes at 1 ZEC, blocks 1.2 ZEC, answers no at 2 ZEC and blocks the raw amount. The [policy](../examples/zcash/wallet.rpl) requires 50 million possible amounts. The closer prices would leave only 20 million in one group. No keys, chain connection or payments are involved. |
| `python3 examples/effects/demo.py --backend wasm` | The [alarm](../examples/effects/alarm.ras) sends two real local Unix datagrams. A third attempt is denied. The [effects guide](effects.md) explains the separate limits on knowledge and send attempts. The trusted host owns the socket. |

For a public price check, [compile the same source to Solana sBPF and EVM bytecode](chain-targets.md). Keep wallet balances on the host. The [Gloam example](../examples/gloam/README.md) checks a quote-derived trade minimum locally. A separate [public contract](../examples/gloam/quota.ras) rejects duplicate relay requests on both targets.

## More examples by question

For a single policy and program, use `compiler/target/release/raspelc prove examples/symbolic/dispatch.rpl examples/programs/dispatch.ras`. Replace the program with `examples/programs/implicit.ras` to see an authority denial. The [Python checker](checker.md) simulates finite models in `.rsp` files and one-shot proposals in `.flow` files.

| Question | Example and result |
| --- | --- |
| Can a checkout program reveal loyalty status? | [Coverage](../examples/capabilities/coverage.ras) and [loyalty](../examples/capabilities/loyalty.ras) need different [host grants](capabilities.md). Their [parent grant](../examples/capabilities/checkout.rpl) allows one bit total, so loyalty fails after coverage. [Run with grants](../compiler/README.md#capability-enforcement). |
| Can a courier learn the delivery side? | [Depot and zone](../examples/programs/dispatch.ras) express the same permitted fact. Choosing [van or bike](../examples/programs/implicit.ras) reveals east versus west and violates the [dispatch policy](../examples/symbolic/dispatch.rpl). The [finite checker](checker.md#original-one-shot-checker) also suggests a repair for [gate codes](../examples/repair.flow). |
| Can facilities and scheduling identify a team? | [Building and shift](../examples/symbolic/team.ras) pass separately. Together they determine the [protected team](../examples/symbolic/team.rpl), even within two bits. [Run the four-case model](checker.md#run-two-processes-against-one-history). |
| Can a coach choose a follow-up? | The [score program](../examples/adaptive/score.ras) asks one of two follow-ups after a midpoint test. Four histories fit two bits. [Stopping early](../examples/adaptive/silence.ras) exposes a forbidden distinction through silence. [Adaptive questions](adaptive.md). |
| Can an app reuse a previous proof? | After [age eligibility](../examples/persistent/adult.ras), the [derived label](../examples/persistent/label.ras) adds no distinction. A [different threshold](../examples/persistent/forbidden.ras) still fails. [Persistent specialization](persistent-specialization.md). |
| Does a new reading count as a repeat? | [Yesterday and today](../examples/sensor.rsp) distinguish four possible activity histories. Replaying yesterday adds nothing. Releasing today exceeds one bit. [Model changing data](changing-data.md). |
| Can uncertainty remain while confidence rises? | In the [weighted occupancy model](../examples/noisy.rsp), two [positive readings](../examples/programs/occupancy.ras) raise occupancy probability from 50% to 90%. The shared lift of 9/5 exceeds 3/2. A [rare badge](../examples/rare.rsp) identifies membership outright. [Run weighted checks](checker.md#weighted-observations). |
| Can native code omit a private input? | The [auction](../examples/native/clearance.ras) can decide whether a bid clears the reserve without loading the routing threshold. [Sensor bands](../examples/native/bands.ras) and [conditional temperature checks](../examples/native/temperature.ras) exercise related optimizations. [Native backend](native.md). |

## Variations to try

- **Change the output format.** The [text version](../examples/symbolic/limit.ras) of wallet coverage returns `"covered"` or `"short"` under a [one-bit policy](../examples/symbolic/limit.rpl). At checkout even the presence of a [constant message](../examples/capabilities/silence.ras) can reveal membership.
- **Compare two ways of asking.** The [single age program](../examples/programs/eligibility.ras) proposes two releases together. Compare its [three-world model](../examples/programs/eligibility.rsp) with the [saved wallet session](../examples/wallet.rsp). For scores, try a [first question](../examples/adaptive/first.ras) followed by a [conditional request](../examples/adaptive/followup.ras) or inspect the [five-score model](../examples/adaptive/score.rsp).
- **Check an inference by hand.** In the [delivery grid](../examples/programs/dispatch.rsp), compare [permitted routing](../examples/dispatch.flow) with [forbidden side information](../examples/deny.flow). The [planner](../examples/uneven.flow) distinguishes three groups of different sizes. The [shift model](../examples/schedule.rsp) shows how recipients can combine two observations.
- **Inspect presence and absence.** Compare [gated membership](../examples/persistent/gated.ras) with [unconditional membership](../examples/persistent/unmasked.ras) under the [eligibility policy](../examples/persistent/eligibility.rpl). For an external effect, an [alarm conditional on occupancy](../examples/effects/leak.ras) would disclose information reserved for a separate [attendance grant](../examples/effects/attendance.ras) under the [sensor policy](../examples/effects/temperature.rpl).

## Choose the right guarantee

A bit budget caps the number of possible answer histories for each starting state of knowledge. [Minimum support](minimum-support.md) sets a floor on how many distinct values survive every answer. Neither rule makes those values equally likely. A weighted check depends on the probabilities in its model.

The local runtime stores plaintext under a trusted operator. A fresh directory starts a fresh history. The examples assume the declared inputs, observers and channels capture what recipients can see. They provide no recipient authentication, rollback protection or timing guarantee.
