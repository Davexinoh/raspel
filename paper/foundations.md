# Disclosure as a computational resource

A program answers a question. What can its recipient now tell apart? Raspel, a proposed general-purpose language, starts with this question at every observable effect. The compiler should remember what each recipient has seen, check which distinctions the program may reveal, and bound how many new distinctions it makes.

## The one-bit mistake

A courier needs a delivery zone. There are four possible locations. The courier may learn north versus south. A developer accidentally returns the side of town instead. Every result fits in one bit. A type that records only the number of bits accepts the mistake.

    location         NW       NE       SW       SE
    zone              N        N        S        S
    depot             A        A        B        B
    side              W        E        W        E

The evidence fits on one line. NW and NE have the same authorized zone. The side output distinguishes them. Conversely, returning a depot code after the zone changes nothing because the code follows from the zone. Joining zone with side identifies the exact location.

## What the compiler should retain

For each observer, keep a partition of possible inputs. Worlds in the same cell still look identical to that observer. An output may split a cell. Returning a longer string can be free, while a single boolean can violate policy. A partition records which cases have separated. A number summarizes one consequence of that change.

## Scope of this draft

We give exact rules for finite, total, deterministic programs with declared observations. The accompanying checker executes these rules on explicit tables. The eventual language would derive the tables or sound summaries from ordinary programs. That compiler remains a research goal.

# What counts as knowledge?

Fix a nonempty finite set W of feasible worlds for a public context. A world describes everything that may vary across executions, including correlated inputs. For one recipient, a view V assigns an observable value to each world. A transcript is the ordered list of all values the recipient can see.

    w ~V u       iff   V(w) = V(u)
    P <= Q       iff   Q(w) = Q(u) implies P(w) = P(u)
    (P join Q)(w) =   (P(w), Q(w))

We identify views that induce the same partition. P <= Q means that P carries at most the distinctions of Q. Equivalently, P is a deterministic function of Q on its image. To construct that function, pick any world with the requested Q value and return its P value. The implication ensures that every choice agrees.

## Composition by observation

Let H0 be the starting view, including relevant background knowledge. Let Ei map each world to the next observable event. Each event updates the observer's history.

    Hi = H(i-1) join Ei
    Hn = H0 join E1 join ... join En

Two worlds stay together precisely if every observed coordinate agrees. Intersection of equivalence relations gives this join. It is associative, commutative and idempotent on partitions. These laws describe the information in fixed observations. Reordering instructions can change the observations themselves.

## Authority is a ceiling

If the owner permits view A, require Hn <= H0 join A. The initial knowledge is an assumption. The permission is an upper bound on new distinctions. With no permission, every release must already follow from H0. Because histories only refine, a failing prefix cannot be repaired by a later release. Deleting a local variable cannot make a recipient forget.

# Counting possible answers

Within each initial cell, count the distinct answers to a release E. Take the largest such count. Its base-two logarithm is our chosen cost in bits. It measures the branching of a deterministic observation in the most finely split cell. No probability distribution is required.

    m(E | H) = max over cells C of H of |{E(w) : w in C}|
    b(E | H) = log2 m(E | H)

Cost is zero exactly when every old cell has a single answer, equivalently E <= H. A fixed encoding or a deterministic transformation of the same output cannot increase its cost. Any such transformation can only merge answers.

## Sequential bound

    m(E join F | H) <= m(E | H) * m(F | H join E)
    b(Hn | H0)      <= sum over i of b(Ei | H(i-1))

Proof. Pick any H cell. E divides it into at most the first factor's number of children. Inside each child, F creates at most the second factor's number of grandchildren. Count all grandchildren, maximize over the initial cell, then take logarithms and apply induction.

## Why keep the transcript?

Suppose the first answer is zone. A second answer names one of two gates in the north and a single shared gate in the south. Both steps have a worst-case cost of one bit. Together they produce only three transcripts. The exact cost is log2(3), about 1.585 bits. Summing the two upper bounds gives 2 bits.

The checker compares the joint branch count against 2 raised to the integer budget B at every prefix. It uses exact integer arithmetic. The step costs explain local changes. Their sum is a conservative bound when only local summaries are available.

# What one bit can hide

Suppose sixteen equally likely locations are possible. A sensor answers whether the device is at one particular location. Two answers are possible, so our branch cost is one bit. A yes answer nevertheless identifies the location completely.

## Three questions, three quantities

    How many answers can occur?           log2(2)  = 1 bit
    How surprising is a yes?             log2(16) = 4 bits
    What is learned on average?          about 0.337 bits

