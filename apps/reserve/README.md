# Reserve

A local shopping demo written with Raspel. Let two shops ask whether their prices fit a buyer's spending limit. Decide how much those shops can learn **together**, even across separate executions.

## Run the app

Use a trusted local machine, synthetic numbers, Rust 1.89+, Z3 and Node.js 22 or newer. From the repository root, run the following commands. The server uses the Node standard library.

```sh
cargo build --locked --release --manifest-path compiler/Cargo.toml
node apps/reserve/server.mjs
```

Open the printed loopback address. Use one tab. Set `RASPELC` to the full path to an alternative compiler or `RASPEL_Z3` to the solver path if necessary. Ctrl+C shuts down the demo and removes its temporary history.

The initial example uses a synthetic $215 spending limit. The browser enables [an extra preservation rule](protect.rpl) by default. Click **Store**, **Partner** at $240, then **Match the store**. Open **View code** to inspect the exact sources used by the runtime.

| Action | Recipient receives | What the pair can infer |
| --- | --- | --- |
| Store asks about $180 | Yes | The limit is $180–$500. |
| Partner asks about $240 | No answer | The limit is still $180–$500. |
| Partner matches $180 | Yes | The pair still knows only $180–$500. |
| Partner repeats that match | Yes | Even the individual recipient can derive the answer. Proof reuse applies. |

Change the prices, or start over and try the partner first. A negative answer spends the same budget as a positive one.

## Why the second question is different

On the domain of whole-dollar limits from $0 to $500, each question by itself divides the possibilities into two groups. If the shops could combine both answers, the pair would distinguish three groups.

| Possible limit | Fits $180 | Fits $240 |
| --- | --- | --- |
| $0–$179 | No | No |
| $180–$239 | Yes | No |
| $240–$500 | Yes | Yes |

[The policy](rules.rpl) allows both facts for the pair, but its one-bit lifetime budget permits at most two joint transcripts. The proof ranges over all inputs. The decision to deny the second price is the same even for someone whose first answer was no. The matching price can go through because it creates no new distinction for the pair. A first match can still teach the partner something, so the solver checks that recipient separately.

## Protect the smallest group

A one-bit budget by itself could still reveal an exact spending limit. Imagine that the partner offers $500. The answer yes singles out the one buyer limit of $500. The browser therefore appends this rule by default.

```raspel
let near_edge = limit < 50 || limit > 450;
preserve network near_edge;
```

Both values of `near_edge` must remain possible after every joint answer. For a single threshold $t$ from 1 to 500, the lower group must contain 50 and the upper group must contain 450 to include an interior value. This requires $51 \le t \le 450$. Both groups also include an edge value, either 0 or 500. Their sizes are $t$ and $501-t$, each at least 51. The one-bit budget excludes any later distinct threshold.

This argument depends on a contiguous whole-dollar domain, no prior knowledge and these threshold-only programs. It counts possible values, not people. It is not a general anonymity guarantee. The compiler checks the preservation constraint symbolically. The browser only explains its consequences.

Try a synthetic limit and store price of $500. The protected policy blocks the first question regardless of the actual limit. Start a fresh synthetic demonstration with the checkbox cleared to compare the one-bit policy alone. A yes now identifies the exact limit.

## Write the decision once

```raspel
input limit: Int;

fn fits(limit: Int, price: Int) -> Bool {
    price <= limit
}

reveal fits(limit, 180) to store;
```

This is the complete [store program](store.ras). The function computes. The last line names the only observation. The policy gives names to facts with `let`, and grants them independently of the program. A guest cannot change its authority by renaming a variable.

Use the compiler to preview the base one-bit policy without starting a server or providing a spending limit. The default offers also satisfy the optional preservation rule.

```sh
cd apps/reserve
../../compiler/target/release/raspelc preview rules.rpl store.ras partner.ras match.ras
```

Look for `REFINES network | widths before=2 step=2 proposed=3`, followed by a denial and then `UNCHANGED network` for the match. Exit 1 is intentional. Counterexample values are solver-generated. No messages are sent.

## What runs where

- The browser is the operator's dashboard. It draws the remaining range from actual committed answers. The graph groups adjacent dollar values into display bins. The range and count are exact.
- The local Node host inserts two validated public prices into the source templates, initializes one Rust runtime with the limit on stdin, then invokes a new `raspelc` process for each operation. It accepts only the three bundled actions. The public session response omits the limit field.
- The Rust runtime checks each proposed disclosure against persistent history. The host reads a recipient mailbox only after a successful commit. A denial appears in the operator's log and creates no mailbox entry. [Details of proof reuse](../../docs/persistent-specialization.md).

## Boundaries

This is a single-user local prototype with simulated recipients. No payment, merchant connection, external AI model or remote delivery is involved. The host and buyer's browser are trusted. Local processes can reach the loopback port. The storage is plaintext and a reset starts a new budget. Repeated resets must never be treated as protection for a real buyer.

Real deployment would require authenticated principals, durable history across negotiations and policies reviewed against the actual domain and prior knowledge. Program choices and prices are assumed public. Timing and inference from outside information are outside this example.

Run `node --test apps/reserve/server.test.mjs` from the repository root after building the compiler.
