"""Target-specific disclosure in a finite joint distribution."""
from collections import Counter, defaultdict
from dataclasses import dataclass
from fractions import Fraction
from math import fsum, log2


@dataclass(frozen=True)
class Risk:
    information: float  # I(target; history | baseline), in bits
    guess_before: Fraction
    guess_after: Fraction
    lift: Fraction
    prior: Fraction       # for the maximizing target value and initial cell
    posterior: Fraction   # for the same value in a maximizing transcript
    value: str
    witness: int          # a representative world for that transcript


def measure(weights, base, history, target):
    """Analyze all possible transcripts, conditioning on each baseline cell.

    Every history label must determine its baseline label. Weights are positive
    integer masses, so all comparisons and one-guess probabilities are exact.
    """
    if not weights or not (len(weights) == len(base) == len(history) == len(target)):
        raise ValueError("expected one entry per world")
    before, after = defaultdict(Counter), defaultdict(Counter)
    parents, examples = {}, {}
    for i, (w, b, h, s) in enumerate(zip(weights, base, history, target)):
        if type(w) is not int or w <= 0:
            raise ValueError("weights must be positive integers")
        if parents.setdefault(h, b) != b:
            raise ValueError("history must refine baseline")
        before[b][s] += w
        after[h][s] += w
        examples.setdefault((h, s), i)

    total = sum(weights)
    initial = {b: sum(row.values()) for b, row in before.items()}
    terms = []
    peak = Fraction(0)
    for h, row in after.items():
        b = parents[h]
        mass = sum(row.values())
        for s, joint in row.items():
            prior = Fraction(before[b][s], initial[b])
            posterior = Fraction(joint, mass)
            ratio = posterior / prior
            # Only the reported information uses floating point.
            bits = log2(ratio.numerator) - log2(ratio.denominator)
            terms.append((joint / total) * bits)
            if ratio > peak:
                peak = ratio
                witness = prior, posterior, s, examples[h, s]

    def guess(rows):
        return Fraction(sum(max(row.values()) for row in rows.values()), total)

    return Risk(max(0.0, fsum(terms)), guess(before), guess(after), peak, *witness)