For a prior with positive mass on every world, let p(C) denote the probability of a cell. For an actual world w, the release moves the observer from its old cell C to a nested cell D. The information gained on this path is log2(p(C)/p(D)). The expectation over worlds is the conditional Shannon entropy of the deterministic release given the old view.

    sum over steps of log2(p(C_old)/p(C_new))
       = log2(p(C_initial)/p(C_final))

The ratios telescope on each path. Taking expectations yields the average chain rule. In the sensor case this gives (1/16) log2(16) + (15/16) log2(16/15). The small average can coexist with an identifying outcome.

## Choosing the guarantee

A branch budget limits the number of possible answers. A minimum cell size would directly address singleton outcomes under a specified world model. A probability bound needs a defensible prior. Differential privacy asks a different question about outcome distributions on neighboring inputs [5]. No conversion from this budget to a differential privacy parameter is claimed.

The prototype checks authority and joint branch count. It does not enforce minimum cell size, posterior risk or a guarantee against arbitrary outside knowledge. A declared world can represent many people or none.

# From a rejection to a repair

Suppose a proposed transcript T splits a pair that the authorized view P = H0 join A keeps together. Can a compiler keep everything permitted that can already be computed from T? For deterministic post-processing there is a unique most informative answer, up to renaming.

    R = T meet P
    R <= T     and     R <= P
    For any S <= T and S <= P, we have S <= R.

## Construction and proof

Draw an edge between any two worlds with the same T value or the same P value. Label each world by its connected component. Equal T values receive equal labels, so the label is computable from T. Equal P values also receive equal labels, so the result obeys policy. Any other permitted function of T must be constant along every edge, hence throughout each component. That proves maximality in the information order.

If the previous history H was legal, then H <= T and H <= P. Consequently H <= R. For this reason a repair can preserve what was previously disclosed. It must replace the proposed output before transmission. Computing labels after the recipient sees T is too late.

## A gate example

    world                  NW      NE      SW      SE
    proposed gate           A       B       C       C
    permitted zone          N       N       S       S
    suggested class         0       0       1       1

The checker merges gates A and B. It prints labels in world order only when the repaired view also fits the budget. These labels describe one observer's partition. Real code must preserve the utility of the result and check every recipient of a shared output.

A numeric ceiling can eliminate a greatest solution. With full authority on four locations and a one-bit limit, zone and side are both feasible. Any view above both identifies all four locations and costs two bits. Choosing between the two requires a purpose.

# A contract for the compiler

A function should summarize what different callers can observe, so that callers can compose summaries across a program. The finite checker is an executable specification for testing proposed summaries. A future compiler may conservatively approximate a transcript T by U when T <= U. With a fixed baseline, passing both checks on U implies passing both on T by transitivity and monotonicity of branch counts.

## The boundary of a proof

A declaration must account for return values, logs, errors, recipients, silence, timing and any other observable behavior in scope. The checker sees only supplied columns. The original checker evaluates a single declared scenario. The session checker on pages 7-12 persists histories and pools declared groups across invocations.

Randomness, unbounded loops, unbounded changes to secrets and distributed execution need further semantics. A first compiler experiment should handle finite expressions and conditionals, then compare every inferred view with exhaustive execution on small inputs. The test of soundness is whether a supposedly safe program has a forbidden pair or too many transcripts.

## Where this fits

The algebra is established work [1, 2]. Knowledge tracking across queries [3] and quantitative declassification with synthesized knowledge [4] are particularly close precedents. Our research question is whether ordinary function interfaces can preserve enough information to check repeated releases and produce useful repairs across module boundaries. This draft makes no priority claim.

