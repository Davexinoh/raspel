//! A sufficient width bound for a tuple of observed values, conditional
//! on a scope's baseline. This does not change the actual trace or its order.
use crate::{Program, Ty};
use std::collections::HashMap;

pub(super) struct Values {
    // First register with the same typed operation and operand values.
    representative: Vec<usize>,
}

impl Values {
    pub(super) fn new(program: &Program) -> Self {
        let mut classes = HashMap::new();
        let mut representative = Vec::with_capacity(program.code.len());
        for (id, inst) in program.code.iter().enumerate() {
            let args: Vec<usize> = inst.args.iter().map(|&a| representative[a]).collect();
            // The op includes the input name or actual literal. Equal
            // partitions alone are not enough to substitute one value.
            let key = (inst.ty, inst.op.as_str(), args);
            representative.push(*classes.entry(key).or_insert(id));
        }
        Self { representative }
    }

    pub(super) fn bits(
        &self,
        program: &Program,
        baseline: &[usize],
        columns: &[usize],
        math_int: bool,
    ) -> u64 {
        let class = &self.representative;
        let mut known = vec![false; class.len()];
        let mut requested = vec![false; class.len()];
        for &id in baseline {
            known[class[id]] = true;
        }
        for &id in columns {
            requested[class[id]] = true;
        }

        // Visit each class in dependency order. Pay for a requested value
        // only if it cannot be reconstructed from the baseline, constants
        // and earlier paid values. Learning a result never marks its inputs.
        let mut bits = 0u64;
        for (id, inst) in program.code.iter().enumerate() {
            if id != class[id] || known[id] {
                continue;
            }
            if inst.op.starts_with("const ")
                || (!inst.args.is_empty() && inst.args.iter().all(|&arg| known[class[arg]]))
            {
                known[id] = true;
            } else if requested[id] {
                let cost = match inst.ty {
                    Ty::Bool => 1,
                    Ty::Int if !math_int => 64,
                    _ => return u64::MAX,
                };
                bits = bits.saturating_add(cost);
                known[id] = true;
            }
        }
        bits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser;

    #[test]
    fn exact_syntax_shares_values_but_does_not_invert_dependencies() {
        let graph = parser(
            "input n: Int; input m: Int;
            reveal n >= 2 to o; reveal n >= 2 to o; reveal !(n >= 2) to o;
            reveal m >= 2 to o; reveal n >= 3 to o; reveal n to o;",
        )
        .unwrap()
        .program()
        .unwrap();
        let values = Values::new(&graph);
        let ids: Vec<_> = graph.releases.iter().map(|r| r.reg).collect();
        assert_eq!(values.bits(&graph, &[], &ids[..3], true), 1);
        assert_eq!(values.bits(&graph, &[], &ids[..5], true), 3);
        assert_eq!(values.bits(&graph, &ids[..1], &ids[5..], true), u64::MAX);
        assert_eq!(values.bits(&graph, &ids[5..], &ids[..3], true), 0);
        assert_eq!(values.bits(&graph, &ids[5..], &ids, true), 1);
        assert_eq!(values.bits(&graph, &[], &ids, false), 65);
    }

    #[test]
    fn never_underestimate_any_subset_of_three_boolean_inputs() {
        // All 2^6 baselines against all 2^6 requested subsets, checked
        // independently by enumerating every row of the Boolean model.
        let graph = parser(
            "input x: Bool; input y: Bool; input z: Bool;
            reveal x to a; reveal y to a; reveal z to a; reveal x && y to a;
            reveal !(x && y) to a; reveal if z { x && y } else { false } to a;",
        )
        .unwrap()
        .program()
        .unwrap();
        let values = Values::new(&graph);
        let ids = |mask: usize| {
            graph
                .releases
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, r)| r.reg)
                .collect::<Vec<_>>()
        };
        let rows: Vec<usize> = (0usize..8)
            .map(|v| {
                let both = usize::from(v & 3 == 3);
                v | both << 3 | (1 - both) << 4 | usize::from(v == 7) << 5
            })
            .collect();
        for b in 0..64 {
            for t in 0..64 {
                let bits = values.bits(&graph, &ids(b), &ids(t), false);
                let mut groups = [0u64; 64];
                for row in &rows {
                    groups[row & b] |= 1 << (row & t);
                }
                for outcomes in groups {
                    assert!(u64::from(outcomes.count_ones()) <= 1 << bits, "b={b} t={t}");
                }
            }
        }
    }
}
