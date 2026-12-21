//! Encode a chain of choices between two local words as one Boolean
//! selector. Only root expressions are candidates. A shared subexpression
//! already has a local and is never expanded again.
use super::{comparison, complement, Body, Program, Result, I};

struct Step<'a> {
    lhs: u32,
    rhs: u32,
    hit: &'a str,
    miss: &'a str,
    leaf: u32,
}

pub(super) struct Selector<'a> {
    steps: Vec<Step<'a>>,
    first: u32,
    last: u32,
}

pub(super) fn plan<'a>(
    program: &'a Program,
    numbers: &[usize],
    locals: &[Option<u32>],
    root: usize,
) -> Option<Selector<'a>> {
    let local = |id: usize| locals[numbers[id]];
    let mut id = root;
    let mut steps = Vec::new();
    while local(id).is_none() {
        let node = &program.code[numbers[id]];
        let ("select", &[g, a, b]) = (node.op.as_str(), node.args.as_slice()) else {
            return None;
        };
        // A comparison used elsewhere must keep its original polarity.
        if local(g).is_some() {
            return None;
        }
        let guard = &program.code[numbers[g]];
        let [lhs, rhs] = *guard.args.as_slice() else {
            return None;
        };
        let op = guard.op.as_str();
        let inverse = complement(op)?;
        // Orient the comparison so a hit chooses the local word and a
        // miss continues down the chain, regardless of source arm order.
        let (leaf, next, hit, miss) = if let Some(word) = local(a) {
            (word, b, op, inverse)
        } else {
            (local(b)?, a, inverse, op)
        };
        if steps.is_empty() && local(next).is_some() {
            return None;
        }
        steps.push(Step {
            lhs: local(lhs)?,
            rhs: local(rhs)?,
            hit,
            miss,
            leaf,
        });
        id = next;
    }
    let last = local(id)?;
    let first = steps.iter().map(|s| s.leaf).find(|&word| word != last)?;
    if steps.iter().any(|s| s.leaf != first && s.leaf != last) {
        return None;
    }
    Some(Selector { steps, first, last })
}

impl Selector<'_> {
    pub(super) fn emit(self, body: &mut Body) -> Result<()> {
        body.instruction(&I::LocalGet(self.first));
        body.instruction(&I::LocalGet(self.last));
        // The suffix initially returns last, so its flag is false. Work
        // inside out. A hit choosing first gives hit OR suffix. A hit
        // choosing last gives miss AND suffix. Skip a constant-false tail.
        let mut started = false;
        for step in self.steps.into_iter().rev() {
            let first = step.leaf == self.first;
            if !started && !first {
                continue;
            }
            let op = if first { step.hit } else { step.miss };
            body.instruction(&I::LocalGet(step.lhs));
            body.instruction(&I::LocalGet(step.rhs));
            body.instruction(&comparison(op)?);
            if started {
                body.instruction(&if first { I::I32Or } else { I::I32And });
            }
            started = true;
        }
        body.instruction(&I::Select);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{invoke, lower, Op, Parser, Payload, Val};
    use crate::parser;

    fn selects(bytes: &[u8]) -> usize {
        let mut count = 0;
        for payload in Parser::new(0).parse_all(bytes) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                for op in body.get_operators_reader().unwrap() {
                    if matches!(op.unwrap(), Op::Select) {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    #[test]
    fn both_arm_orders_preserve_signed_ties_and_payload_words() {
        for op in ["==", "!=", "<", "<=", ">", ">="] {
            for local_first in [false, true] {
                for leaf in ["a", "b"] {
                    let inner = "if y == z { b } else { a }";
                    let (yes, no) = if local_first {
                        (leaf, inner)
                    } else {
                        (inner, leaf)
                    };
                    let src = format!(
                        "input x: Int; input y: Int; input z: Int; input a: Int; input b: Int;
                         reveal if x {op} y {{ {yes} }} else {{ {no} }} to r;"
                    );
                    let program = parser(&src).unwrap().program().unwrap();
                    let plan = lower(&program).unwrap();
                    assert_eq!(selects(&plan.bytes), 1);
                    for x in [i64::MIN, 0, i64::MAX] {
                        for z in [0, 1] {
                            let test = match op {
                                "==" => x == 0,
                                "!=" => x != 0,
                                "<" => x < 0,
                                "<=" => x <= 0,
                                ">" => x > 0,
                                ">=" => x >= 0,
                                _ => unreachable!(),
                            };
                            let choose_b = if test == local_first {
                                leaf == "b"
                            } else {
                                z == 0
                            };
                            let args = [x, 0, z, i64::MIN, i64::MAX].map(Val::I64);
                            let mut out = [Val::I64(0), Val::I64(0)];
                            invoke(&plan.bytes, &args, &mut out, plan.fuel).unwrap();
                            assert_eq!(out[0].i64(), Some(1));
                            assert_eq!(
                                out[1].i64(),
                                Some(if choose_b { i64::MAX } else { i64::MIN })
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn repeated_terminal_words_and_shared_roots_preserve_text_ids() {
        let src = "input a: Text; input b: Text; input x: Int; input y: Int; input z: Int;
                   let tail = if x == y { a } else { a };
                   let choice = if y < z { b } else { if x > z { tail } else { a } };
                   reveal choice to r; reveal choice to r;";
        let program = parser(src).unwrap().program().unwrap();
        let plan = lower(&program).unwrap();
        assert_eq!(selects(&plan.bytes), 1);
        for y in [-1, 0, 1] {
            let mut out = vec![Val::I64(0); 4];
            let args = [0, 1, 1, y, 0].map(Val::I64);
            invoke(&plan.bytes, &args, &mut out, plan.fuel).unwrap();
            let words: Vec<_> = out.iter().map(|v| v.i64().unwrap()).collect();
            let expected = i64::from(y < 0);
            assert_eq!(words, [1, expected, 1, expected]);
        }
    }

    #[test]
    fn shared_comparisons_and_third_leaves_keep_ordinary_selects() {
        let prefix = "input x: Int; input y: Int; input z: Int; ";
        for body in [
            "reveal if x < y { x } else { if y == z { y } else { z } } to r;",
            "reveal if x < y { x } else { if y == z { y } else { x } } to r;
             reveal y > x to r;",
        ] {
            let program = parser(&format!("{prefix}{body}"))
                .unwrap()
                .program()
                .unwrap();
            assert_eq!(selects(&lower(&program).unwrap().bytes), 2);
        }
    }
}
