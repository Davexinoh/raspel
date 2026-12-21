# Raspel · Capability-mediated external effects

**Design note 09** · [Example](../examples/effects) · [Rust adapter](../compiler/src/runtime/effects.rs) · [Integration tests](../tests/test_runtime.py) · [Benchmark](../benchmarks/effects.py)

A temperature sensor reports that the room is hot. Reporting the same fact twice can add zero information. Ringing an alarm twice still performs two actions.

Raspel accounts for these resources separately. The **disclosure history** bounds what observers can distinguish. An **attempt counter** limits how often one grant can cause a physical interaction. Both must authorize the operation before the host contacts the receiver.

## 1. Run a real effect

From the repository root on Unix with Rust 1.89+, Python 3.9+ and Z3 on `PATH` or in `RASPEL_Z3`, run the following commands. The example creates a private temporary directory and an actual local Unix datagram listener. It uses synthetic inputs.

```sh
cargo fetch --locked --manifest-path compiler/Cargo.toml
cargo build --release --locked --offline --manifest-path compiler/Cargo.toml
python3 examples/effects/demo.py --backend wasm
```

Use `rust` for the reference evaluator or `wasm-process` on a [supported macOS host](process-isolation.md). The same trusted Rust parent handles delivery for all three backends.

The [program](../examples/effects/alarm.ras) can request a Boolean alarm.

```text
input temperature: Int;
emit temperature >= 40 to operator via alarm;
```

The [policy](../examples/effects/temperature.rpl) defines an operator who can learn two facts. One family of sensor programs may reveal at most one bit in total. The alarm grant allows only the temperature predicate and at most two attempts over the lifetime of this runtime.

```text
capability alarm from sensor budget 1 datagram 2;
allow alarm temperature >= 40;
```

The host binds `--socket alarm /absolute/private/path.sock` at initialization and supplies `--grant alarm` when authorizing the operation. These decisions must come from the trusted host. A source program cannot choose a path, open a socket or issue a system call.

| Request | Result for the sample input | New attempts | Total possible alarm histories |
| --- | --- | ---: | ---: |
| Constant alarm guarded by occupancy | Denied by policy | 0 | 1 |
| Prepare a high-temperature alarm | No contact | 0 | 1 |
| Commit the prepared ID | Byte `02` | 1 | 2 |
| Repeat the same ID | Existing receipt | 0 | 2 |
| Request occupancy through a sibling | Denied by the shared one-bit cap | 0 | 2 |
| Same alarm under a fresh ID | Byte `02` | 1 | 2 |
| Third distinct attempt | Denied by quota | 0 | 2 |

## 2. Define exactly what becomes observable

Let $D$ be the legal worlds, $q$ an observer, $B_q$ its baseline and $H_q$ its charged history. A proposed effect specifies a static operation kind, grant, destination, encoding and slot. Its guard $g$ and value $v$ can depend on the input world $x$. The recipient's logical event is

$$
O(x) =
\begin{cases}
\bot & \neg g(x),\\
v(x) & g(x).
\end{cases}
$$

A guarded `emit` **always attempts a single one-byte datagram**, even when the guard is false or a previous `stop` has disabled the slot. Absence is a value in this protocol. The listener must interpret it as no action.

| Logical observation | Symbolic pair | Wire byte |
| --- | --- | --- |
| absent | (false, false) | `00` |
| false | (true, false) | `01` |
| true | (true, true) | `02` |

The host serializes only the verified reference record for the declared recipient. No operation ID, grant name, source text, additional input or timestamp is included. The receiver can also observe that an attempt arrived and when. The guarantee below conditions on a fixed public schedule and transport behavior independent of secrets, or determined by observations already accounted for. It does not cover arbitrary timing or failure channels.

### A test every new adapter must pass

For a fixed public protocol context $c$, let $W_{q,c}(x)$ denote everything the adapter exposes to $q$ in the modeled channel. Require

$$
(B_q,H_q,O)(x)=(B_q,H_q,O)(y)
\ \Longrightarrow\
W_{q,c}(x)=W_{q,c}(y).
$$

Equivalently, some deterministic function maps the accounted view and public context to the wire observation. For this adapter the function is the table above. It is injective as well, so the byte induces exactly the same partition as the optional Boolean. Reading the same answer from the runtime mailbox adds no distinction. Combining individually determined encodings gives the corresponding result for a declared coalition.

For a different protocol, the wire view might include the endpoint, method, headers, encoded length, request count, error classification and retry behavior. A URL selected from a secret can violate the implication even when the body is constant. Every visible distinction needs a proof of dependence on the charged view, an explicit observation in the model, or an independent public origin.

## 3. Compose information and action counts

For each scope $q$ the symbolic checker verifies authority, preservation and the lifetime width bound

$$
\max_b\left|\{(H_q(x),O_q(x)):x\in D,\ B_q(x)=b\}\right|
\le 2^{k_q}.
$$

