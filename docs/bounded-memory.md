# Bounded-memory temporal disclosure

Yesterday a shop asked whether a wallet covered 2 units. Today it wants to ask about 3. If the balance can only stay the same or rise, a yes followed by a no would reveal that **both balances were exactly 2**. Remembering only today's possible balances can lose that inference.

Raspel can check this example using a finite summary of earlier disclosures. The summary needs to answer one question exactly. **Could any future observation make an old guarantee fail?**

## Try it locally

From the repository root on macOS or Linux, use Rust 1.89 or newer and Cargo. The first build may download dependencies. The bounded checker needs no external solver.

```sh
cargo build --locked --release --manifest-path compiler/Cargo.toml
./examples/transitions/demo.sh
```

The [demo](../examples/transitions/demo.sh) runs a local Rust mailbox with synthetic balances. The shop gets a no yesterday, the question about 3 is blocked for everyone, then a fresh question about 2 gets a yes. The [policy](../examples/transitions/wallet.rpl) requires at least two possible values for **each** day's balance after every attainable answer.

To analyze the same sequence without supplying a balance or creating mail, start a bounded session.

```sh
c=compiler/target/release/raspelc
p=examples/transitions
d="$(mktemp -d)/history"
"$c" session init --bounded --transition "$p/top-up.rpt" "$p/wallet.rpl" "$d"
"$c" session step "$d" "$p/at-least-2.ras"
"$c" session advance "$d"
```

The next operation intentionally exits 1 and leaves the snapshot unchanged.

```sh
"$c" session step "$d" "$p/at-least-3.ras"
```

Try the safe alternative and inspect the saved proof.

```sh
"$c" session step "$d" "$p/at-least-2.ras"
"$c" session status "$d"
```

The checker sees six legal states and three possible transcripts. It stores the pinned policy, transition and summary in `history.rsession`. It stores no proposed program sources, input history, recipient messages or epoch log. A session advance considers every possible legal successor.

## What must a summary preserve?

Fix a finite domain $D$ of $n$ states, a total relation $R$ between consecutive states, and a public schedule. Programs read the current state. Future transitions depend only on the current state. If older information affects the future, include it explicitly in the state.

Call two histories equivalent when **every common future sequence** of programs and updates produces the same policy decisions. A sufficient summary may distinguish more histories than necessary. It must never identify histories whose future decisions differ.

The checker works separately for each individual, declared coalition and capability. Within a scope, it separates paths by initial knowledge. The following construction describes one such baseline group.

### 1. Keep the possible endpoints of each transcript

A transcript cell $C$ consists of legal paths producing the same observations. Store its current endpoints

$$
S(C)=\{x_t \mid (x_0,\ldots,x_t) \in C\}.
$$

A silent update maps any endpoint set $S$ to $R[S]$, the union of its successors. A new observation $E$ with answer $a$ creates a child with endpoints $S \cap E^{-1}(a)$. Empty children are impossible. The checker performs the operation for **every** answer, including presence and absence.

### 2. Keep the connection to each old target

Suppose a rule protects $f(x_i)$ for some $i\le t$. For each distinct old value $v$ in the cell, store the set

$$
M_v(C)=\{x_t \mid (x_0,\ldots,x_t)\in C,\ f(x_i)=v\}.
$$

Apply the same successor or intersection operation to every $M_v$. An empty set removes one possible old value. The number of surviving sets is the exact remaining support. With `retain` it must meet the stated floor. With `preserve` it must equal the original baseline support at that epoch. Totality ensures a silent update cannot eliminate an old possibility.

Label names can be omitted because these rules count distinct values. Keep the **multiplicity** when different labels have identical endpoint sets. If two labels both have image $\{s\}$, observing $s$ leaves both possible.

For one historical obligation, the stored representation is its required count and sorted multiset of nonempty masks. Equal obligations can share one copy because every future operation transforms them identically. If enough labels each span the entire cell, the obligation is permanently satisfied. Every continuation from any endpoint has a witness for each of those labels.

### 3. Count transcripts even when cells merge

Two different transcripts can have the same endpoints and identical outstanding obligations. The checker stores one representative and a count. On a release, every child inherits that count. Equal children merge by addition. For a budget of $b$ bits, the sum of counts in each baseline group must stay at most $2^b$.

