# Disclosure as a computational resource

What can someone tell apart after your program runs?

This is an early language design experiment. The [six-page paper](output/pdf/foundations.pdf) and [editable draft](paper/foundations.md) define a model of what a recipient can learn. The [reference checker](check.py) evaluates explicit tables of possible observations. The long-term goal is to infer and compose those observations across functions in a general-purpose language.

## Try the checker

Use Python 3.9 or newer. The checker and tests need only the standard library.

```sh
python3 check.py examples/dispatch.flow examples/uneven.flow
python3 check.py examples/deny.flow examples/repair.flow
python3 -m unittest discover -s tests -v
```

The first command passes. The second intentionally exits with status 1. Invalid input or an unreadable file gives status 2.

```text
worlds        NW NE SW SE
view zone     N  N  S  S
view gate     A  B  C  C

observer courier budget 1
  allow zone
  reveal gate
```

A northern courier can distinguish NW from NE by the gate code. The checker rejects the release and suggests classes `0 0 1 1`. Map A and B to one label and C to another before sending anything. In this example that preserves the authorized zone and satisfies the one-bit limit.

## What a public wallet reveals

Run `python3 check.py examples/linked-wallet.flow`. The final check intentionally fails. Two applications publish yes/no answers for the same person at the same reference date. A public reader can link both answers to one wallet in this model.

| Possible age | At least 18 | At least 21 |
| --- | --- | --- |
| Under 18 | No | No |
| 18 through 20 | Yes | No |
| 21 or older | Yes | Yes |

Each answer alone has two possibilities. Repeating the first answer still gives only two distinct transcripts. Publishing both answers creates three, so the joint cost is log2(3), about 1.585 bits. Both questions are authorized. Their combination exceeds the one-bit budget.

**Keep the original baseline.** Moving the first answer into `knows` and granting a new one-bit budget measures only what the second answer adds. That check passes. To enforce a cumulative limit across transactions, carry both the initial view and the releases forward. An observer's current knowledge alone cannot tell us how much of the original budget was spent.

This example assumes explicit results and a known link. It holds other observations constant. A protocol that publishes successful proofs only needs a separate model for absent transactions and what an observer can infer from them. The checker does not inspect a chain or infer wallet links.

## Reading a program

- `worlds` lists distinct possible inputs. Each `view` supplies one label per world in that order. Identical labels inside a view mean indistinguishable observations.
- `observer NAME budget B` starts an independent check with a nonnegative integer limit in bits.
- `knows` declares the initial view. `allow` declares the additional distinctions permitted. Both default to no distinctions. Place them before the first release.
- `reveal` lists proposed observations in order. The checker tests each prefix and stops at the first denial for that observer. Combine recipients explicitly to test pooling. Comments begin with `#`.

The step cost measures the largest number of new branches in any current cell, in log base two. The joint cost measures the whole transcript relative to the initial view. Decisions use integer counts. If two worlds agree on everything known and allowed, a release must also keep them together, even when the budget has room.

## Research boundaries

The checker assumes complete deterministic observations over a finite set. It cannot discover missing worlds, omitted side channels, or undeclared previous releases. It does not send data or enforce a running application. The suggested classes are local to one observer and may discard information the application needs. Treat the output as a development diagnostic with potentially sensitive world labels.

The core draws on [quantitative information flow](https://www.cambridge.org/core/journals/mathematical-structures-in-computer-science/article/abs/algebraic-foundations-for-quantitative-information-flow/B5AA66320F6695C262BE5F064A8D7F5D), [knowledge-based policies](https://www.cs.umd.edu/~mwh/papers/mardziel11beliefTR.html) and [Anosy](https://arxiv.org/abs/2203.12069). The first compiler milestone is to infer views for conditionals and function calls, then compare the inferred summaries against this exact checker.

To regenerate the paper with ReportLab 4.4.10 installed, run `python3 paper/render.py`.
