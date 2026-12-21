# Privacy over changing data

A shop asks whether a wallet covers 2 units. Tomorrow, after a possible top-up, it asks whether the wallet covers 3. Both questions are safe by themselves. Together, a **yes followed by a no** tells the shop that the wallet held exactly 2 units on both days.

The Rust runtime can check that inference before it sends the second answer. It binds each message to the state that produced it. An update changes the inputs while every recipient keeps the same history and budget.

## Try the two-day wallet

Use synthetic inputs on a trusted Unix host with [Rust and Z3](alpha.md). The [policy](../examples/transitions/wallet.rpl) requires at least two possible balances for **each day** after every answer.

```raspel
input balance: Int;
assume balance >= 0 && balance <= 5;

observer shop budget 2;
allow shop balance >= 2;
allow shop balance >= 3;
retain shop 2 values of balance;
```

The host pins a separate [transition file](../examples/transitions/top-up.rpt) when the runtime starts. This model permits the balance to stay the same or increase. The shop knows that rule. It sees neither the amount added nor whether a top-up occurred.

```raspel
assume next_balance >= prev_balance;
```

Run from the repository root. The first state has epoch 0. The argument to `advance` is the epoch the caller expects to replace.

```sh
cargo build --release --locked --manifest-path compiler/Cargo.toml
c=compiler/target/release/raspelc
p=examples/transitions
d="$(mktemp -d)/wallet"
printf '1\n' | "$c" runtime init --transition "$p/top-up.rpt" "$p/wallet.rpl" "$d"
"$c" runtime run "$d" yesterday "$p/at-least-2.ras"
printf '4\n' | "$c" runtime advance "$d" 0
```

Check the new threshold in isolation, then submit it against the saved history.

```sh
"$c" prove "$p/wallet.rpl" "$p/at-least-3.ras"
"$c" runtime run "$d" risky "$p/at-least-3.ras"
```

The proof succeeds in isolation. The runtime denies the request with exit status 1 and creates no message. The actual balances were 1 and 4, far from the revealing pair. A decision based on the actual pair could itself reveal information. Admission checks all 21 legal paths.

Now ask about 2 again using a fresh operation ID.

```sh
"$c" runtime run "$d" today "$p/at-least-2.ras"
"$c" runtime read "$d" yesterday shop
"$c" runtime read "$d" today shop
"$c" runtime status "$d"
```

The two reads print `false` and `true`. Status shows `committed=2` and `epoch=1`. The same source produced two different messages. Here are all possible joint observations for that accepted pair of questions.

| Yesterday, today | Possible yesterday | Possible today |
| --- | --- | --- |
| No, no | 0–1 | 0–1 |
| No, yes | 0–1 | 2–5 |
| Yes, yes | 2–5 | 2–5 |

Two bits permit up to four transcripts. Both proposals fit that budget. Only the second proposal meets the [minimum support](minimum-support.md) rule.

## A world is a path

Let $D$ be the policy domain and $R$ the host's fixed relation between consecutive states. At epoch $t$ the legal worlds are

$$
W_t = \{(x_0,\ldots,x_t) \in D^{t+1} \mid
\forall i < t,\ R(x_i,x_{i+1})\}.
$$

For scope $q$, start with its original knowledge $B_q(x_0)$. Each committed program $p_j$ contributes its observations at its recorded epoch $e_j$. Keep the order of messages, including presence tags and masked payloads.

$$
V_q(w) = \left(B_q(x_0),\, (E_{q,p_j}(x_{e_j}))_j\right).
$$

The programs and update schedule are public and fixed for this analysis. Each individual, coalition and capability sees its own projection. For a reachable view $v$, the possible paths form a cell $C_q(v) = \{w\in W_t\mid V_q(w)=v\}$. A new answer intersects this cell with the paths that would produce that answer.

For a protected expression $f$ and a historical epoch $i$, project the surviving **paths** onto that day's value.

