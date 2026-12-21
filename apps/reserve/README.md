# Reserve

A local shopping demo written with Raspel. Let two shops ask whether their prices fit a buyer's spending limit. Decide how much those shops can learn **together**, even across separate executions.

## Run the app

Use a trusted local machine, synthetic numbers, Rust 1.89+, Z3 and Node.js 22 or newer. From the repository root, run the following commands. The server uses the Node standard library.

```sh
cargo build --locked --release --manifest-path compiler/Cargo.toml
node apps/reserve/server.mjs
```

Open the printed loopback address. Use one tab. Set `RASPELC` to the full path to an alternative compiler or `RASPEL_Z3` to the solver path if necessary. Ctrl+C shuts down the demo and removes its temporary history.

The initial example uses a synthetic $215 spending limit. Click **Store**, **Partner** at $240, then **Match the store**. Open **View code** to inspect the exact sources used by the runtime.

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

## Write the decision once

```raspel
input limit: Int;

fn fits(limit: Int, price: Int) -> Bool {
    price <= limit
}

reveal fits(limit, 180) to store;
```

This is the complete [store program](store.ras). The function computes. The last line names the only observation. The policy gives names to facts with `let`, and grants them independently of the program. A guest cannot change its authority by renaming a variable.

Use the compiler to preview the conversation without starting a server or providing a spending limit.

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

A bit bound limits the number of outcomes. It makes no promise about how many people or possible limits remain in **each** outcome. Try a private limit of $500 and an offer of $500. Yes identifies that exact limit. Real deployment would need a policy on allowed price ranges or a minimum remaining group size, authenticated principals and durable history across negotiations. Program choices and prices are assumed public. Timing and inference from outside information are outside this example.

Run `node --test apps/reserve/server.test.mjs` from the repository root after building the compiler.
