//! Recognize a comparison selected by the order of its operands.
//! This is a dependency proof only. Code generation independently checks
//! any replacement against the original program.
use super::{Program, Values};

impl Values {
    // Normalize to a > b (strict) or a >= b (non-strict).
    fn comparison(&self, program: &Program, id: usize) -> Option<(usize, usize, bool)> {
        let inst = &program.code[id];
        let [x, y] = *inst.args.as_slice() else {
            return None;
        };
        let (x, y) = (self.number(x), self.number(y));
        match inst.op.as_str() {
            ">" | ">=" => Some((x, y, inst.op == ">")),
            "<" | "<=" => Some((y, x, inst.op == "<")),
            _ => None,
        }
    }

    // If g implies p >= q in Boolean order and !g implies p <= q,
    // then "if g { p || q } else { p && q }" is exactly p. Swapping
    // the branches gives q. Both comparisons must use the same bound
    // and strictness, including at ties.
    pub(super) fn ordered_choice(&self, program: &Program, id: usize) -> Option<usize> {
        let inst = &program.code[id];
        if inst.op != "select" {
            return None;
        }
        let [guard, yes, no] = *inst.args.as_slice() else {
            return None;
        };
        let (hi, lo, _) = self.comparison(program, guard)?;
        let (yes, no) = (&program.code[yes], &program.code[no]);
        let maximum = match (yes.op.as_str(), no.op.as_str()) {
            ("||", "&&") => true,
            ("&&", "||") => false,
            _ => return None,
        };
        let pair = |args: &[usize]| [self.number(args[0]), self.number(args[1])];
        let [x, y] = pair(&yes.args);
        let other = pair(&no.args);
        if other != [x, y] && other != [y, x] {
            return None;
        }
        let (a, b, strict) = self.comparison(program, x)?;
        let (c, d, second_strict) = self.comparison(program, y)?;
        if strict != second_strict {
            return None;
        }
        // Increasing the left side makes the test easier to satisfy.
        // Increasing the right side makes it harder.
        let (larger, smaller) = if b == d {
            (a, c)
        } else if a == c {
            (d, b)
        } else {
            return None;
        };
        if (larger, smaller) == (hi, lo) {
            Some(if maximum { x } else { y })
        } else if (larger, smaller) == (lo, hi) {
            Some(if maximum { y } else { x })
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser;

    #[test]
    fn every_recognized_choice_agrees_on_every_weak_order() {
        type Predicate = fn(i32, i32) -> bool;
        let comparisons: [(&str, Predicate); 4] = [
            (">", |a, b| a > b),
            (">=", |a, b| a >= b),
            ("<", |a, b| a < b),
            ("<=", |a, b| a <= b),
        ];
        let mut recognized = 0;
        for (guard, g) in comparisons {
            for (left, p) in comparisons {
                for (right, q) in comparisons {
                    for (yes, no) in [("||", "&&"), ("&&", "||")] {
                        for reversed in [false, true] {
                            let second = if reversed {
                                format!("k {right} y")
                            } else {
                                format!("y {right} k")
                            };
                            let src = format!(
                                "input x: Int; input y: Int; input k: Int;
                                let a = x {left} k; let b = {second};
                                reveal a to r; reveal b to r;
                                reveal if x {guard} y {{ b {yes} a }} else {{ a {no} b }} to r;"
                            );
                            let program = parser(&src).unwrap().program().unwrap();
                            let values = Values::new(&program);
                            let result = values.ordered_choice(&program, program.releases[2].reg);
                            let Some(chosen) = result else {
                                continue;
                            };
                            recognized += 1;
                            assert!(program.releases[..2].iter().any(|s| s.reg == chosen));
                            // Three values suffice for all relative orders of x, y, k including ties.
                            for x in 0..3 {
                                for y in 0..3 {
                                    for k in 0..3 {
                                        let a = p(x, k);
                                        let b = if reversed { q(k, y) } else { q(y, k) };
                                        let op = if g(x, y) { yes } else { no };
                                        let expected = if op == "||" { a || b } else { a && b };
                                        let actual = if chosen == program.releases[0].reg {
                                            a
                                        } else {
                                            b
                                        };
                                        assert_eq!(
                                            actual, expected,
                                            "{src} at x={x}, y={y}, k={k}"
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(recognized, 64);
    }
}