$$
S_{q,f,i}(v)=\{ f(x_i) \mid w\in C_q(v) \}.
$$

The meaning of `retain q k values of f;` is

$$
\forall i\le t,\quad \forall v\in V_q(W_t),\quad
|S_{q,f,i}(v)|\ge k.
$$

Count distinct values at each epoch. A hundred paths with the same old balance still supply just one old balance. Keeping several values for each day also leaves open the possibility that the difference between days is known. This implementation has no direct cross-epoch target syntax.

## Why a silent update needs a check

A silent step extends a cell to all legal continuations

$$
C^+ = \{(w,y) \mid w\in C,\ y\in D,\ R(x_t,y)\}.
$$

Raspel requires **totality**. For every $x\in D$ there must be at least one $y\in D$ with $R(x,y)$. Projecting $C^+$ back onto the old coordinates therefore gives exactly $C$. Every extension has an old prefix in the cell, and every old prefix has an extension. Under the stated schedule assumption, merely advancing preserves all earlier possibilities. A rule requiring a strict increase on a bounded balance fails this test because the maximum has no successor.

The new coordinate has its own obligations. Suppose yesterday's public signal must become today's secret. Every old state has a successor, yet anyone who saw the signal already knows the new secret. A two-value floor on that secret blocks the **advance itself**. Conversely, if today's signal copies yesterday's secret, the advance can pass while a later release of the signal fails. Both directions appear in the [integration tests](../tests/test_transitions.py).

Totality does not guarantee that all future advances will be admitted. The guarantee covers each accepted prefix. A host that needs uninterrupted progress must also establish that its update policy can keep meeting the floor.

## What the Rust runtime enforces

- Write one or more Boolean `assume` clauses in the transition file. Combine them by conjunction. Use `prev_NAME` and `next_NAME` for declared inputs. Unconstrained fields may change freely. Use equality to pin a field. The same policy domain applies at each epoch.
- `knows` applies at epoch zero. Each epoch contributes its own `allow` expressions. `budget` counts lifetime transcripts per initial baseline. `preserve` protects the full baseline support of each epoch's target over legal paths. `retain` enforces an absolute floor even for idle observers.
- Supply a complete tuple on stdin in policy input order. The host validates the actual pair locally. The [path builder](../compiler/src/runtime/transition.rs) creates distinct symbolic registers for each epoch and links each source to its original registers. The [solver](../compiler/src/symbolic.rs) checks those paths without receiving the actual balances.
- Proofs run outside the publication lock. The runtime checks the proof context again before atomically replacing the snapshot. An advance invalidates pending approvals, including when no message was committed. Committed IDs still recover their original results. Revocations persist.
- A policy denial exits 1. Invalid inputs, stale epochs and inconclusive proofs exit 2. These failures leave the snapshot unchanged. After an I/O error inspect status before retrying, as described in [runtime recovery](runtime.md).

## Limits of the prototype

Use the Rust mailbox backend. Wasm, datagrams and `--specialize-known` remain available for fixed inputs. The [synthetic Zcash example](../examples/zcash/README.md) is a separate fixed-allocation demo. Its 50-million-value floor exceeds the general quantified limit of 64 for coupled balances. Larger unsupported proofs and solver timeouts fail closed.

Verification rebuilds the finite path prefix and rechecks every committed source. Cost grows with history. The snapshot contains the current tuple, policy, relation, epochs, operation sources, revocations and mail in plaintext. It keeps no separate log of past input tuples. Old mail can still contain sensitive data. The host must protect the directory against reads, rollback and forks.

Model real relationships and side information carefully. A known deposit amount, a visible failed update, secret-dependent timing or a narrower real update rule can remove paths the proof counted as possible. Keep validation errors private to the trusted host. This model gives no probability bound, secure deletion, recipient authentication or enforcement across independently created histories.

[More use cases](use-cases.md) · [Persistent disclosure](persistent.md) · [Runtime enforcement](runtime.md)
