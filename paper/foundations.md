# Disclosure as a computational resource

A program answers a question. What can its recipient now tell apart? Our proposal for a general-purpose language starts with this question at every observable effect. The compiler should remember what each recipient has seen, check which distinctions the program may reveal, and bound how many new distinctions it makes.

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

A declaration must account for return values, logs, errors, recipients, silence, timing and any other observable behavior in scope. The checker sees only supplied columns. Pooling recipients requires a separate observer with their combined baseline and outputs. History spans a single declared scenario. Across requests it must be carried forward explicitly.

Randomness, unbounded loops, changing secrets, concurrency and persistent histories need further semantics. A first compiler experiment should handle finite expressions and conditionals, then compare every inferred view with exhaustive execution on small inputs. The test of soundness is whether a supposedly safe program has a forbidden pair or too many transcripts.

## Where this fits

The algebra is established work [1, 2]. Knowledge tracking across queries [3] and quantitative declassification with synthesized knowledge [4] are particularly close precedents. Our research question is whether ordinary function interfaces can preserve enough information to check repeated releases and produce useful repairs across module boundaries. This draft makes no priority claim.

[1] [Malacaria. Algebraic foundations for quantitative information flow.](https://www.cambridge.org/core/journals/mathematical-structures-in-computer-science/article/abs/algebraic-foundations-for-quantitative-information-flow/B5AA66320F6695C262BE5F064A8D7F5D)

[2] [Kawamoto et al. On the compositionality of quantitative information flow.](https://staff.aist.go.jp/yusuke.kawamoto/papers/LMCS2017.pdf)

[3] [Mardziel et al. Dynamic enforcement of knowledge-based security policies.](https://www.cs.umd.edu/~mwh/papers/mardziel11beliefTR.html)

[4] [Anosy. Approximated knowledge synthesis with refinement types for declassification.](https://arxiv.org/abs/2203.12069)

[5] [Duet. A language and linear type system for enforcing differential privacy.](https://arxiv.org/abs/1909.02481)