A fresh independent bit illustrates why. After one release there are two transcripts. A silent refresh gives each the same possible endpoints. The checker can now keep one representative of multiplicity two. A second independent bit creates four transcripts. The earlier bit remains charged even after its value has disappeared from the current state.

### 4. Track authority separately

Two paths that agree on the baseline and every permitted fact so far must agree on all observed outputs. Store a Boolean relation $A$ between endpoints. A pair belongs to $A$ when **some** such pair of paths ends there. Initialize it by equality of permitted facts within the baseline. With $P$ denoting the tuple of permitted expressions on the new state, the update is

$$
A' = (R^{\mathsf T} A R) \cap \ker P.
$$

Matrix multiplication uses logical AND and OR. Equivalently, take all pairs of successors and retain those with equal new permissions. This uses at most $n^2$ logical bits per group. The relation need not be transitive. The proposed observation must be equal on every pair in $A$.

A requester also needs a valid strategy. Within each prior cell, its new request tag must be determined by the strict prefix of its own observations in this program. The test includes neither the tag itself nor subsequent answers.

## Why future decisions agree

Initially the groups partition the complete legal domain by baseline. Their endpoints, permissions and target masks follow directly from the policy. Assume the stored sets have the stated path meanings before an operation.

- On an advance, every path ending at $s$ can take exactly the successors of $s$. Applying the successor map therefore preserves the meaning of every endpoint set and target mask. The paired update preserves the authority invariant. Add the new epoch's obligations and check them even for idle scopes.
- On a release, paths ending at the same state produce the same observation. Intersecting with its answer classes gives exactly the updated endpoint sets and target masks. A different prior transcript remains different after appending the same answer. This proves the count rule.
- Identical representatives transform identically under either operation. The compression rules preserve all comparisons above. A rejected operation leaves the previous summary in place.

By induction, policy decisions agree with exhaustive path enumeration for this model whenever the implementation completes the check. This is a sufficiency argument. It establishes neither minimality of the representation nor equivalence to a probabilistic guarantee.

## The memory bound and its limits

Each mask uses $n$ bits. Each obligation contains at most $n$ masks, since the target is a function on $D$. There are only finitely many such multisets and floors, and the checker stores no duplicate obligations per representative. Each baseline has at most $2^b$ transcripts. These bounds depend on the policy and domain, independently of elapsed epochs. The worst case can still be enormous.

The [Rust implementation](../compiler/src/runtime/bounded.rs) uses one 64-bit word per mask. The first version accepts Boolean inputs and signed integers with direct literal bounds in mandatory assumptions. The Cartesian product before additional filtering must fit in 64 tuples. The checker validates every tuple and every legal transition. Unbounded inputs, Text inputs and relations with dead ends are rejected. Programs may still produce text labels.

The serialized proof limit is 1 MiB, excluding the fixed policy, relation and framing. Counts use checked unsigned 128-bit arithmetic. Exceeding a representation limit stops admission with an error. No history is evicted. Total process memory can be larger. Temporary evaluation and output work also depend on the proposed program.

For real mailbox execution, use `runtime init --bounded --transition EDGE POLICY DIR` with the initial tuple on stdin. The runtime checks each actual transition and keeps the summary in the same atomic snapshot as the current state and mail. **The mailbox still grows** because old operation IDs, sources and messages remain available. The standalone session is the bounded storage option. Both modes require trusted local storage and protection against resets, rollback and forks. They provide no timing or external side-information guarantee. Keep the [symbolic runtime](changing-data.md) for larger domains.

## Reproduce the history test

```sh
python3 benchmarks/bounded.py
```

The [test driver](../benchmarks/bounded.py) starts a fresh process for every operation. In a four-state sensor model it releases 100 independent signal bits and refreshes the state after each answer. A separate occupancy bit must retain both values. The result is one representative carrying a count of $2^{100}$. The proof payload is 60 bytes and the complete session snapshot is 218 bytes for this fixture. The 101st bit is rejected and the snapshot remains byte-identical. This stores what is required to check future disclosures. It cannot reconstruct a particular sequence of past answers.

[Integration tests](../tests/test_bounded.py) · [Domain enumeration](../compiler/src/runtime/bounded/domain.rs) · [Snapshot encoding](../compiler/src/runtime/bounded/snapshot.rs) · [Use cases](use-cases.md)
