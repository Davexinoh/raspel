# Raspel · Adaptive disclosure

**Design note 04** · [Run the examples](../compiler/README.md#adaptive-questions) · [Persistent disclosure](persistent.md) · [Example sources](../examples/adaptive)

A coach may learn which quarter of a score range contains a student's result. The coach first learns whether the score is at least 50. That answer determines which question is useful next.

```text
input score: Int;
let high = score >= 50;
reveal high to coach;
request score >= 75 by coach when high;
request score >= 25 by coach when !high;
```

The [policy](../examples/adaptive/score.rpl) permits the three threshold predicates and sets a two-bit cap. There are three potential answer slots, two delivered answers per input and exactly four feasible histories.

| Score | Initial answer | At least 75? | At least 25? |
| --- | --- | --- | --- |
| 0–24 | false | absent | false |
| 25–49 | false | absent | true |
| 50–74 | true | false | absent |
| 75–100 | true | true | absent |

Counting the histories gives $\log_2 4 = 2$ bits. The source describes a finite decision tree without enumerating inputs. The same proof works if the policy removes the upper bound on scores.

## 1. What does a recipient observe?

Fix a public schedule of potential messages, or **slots**. A slot has a known position, question and recipient. Each recipient observes its own slots. A coalition pools its members' observations in schedule order. Even silence is observable when the recipient knows that a reply could have arrived.

Let $D$ be the feasible worlds, $V_i(x)$ the value of a proposed answer and $G_i(x)$ the Boolean condition for delivering it. The observation has type $1 + \tau$ for payload type $\tau$.

$$
O_i(x) =
\begin{cases}
\operatorname{some}(V_i(x)) & G_i(x) \\
\operatorname{none} & \neg G_i(x).
\end{cases}
$$

Two worlds give the same observation precisely when the guards agree and, if both are true, the answers agree. The Rust front end encodes this with two registers,

$$
(G_i,\ \operatorname{ite}(G_i,V_i,d_\tau)).
$$

The padding value $d_\tau$ is false, zero or empty text. The first register distinguishes an absent answer from a delivered padding value. The second hides variation in an undelivered payload. This encoding preserves and reflects observation equality. It can therefore feed the existing [symbolic authority, width and preservation checks](symbolic.md).

For example, `reveal false to coach when score >= 10;` has only one possible transmitted value. Its presence still distinguishes scores 0 and 10, which belong to the same permitted band. The checker rejects the release.

## 2. Who chooses a question?

A `reveal V to q when G;` describes a sender's decision. The sender can inspect private inputs to choose delivery. The observer's policy applies to the whole optional answer.

A `request V by q when G;` describes the recipient's choice to ask a fixed question. The decision must be possible *before* the answer arrives. Let $B_q$ be the recipient's prior knowledge and $H_{q,<i}$ the trace available immediately before slot $i$, including previously committed programs. Define $K_{q,i}=(B_q,H_{q,<i})$. The strategy obligation is

$$
\forall x,y\in D.\quad K_{q,i}(x)=K_{q,i}(y)
\Rightarrow G_i(x)=G_i(y).
$$

This condition is necessary and sufficient for the existence of a deterministic choice function $f_i$ on the reachable observations such that $G_i=f_i\circ K_{q,i}$. Necessity follows by applying the same function to equal arguments. For sufficiency, choose one representative of each reachable knowledge class and use its guard value. The implication makes that choice independent of the representative. This is an existence result. The compiler does not synthesize an efficient client implementation of $f_i$.

The solver searches for two worlds with the same prefix and different decisions. It cannot use permissions as prior knowledge. It cannot use a future answer or another coalition member's private observations either. A permitted question may therefore fail in isolation and succeed after the right earlier answer, even when the two programs are submitted by separate processes.

The guard is a specification over inputs. It may be written differently from any observed expression. For example, an observer who has seen `!(score < 50)` can decide `score >= 50`.

## 3. What does stopping reveal?

`stop when P;` disables every later slot of the current program on paths satisfying $P$. Start with $L_0=\text{true}$, update $L \leftarrow L\land\neg P$ on each stop, and use the effective guard $G_i=L\land g_i$ for a later slot with local guard $g_i$. An unconditional release has $g_i=\text{true}$. Multiple stops compose by conjunction.

A stop has no separate public signal in this model. It can disclose a fact through missing later messages. If a stop disables a request, the requester must be able to determine the effective request decision. A fresh program starts with all slots enabled and inherits its session's knowledge.

The language is pure and total. The generated simulator can evaluate expressions on disabled paths and suppress their delivery. These semantics would require rethinking for effects, exceptions, partial operations or observable evaluation time.

## 4. A validated choice costs zero conditional bits

An admissible request guard is constant within every current knowledge class. Consequently $W(G_i \mid K_{q,i})=1$, where $W$ is [conditional width](persistent.md#2-measure-the-new-split-and-the-lifetime-cost). The answer can still refine a class. A sender-controlled guard can also refine a class on its own.

**Static bound.** Remove validated request tags from the trace used for the product-of-cardinalities bound and retain their masked answers. For a fixed baseline, the remaining columns determine the complete trace.

**Proof.** Scan the trace in order. The retained columns supply all ordinary releases, sender-controlled tags and masked answers. At a missing request tag, all prior observations have already been reconstructed, so the strategy obligation determines the tag. For a coalition, its baseline and earlier slots determine the corresponding member's baseline and prefix. The checker verifies each member's own strategy before using this argument for the group. Induction reconstructs every missing tag. Thus the projected and full traces have equal width inside each baseline cell. ∎

This matters for larger interactions. With one initial Boolean and five validated follow-up Boolean slots the bound is six bits. An exact search for a violation of a six-bit budget would require 65 symbolic executions under the current reduction. The static proof avoids that search. All tags remain in exact solver queries.

## 5. Composition across sessions

At a program boundary the [session checker](../compiler/src/session.rs) composes the proposed slot observations with the retained history. As in the deterministic core, it may discard a whole program only if it adds no distinctions for any scope. This also preserves future strategy checks because those checks depend on equality of prior observations. In a redundant proposal every request tag is already determined by the incoming history, so it also satisfies the prefix obligation. Within a retained program, strategy checks use each slot's own prefix.

A lifetime budget still uses the original baseline. Proving that a question can be chosen does not authorize its answer, waive a preservation rule, or reset any prior disclosure.

## 6. Boundary of the result

The checker models bounded, deterministic interactions with public slot identities. It can describe a choice between recipients using separate guarded slots. An outside network observer, arbitrary external program selection, unrestricted loops, random strategies, real timing and a separate visible termination event are outside this model. An absence and a refusal with a transmitted reason are different events. Model the reason as an explicit answer if it is visible.

Both native simulators print only delivered messages to a shared developer console. A plain list of printed lines can hide which slot was skipped. The proof conservatively assumes recipients know their own slot positions. The simulator neither isolates recipients nor implements a live question service. Session checking is separate from delivery.

Executable checks cover the four-band example, a forbidden silence channel, strategy order, shared histories, coalition preservation, typed padding and all sixteen Boolean delivery guards on two inputs. See [Rust and symbolic tests](../tests/test_symbolic.py) and [finite compiler tests](../tests/test_compiler.py).
