//! Exact keys for equality of a complete tuple. These are solver terms
//! only. They must never replace the values in a delivered transcript.
use super::{and, reg, Program, Ty, Values};
use std::fmt::Write;

enum Column {
    Register(usize),
    Band {
        source: usize,
        low: i128,
        high: i128,
    },
}

impl Column {
    fn root(&self) -> &usize {
        match self {
            Self::Register(r) | Self::Band { source: r, .. } => r,
        }
    }

    fn term(&self, world: usize) -> String {
        let x = reg(world, *self.root());
        match self {
            Self::Register(_) => x,
            Self::Band { low, high, .. } => {
                // Arithmetic on bounds happens in i128, and the result
                // lives in SMT Int even when inputs are signed 64-bit.
                format!("(ite (< {x} {low}) {low} (ite (> {x} {high}) {high} {x}))")
            }
        }
    }
}

pub(super) struct Tuple(Vec<Column>);

impl Tuple {
    pub(super) fn raw(columns: &[usize]) -> Self {
        Self(columns.iter().copied().map(Column::Register).collect())
    }

    fn new(program: &Program, values: &Values, columns: Vec<usize>) -> Self {
        let mut key = Vec::new();
        let mut cuts = Vec::new();
        for r in columns {
            if let Some((source, k)) = values.cut(program, r) {
                cuts.push((source, k, r));
            } else {
                key.push(Column::Register(r));
            }
        }
        cuts.sort_unstable();
        // Every predicate at a given cut has the same equality relation,
        // even with reversed operands or opposite polarity. Consecutive
        // cuts a..=b separate each integer in [a,b) and just the two
        // tails. Clamping to [a-1,b] gives exactly one label per class.
        for run in cuts.chunk_by(|(x, a, _), (y, b, _)| x == y && *b <= a + 1) {
            let (source, first, r) = run[0];
            let last = run[run.len() - 1].1;
            key.push(if first == last {
                Column::Register(r)
            } else {
                Column::Band {
                    source,
                    low: first - 1,
                    high: last,
                }
            });
        }
        Self(key)
    }

    pub(super) fn roots(&self) -> impl Iterator<Item = &usize> {
        self.0.iter().map(Column::root)
    }

    pub(super) fn equal(&self, a: usize, b: usize) -> String {
        and(self
            .0
            .iter()
            .map(|c| format!("(= {} {})", c.term(a), c.term(b)))
            .collect())
    }

    // Any strict total order on the keys suffices to break permutation
    // symmetry between copies. Equal columns defer to the next column.
    pub(super) fn ordered(&self, program: &Program, a: usize, b: usize) -> String {
        let mut expr = String::new();
        for col in &self.0 {
            write!(expr, "(ite (= {} {}) ", col.term(a), col.term(b)).unwrap();
        }
        expr.push_str("false");
        for col in self.0.iter().rev() {
            let (left, right) = (col.term(a), col.term(b));
            match program.code[*col.root()].ty {
                Ty::Bool => write!(expr, " (and (not {left}) {right}))"),
                Ty::Int | Ty::Text => write!(expr, " (< {left} {right}))"),
            }
            .unwrap();
        }
        expr
    }
}

impl Values {
    pub(super) fn tuples(
        &self,
        program: &Program,
        base: &[usize],
        trace: &[usize],
    ) -> (Tuple, Tuple) {
        let (base, trace) = self.projection(program, base, trace);
        (
            Tuple::new(program, self, base),
            Tuple::new(program, self, trace),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser;

    #[test]
    fn keys_induce_the_same_partition_for_every_subset_of_cuts() {
        let program = parser(
            "input x: Int;
            reveal 3 <= x to r; reveal x < 1 to r; reveal x > 2 to r;
            reveal 2 > x to r; reveal x <= 4 to r; reveal 0 <= x to r;
            reveal x >= 6 to r; reveal 6 < x to r;",
        )
        .unwrap()
        .program()
        .unwrap();
        let values = Values::new(&program);
        let answers = |x: i128| [3 <= x, x < 1, x > 2, 2 > x, x <= 4, 0 <= x, x >= 6, 6 < x];
        let ids: Vec<_> = program.releases.iter().map(|slot| slot.reg).collect();
        for mask in 0..(1 << ids.len()) {
            let selected = |i: usize| mask & (1 << i) != 0;
            let columns = (0..ids.len())
                .filter(|&i| selected(i))
                .map(|i| ids[i])
                .collect();
            let tuple = Tuple::new(&program, &values, columns);
            for x in -2..=9 {
                for y in -2..=9 {
                    let same = (0..ids.len())
                        .filter(|&i| selected(i))
                        .all(|i| answers(x)[i] == answers(y)[i]);
                    let keyed = tuple.0.iter().all(|col| match *col {
                        Column::Register(r) => {
                            let i = ids.iter().position(|&id| id == r).unwrap();
                            answers(x)[i] == answers(y)[i]
                        }
                        Column::Band { low, high, .. } => x.clamp(low, high) == y.clamp(low, high),
                    });
                    assert_eq!(same, keyed, "mask={mask} x={x} y={y}");
                }
            }
        }
    }
}