[1] [Malacaria. Algebraic foundations for quantitative information flow.](https://www.cambridge.org/core/journals/mathematical-structures-in-computer-science/article/abs/algebraic-foundations-for-quantitative-information-flow/B5AA66320F6695C262BE5F064A8D7F5D)

[2] [Kawamoto et al. On the compositionality of quantitative information flow.](https://staff.aist.go.jp/yusuke.kawamoto/papers/LMCS2017.pdf)

[3] [Mardziel et al. Dynamic enforcement of knowledge-based security policies.](https://www.cs.umd.edu/~mwh/papers/mardziel11beliefTR.html)

[4] [Anosy. Approximated knowledge synthesis with refinement types for declassification.](https://arxiv.org/abs/2203.12069)

[5] [Duet. A language and linear type system for enforcing differential privacy.](https://arxiv.org/abs/1909.02481)

# What must survive a restart?

Consider a scheduling service. Yesterday it revealed a building. Today it might reveal a shift. Even if both answers cost one bit in isolation, a second copy of the building and the first copy of the shift can have different consequences. A saved bit count cannot distinguish those cases.

## State for one observer

Fix the world set W, a starting partition B, a policy and deterministic views. H is the partition induced by everything the observer has seen, including B. Assume perfect recall and the same feasible worlds throughout a session. The model treats the occurrence and choice of each proposed query as fixed across worlds.

    H(0) = B
    H(t+1) = H(t) join E(t+1)       for an accepted event
    H(t+1) = H(t)                   for a private rejection

Proposition 1. Resuming with the same B and H gives the same future decisions as replaying the accepted prefix. This holds for fixed policies that depend on the observations only through their partitions.

Proof. At restart, both executions have the same H. A common next view produces the same joined partition and hence the same policy verdict. Acceptance installs that partition in both runs. Private rejection changes neither. Induct over the remaining proposals.

## How much can we discard?

Proposition 2. An exact summary that answers every possible question of the form "does this next view add zero distinctions?" must distinguish all distinct reachable H partitions.

Proof. Take distinct partitions H and K. At least one order comparison fails. If H is not below K, propose a view labeling the cells of H. It costs zero at H and strictly more at K. Otherwise use K. Merging these states would force one wrong answer. With a shared baseline and repeatable queries, if H is not below K, some past query forming H must itself fail to be below K. Otherwise their join with the baseline would be below K. Repeating that query suffices. The reverse case is symmetric.

# Two meanings of incremental cost

A service may want to report how much the next answer splits the current possibilities, and how much it increases the cumulative budget used. These quantities need separate names. Let H be the history, B its original baseline, and J = H join E.

    step(E)   = log2 m(E | H)
    total(H)  = log2 m(H | B)
    delta(E)  = total(J) - total(H)
    0 <= delta(E) <= step(E)

Proof. J refines H, so no baseline cell loses children. The sequential bound on page 3 gives m(J | B) <= m(H | B) times m(E | H). Take logarithms and subtract total(H). The deltas telescope from zero. The step costs need not telescope.

## A new distinction at zero delta

    world               a    b    c    d    e
    baseline            L    L    L    R    R
    current label       1    2    3    4    4
    next answer         0    0    0    0    1

The left cell already contains three histories. The right cell grows from one to two. The largest cell count stays at three. The step is one bit and the delta is zero. An observer in the right cell can now distinguish d from e. A permission forbidding that distinction must still reject the event.

## A cumulative limit

For an integer budget k, require m(J | B) <= 2^k on every proposed update. Replacing B with H changes the question to a local one. Keeping B while discarding H loses the ability to recognize repeated disclosures. Both are necessary for this accounting rule. The checker stores B through the fixed model and H through its cell labels.

# What observers learn together

A coalition C is a declared set of recipients that can pool their observations on the same world. This models distributed knowledge [6]. For each member i, let B_i be its own baseline and H_i its current history. The pooled observer starts with the members' combined background information.

    B_C = join over i in C of B_i
    H_C = join over i in C of H_i
    cell(H_C,w) = intersection over i in C of cell(H_i,w)

The last identity follows by equality of tuples. A world remains possible after pooling exactly when every member's observation agrees with that world. Seeing the same public answer through three members adds the same distinction once.

## An upper bound for a group

    m(H_C | B_C) <= product over i in C of m(H_i | B_i)

Proof. Fix one B_C cell. It lies inside one B_i cell for each i. Member i therefore contributes at most m(H_i | B_i) different labels. The possible tuples are a subset of the Cartesian product of these label sets. Count them and maximize over B_C cells. Taking logarithms gives an additive upper bound.

This bound can be tight for independent coordinates. For duplicate releases the actual count can be far smaller. Even when H_C is more informative than H_i, the measured group cost can be smaller if B_C is already more informative than B_i.

## Each group needs its own contract

A coalition has its own budget, allowed view and protected attributes. Pooling individual permissions by default would authorize exactly the combinations we want to examine. For a public feed, include everything a reader can actually observe. If recipients also have private records, create separate public observers to avoid silently assuming those records are public.

# Preserving possible answers

A team assignment may be sensitive even when the building and shift are accepted facts. The preserve rule requires every target value possible in an initial cell to remain possible in each resulting cell. This is a possibilistic secrecy condition [7].

    Values(S,H,w) = { S(u) : H(u) = H(w) }
    preserve S  iff  for every w,
        Values(S,H,w) = Values(S,B,w)

Because H refines B, the left set can only shrink. A missing label witnesses failure. Equivalently, every resulting cell must intersect every initially feasible target class in its baseline cell. If a label is lost, further observations cannot restore it under perfect recall.

## A counterexample to checking people separately

    assignment        a          b          c          d
    building          north      north      south      south
    shift             day        night      day        night
    team              design     support    support    design

In examples/schedule.rsp the baseline is constant. Each building and each shift contains both teams. Each individual observation satisfies preserve team. For the north and day pair, only assignment a remains, eliminating support. Every pair identifies the team. The coalition fits its two-bit budget and explicitly permits both columns. Only the preserve rule rejects this release.

## What is protected?

Preservation does not bound changes in probability. A label can remain possible while becoming very unlikely. A target already determined at baseline passes vacuously. Two separate preserve rules check each target individually. To protect their joint possibilities, declare a single view labeling the target pairs.

An exact group test uses intersections of member cells before computing target values. Intersecting the members' lists of possible teams would incorrectly leave both teams in this example.

# A wallet across two applications

In examples/wallet.rsp two applications disclose explicit yes or no answers about a single person at a fixed date. The public reader can link the results. We hold timing, sender information and all other observations constant to isolate the effect of composing the two answers.

    age band              under 18      18 to 20      21 plus
    at least 18             no            yes           yes
    at least 21             no            no            yes

Each application sees two labels. The public group sees three possible pairs. The first publication costs one bit. Repeating it adds zero. For the second threshold the step is one bit, the cumulative cost is log2(3) and the delta is log2(3/2). A one-bit group budget rejects the second threshold. Checking only that step against a fresh budget would admit it.

## Time belongs in the world

In examples/sensor.rsp each world describes a possible two-day activity trace. A repeated question can have a different answer. Knowing today's state can also reveal yesterday's state through the constraints defining feasible trajectories.

    trajectory              a       b       c       d
    active yesterday        no      no      yes     yes
    active today            no      yes     no      yes

Repeating yesterday's recorded answer costs zero. Asking about today can add a full bit. Four trajectories are assumed possible here. A different transition model changes the result. Dynamic secrets have a broader literature [8]. This implementation requires the complete finite trajectories in advance.

## The observation boundary matters

In a protocol that publishes successes only, silence is observable only under the right conditions. A known request and a deadline might make it informative. An observer unaware of the request might see nothing distinguishable. An unknown link across accounts likewise requires modeling possible matchings. No chain data or proof verification enters this experiment.

# A rule for committing observations

A proposal specifies a fixed recipient set and an observable view. For each recipient compute its joined history. Leave all other histories untouched. Pool the proposed individual histories for every declared group. Let Q range over individuals and declared groups, with allowed view A_Q and integer limit k_Q.

    For every Q, check the proposed history J_Q
      J_Q <= B_Q join A_Q
      m(J_Q | B_Q) <= 2^k_Q
      preserve each declared target relative to B_Q

## Safety across sessions

Proposition 3. Every committed prefix obeys all declared policies under the finite model, assuming the same trusted state, serialized updates, and no unmodeled observations.

Proof. At initialization every history equals its baseline. The width is one, all permissions hold and no target label is lost. Every accepted step checks all three conditions for every scope before a single commit. A rejected proposal preserves the previous valid state. Induct on serialized steps. Proposition 1 covers restarts. A check on two stale snapshots could approve both halves of the scheduling example, so serialization matters.

## Limits of the prototype

The SQLite transaction orders simulations on one local database. It cannot order a real network send. A copied or restored database can omit past observations. An externally visible rejection or diagnostic may itself disclose information. A deployment must model such signals, prevent rollback and handle crashes between recording and sending. The current checker sends nothing.

## Further reading

[6] [Stanford Encyclopedia of Philosophy. Epistemic Logic, group knowledge.](https://plato.stanford.edu/archives/win2025/entries/logic-epistemic/index.html)

[7] [Halpern and O'Neill. Secrecy in Multiagent Systems.](https://www.cs.cornell.edu/people/oneill/papers/oneillk_secrecy.pdf)

[8] [Mardziel et al. Quantifying Information Flow for Dynamic Secrets.](https://www.cs.umd.edu/~mwh/papers/qif-dynamic-secrets-tr.pdf)