An observer's history grows by ordered concatenation. Named grants and their ancestors receive their relevant projections. [Coalitions](capabilities.md) pool their members' observations. A guard that reveals occupancy through an otherwise constant alarm fails just as a direct occupancy disclosure would.

For a datagram grant $a$ with a positive limit $L_a$, let $N_a$ count committed reservations, including failed and uncertain attempts. A fresh reservation also requires $N_a+1 \le L_a$. The update under the runtime lock is

$$
(H,N,M,J) \longmapsto
(H \mathbin{\|} O,\ N+e_a,\ M[id \mapsto O(x)],\
J[id \mapsto (a,\mathrm{reserved})]).
$$

Here $e_a$ increments just that grant's counter, $M$ holds the mailbox records and $J$ is the receipt ledger. The implementation stores equivalent compact history when possible. The counter always uses actual receipts, including those for programs removed from the symbolic history. Datagrams are restricted to leaf capabilities. The attempt limit applies to that named leaf. Ancestors share disclosure budgets.

**Reuse lemma.** With fixed policy, inputs and semantics, a previously charged identical deterministic `emit` is already a function of each affected scope's history. It was either retained or proved redundant when admitted. Extending history preserves that dependence. Appending it again does not split any history class, so width, authority and preservation remain satisfied. For a fresh `run` of the exact same source the host can skip Z3. It still checks current grants, revocation, quota and backend execution, and records a new attempt. An altered source takes the regular proof path. This argument does not apply to fresh randomness, mutable inputs or a value returned by an external service.

## 4. Persist the charge before the first send

1. Under the runtime lock, bind the source to the exact grants and check the attempt limit. For new code, preflight and prove outside the lock. Recheck the proof context and authority on return.
2. Evaluate the approved source. In either Wasm mode, require exact equality with Rust. Encode the logical observation.
3. Save history, mail, receipt and quota together through the [runtime snapshot protocol](runtime.md). Only a successful save creates the in-memory Rust `Permit`. It has no clone or deserialization operation.
4. Consume the permit to attempt one nonblocking send under the same lock. Save the result. Reopening the snapshot recovers the receipt and never recreates the permit.

| `runtime receipt DIR ID` | Meaning | Can the same ID send again? |
| --- | --- | --- |
| No receipt | No reservation recorded | Only with successful admission |
| `reserved` | Outcome unknown, including crash before or after send | No |
| `submitted` | Local send succeeded | No |
| `failed` | Route check or send failed | No |

A successful [datagram send](https://www.man7.org/linux/man-pages/man2/send.2.html) cannot certify receiver processing. A crash between the send and final receipt can leave identical durable state whether the recipient received a byte or nothing. Automatic retries in that state could duplicate a physical action. Raspel chooses **at most one attempt per ID** with possible loss. Retrying an existing ID reports its prior result. A new ID is a new action. A failed or uncertain dispatch exits with code 2 and keeps its charge and the local mailbox. Check the receipt after a storage error. A denial exits with code 1 and makes no new reservation.

The ledger is local, plaintext and operator-controlled. A rollback or a second runtime directory can reset counters. There is no global exactly-once guarantee, remote acknowledgment or tamper-proof audit log.

## 5. Where the boundary ends

The host requires a distinct absolute socket path per datagram grant, an owner-controlled private parent directory and a socket owned by the effective user. It records device and inode at initialization, checks both before and after connecting, and sends over the connected [Unix datagram socket](https://doc.rust-lang.org/std/os/unix/net/struct.UnixDatagram.html). These checks catch common mistakes and replacements. They do not authenticate a process or protect against a hostile same-user process, inode reuse or namespace races. The host must control the path and map the actual receiver to the modeled observer. If one party controls several receivers, include that coalition in the policy.

The first grammar admits one Boolean `emit` as the only release in a program. `reveal` and `request` cannot use a datagram grant. Analysis commands can verify the information policy without contact. Only the runtime enforces persistent attempt counts. The isolated worker cannot call this adapter.

A future request/response adapter would require two transitions. Charge the outbound request before contact. Then bind the response to a new input with provenance, including observable response status, before checking any further release. HTTP, wallet transactions, sensors, arbitrary file writes and model calls are outside this implementation.

## 6. Reproduce the benchmark

```sh
python3 benchmarks/effects.py --samples 20 --json /tmp/raspel-effects.json
```

The driver rotates backend order, discards one warm-up per backend, alternates high and low temperatures, checks received bytes and denials, and reports median and nearest-rank p95. Each timed subprocess includes startup, locking, proof when needed and any durable writes. Listener checks and initialization are outside those timers. A failed check aborts the run. The JSON contains raw samples and environment metadata. Use `--cli PATH` for a different build implementing the same interface.

A fair language comparison must implement the same proof obligations, durable failure semantics, one-byte protocol and replay protection. A language that sends an unchecked byte is measuring a different operation. This workload measures end-to-end behavior of Raspel backends on the same machine.
