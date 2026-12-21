# Raspel · Capability-based execution

**Design note 06** · [Run the example](../compiler/README.md#capability-enforcement) · [Rust bindings](../compiler/src/capability.rs) · [Runtime](runtime.md)

A merchant can be authorized to learn both payment coverage and loyalty status. A payment program should have a much narrower job. Even if the merchant can learn loyalty status through another program, this particular invocation should have no way to send it.

Raspel checks three questions independently.

1. **Possession.** Did the trusted host give this invocation the exact grants its source requires?
2. **Destination.** Does each proposed message go to the individual named by its grant?
3. **Information.** For every possible input, are the distinctions introduced by this message permitted by the grant, its ancestors, the individual and every applicable coalition?

This follows the general capability principle of giving programs explicit access to resources. See [Capsicum](https://www.cl.cam.ac.uk/research/security/capsicum/papers/2010usenix-security-capsicum-website.pdf) on restricting ambient authority and [Wasmtime](https://docs.wasmtime.dev/security.html) on granting filesystem access. Here the resource is a constrained observation channel. A program can send only distinctions that pass a relational check.

The [external effects extension](effects.md) gives a leaf grant an optional datagram attempt limit. Each `emit` is charged to the same recipient, coalition and capability histories described below.

## 1. Three separate authorities

The trusted policy author defines a forest of capabilities. Each root targets exactly one individual. A child references an earlier parent and inherits its destination. The trusted host selects a set of grants for an operation. The untrusted program can name the authority it needs.

```text
observer merchant budget 2;
allow merchant balance >= price;
allow merchant member;

capability checkout to merchant budget 1;
allow checkout balance >= price;
allow checkout member;

capability coverage from checkout budget 1;
allow coverage balance >= price;

capability loyalty from checkout budget 1;
allow loyalty member;
```

The [complete policy](../examples/capabilities/checkout.rpl) declares the inputs. A program can then write

```text
input balance: Int;
input price: Int;
let covered = !(balance < price);
reveal if covered { "covered" } else { "short" } to merchant via coverage;
```

`coverage` in the source is a static name. The trusted host must separately provide `--grant coverage`. A string, local variable or function with the same name supplies no authority. No language construct can alter the host arguments, grant set, policy, or destination table.

A host must choose grants from its own authorization decision. Automatically granting every name found in untrusted code would defeat this boundary. The CLI is an operator interface. Anyone who controls the CLI can issue grants and read the private runtime files.

## 2. Structural confinement

Let $C$ be the policy's capability names, $G$ the names supplied by the host, $R$ the permanently revoked names in this runtime, and $U(p)$ the set of capabilities syntactically used by the proposed program. Write $L(c)$ for the chain from $c$ to its root, including both endpoints.

For a policy with capabilities, every `reveal` and `request` must name one. Binding requires

$$
U(p)=G\subseteq C,\qquad
\forall c\in U(p).\ L(c)\cap R=\varnothing.
$$

For every release $e$ through $c$, the compiler additionally checks $\operatorname{recipient}(e)=\operatorname{target}(c)$. A false guard, an unreachable answer after `stop`, or a constant payload does not waive binding. Repeated slots may use one grant. Extra grants are rejected so the host can detect over-provisioning.

The host grants the exact named child. Granting a child never grants direct use of its parent or siblings. Granting the parent alone also does not match source that explicitly requests a child. The policy author controls derivation. Programs cannot create or transfer capabilities dynamically.

## 3. Authority as an equivalence relation

Take the feasible domain $D$ from the trusted policy. A capability $c$ declares a tuple $A_c$ of `allow` expressions. Its cumulative trace $T_c$ includes every potential output using $c$ or a descendant. Each [guarded observation](adaptive.md) includes presence and the masked answer.

For any $x,y\in D$, the capability must satisfy

$$
A_c(x)=A_c(y) \Longrightarrow T_c(x)=T_c(y).
$$

Equivalently, $T_c$ factors through $A_c$ on the reachable domain. For each allowed value, choose any input producing that value. The implication ensures all representatives give the same trace, defining a function $f_c$ with $T_c=f_c\circ A_c$. Conversely, any such factorization makes the implication hold. The checker searches for a violating pair of inputs.

Capability baselines are empty. A merchant's `knows` facts do not silently enter a payment grant. Without an `allow` clause, the capability may transmit only a constant trace. For the merchant itself the existing authority rule still uses its baseline and permitted views.

Consider `reveal "ready" to merchant via coverage when member;`. Fix the balance and price, then flip membership. The allowed coverage decision stays fixed, yet the presence of the message changes. The checker rejects it even if the merchant and the parent both permit membership.

### Why narrowing works

A child trace is a projection of its parent's ordered trace. Every release through the child is checked against every ancestor. An overly broad `allow` on a child cannot enlarge the parent's effective authority. A child can add restrictions. This is **attenuation by conjunction**, checked on actual program behavior. The parser does not require syntactic containment of permission expressions.

When a program holds two capabilities, its first output cannot borrow the second's permission. Each projected trace must pass its own check. The observer and coalition checks still cover the combined outputs.

## 4. Budgets, preservation and interaction

For a capability with integer budget $k_c$ the checker requires

$$
|\{T_c(x):x\in D\}|\le 2^{k_c}.
$$

In the example, the first coverage answer creates two possibilities. The loyalty answer would create four joint histories because membership varies independently of coverage. Both children pass individually, and the merchant allows two bits. The shared one-bit `checkout` contract rejects the pair. Separate invocations cannot reset the parent.

For every `preserve` expression $S$, each feasible capability trace must leave all initially feasible values of $S$ possible. This is stronger than hiding a raw field. At a fixed price of 20, the answer `balance >= 20` rules out every balance below 20 when true. Combining that release with `preserve coverage balance;` would make this example fail. The executable policy authorizes the threshold decision explicitly.

A `request` must be decidable from the requesting individual's actual prefix. A capability may see only part of that prefix. Even a valid request can leak information about a different channel through its presence. The static budget optimization therefore retains request tags for capabilities. The [history compression test](persistent.md#3-the-test-for-safely-forgetting-a-step) also checks every capability. A step can be redundant to the observer and still change a capability's budget.

## 5. Publication and revocation

The [runtime monitor](../compiler/src/runtime.rs) links the source against a fixed policy, checks the host grants, and creates an internal Rust binding with private fields. The evaluator consumes that binding. The monitor separately requires a successful symbolic check for the committed history or a still-current approval for the same source.

| Transition | Rule |
| --- | --- |
| `prepare` | Bind grants and prove the candidate. Store exact source and history generation. No message is published. |
| `commit` | Check the generation and require fresh matching host grants. Recheck revocation under the publication lock. |
| `run` | Bind before proving and bind again under the lock after the solver returns. |
| `revoke` | Permanently record the name in this runtime. The name and its descendants can no longer publish. |
| `read` | A trusted operator can still recover a committed record. Revocation never refunds prior disclosure. |

Revocation and publication share the same exclusive lock. If revocation wins, the next binding fails, even for a prepared operation or a proof that was already running. If publication wins, the disclosure was already charged. An unrelated grant can remain usable. A retry of an already committed ID returns its previous status without publishing again.

**Confinement argument.** Assume correct translation and solver answers, an immutable trusted policy and inputs, a cooperating trusted host and storage, and the modeled deterministic output channels. At initialization there are no messages. A publication requires a complete binding for every slot and a valid proof over the preceding history. The evaluator produces only the bound slots, and the monitor commits records and history together. Every non-publication transition preserves prior messages without adding observations. Induction gives structural confinement and the relational guarantees above for every committed prefix. This is a design argument, not a machine-checked proof of the compiler.

## 6. Boundary of the guarantee

The guarantee covers direct Raspel programs submitted to this runtime. `prove` and `session` analyze hypothetical authority without issuing grants. The native simulator and finite IR export reject capability releases. Use `runtime init --require-capabilities` to prevent accidental initialization with a legacy policy. A policy with no capability declarations retains the original observer-only semantics when initialized without that flag.

The current model covers message content, modeled omissions and declared coalitions. It excludes timing, resource exhaustion, external program selection, raw filesystem access, hostile hosts and storage rollback. The host must keep the CLI, diagnostics and plaintext runtime directory private. These grants are local and scoped to an invocation. They are not remote credentials. No claim of network isolation or recipient authentication follows from a `--grant` flag.
