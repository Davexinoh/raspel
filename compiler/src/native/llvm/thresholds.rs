//! Lower consecutive, unconditional signed comparisons over one value.
//! Every trip count, threshold and output address is fixed at compile time.
use super::{signed_predicate, Program, Slot, Ty};
use std::fmt::Write;

const BLOCK: usize = 32;
const MIN_WIDTH: usize = 8;

#[derive(Clone, Copy)]
enum Pattern {
    Translated { delta: i64 },
    Table { bits: usize },
}

pub(super) struct Run {
    pub start: usize,
    pub end: usize,
    pub source: usize,
    predicate: &'static str,
    // A translated loop stores just its first block. A literal
    // loop stores the complete sequence in output order.
    cuts: Vec<i64>,
    pattern: Pattern,
}

fn threshold(
    program: &Program,
    numbers: &[usize],
    slot: Slot,
) -> Option<(usize, &'static str, i64)> {
    if slot.tag.is_some() || slot.remask {
        return None;
    }
    let inst = &program.code[slot.value];
    let (op, [a, b]) = inst.ordered_operands()?;
    let (source, literal, pred) = if program.code[b].op.starts_with("const ") {
        (a, b, signed_predicate(op)?)
    } else {
        // k > x is x < k. Preserve strictness without changing k.
        (b, a, signed_predicate(if op == ">" { "<" } else { "<=" })?)
    };
    let constant = &program.code[literal];
    if constant.ty != Ty::Int {
        return None;
    }
    let value = constant.op.strip_prefix("const ")?.parse().ok()?;
    Some((numbers[source], pred, value))
}

// A fixed difference between corresponding lanes of adjacent blocks
// implies by induction that cut[i * width + j] = cut[j] + i * delta.
// Return the length of the matching prefix, including a partial block.
fn translated(cuts: &[i64], width: usize) -> Option<(usize, i64)> {
    debug_assert!((MIN_WIDTH..=BLOCK).contains(&width));
    let delta = cuts.get(width)?.checked_sub(cuts[0])?;
    if delta == 0 {
        return None;
    }
    let mut len = width;
    for (&prev, &next) in cuts.iter().zip(&cuts[width..]) {
        if next.checked_sub(prev) != Some(delta) {
            break;
        }
        len += 1;
    }
    (len >= 2 * width).then_some((len, delta))
}

fn table_bits(cuts: &[i64]) -> usize {
    // Nonnegative constants can be stored in unsigned lanes.
    // Casting a negative literal to u64 forces a full-width lane.
    match cuts.iter().map(|&k| k as u64).max().unwrap_or(0) {
        0..=255 => 8,
        256..=65_535 => 16,
        65_536..=4_294_967_295 => 32,
        _ => 64,
    }
}

// Split only where the store emitter can pack an entire repeated
// value. Short ties remain in the sequence even across a block
// boundary. Round each independent span down to complete blocks.
fn remaining_runs(
    cuts: &[i64],
    base: usize,
    source: usize,
    predicate: &'static str,
    runs: &mut Vec<Run>,
) {
    let mut emit = |start: usize, end: usize| {
        let span = &cuts[start..end];
        if span.len() < 4 * BLOCK {
            return;
        }
        // A period such as 17 never lines up with 32 lanes. Try a
        // bounded set of narrower widths once per remaining span.
        // Require every cut to match, including the scalar tail.
        let candidate = (MIN_WIDTH..BLOCK).find_map(|width| {
            let (len, delta) = translated(span, width)?;
            (len == span.len()).then_some((width, delta))
        });
        let (len, values, pattern) = match candidate {
            Some((width, delta)) => {
                let len = span.len() / width * width;
                (len, &span[..width], Pattern::Translated { delta })
            }
            None => {
                let len = span.len() / BLOCK * BLOCK;
                let values = &span[..len];
                (
                    len,
                    values,
                    Pattern::Table {
                        bits: table_bits(values),
                    },
                )
            }
        };
        runs.push(Run {
            start: base + start,
            end: base + start + len,
            source,
            predicate,
            cuts: values.to_vec(),
            pattern,
        });
    };
    let mut start = 0;
    let mut pos = 0;
    for group in cuts.chunk_by(|a, b| a == b) {
        if group.len() >= super::PACK_AT {
            emit(start, pos);
            start = pos + group.len();
        }
        pos += group.len();
    }
    emit(start, pos);
}

pub(super) fn find(program: &Program, numbers: &[usize], slots: &[Slot]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut base = 0;
    let mut cuts = Vec::new();
    while slots.len() - base >= 2 * BLOCK {
        let Some((source, predicate, first)) = threshold(program, numbers, slots[base]) else {
            base += 1;
            continue;
        };
        // Parse a maximal sequence over the same value and predicate.
        cuts.clear();
        cuts.push(first);
        for &slot in &slots[base + 1..] {
            match threshold(program, numbers, slot) {
                Some((r, p, k)) if r == source && p == predicate => cuts.push(k),
                _ => break,
            }
        }
        // Prefer 32-lane translations. Consider narrower loops and tables for
        // unclaimed spans before, between and after them.
        let mut pending = 0;
        let mut i = 0;
        while cuts.len() - i >= 2 * BLOCK {
            if let Some((len, delta)) = translated(&cuts[i..], BLOCK) {
                let len = len / BLOCK * BLOCK;
                remaining_runs(
                    &cuts[pending..i],
                    base + pending,
                    source,
                    predicate,
                    &mut runs,
                );
                runs.push(Run {
                    start: base + i,
                    end: base + i + len,
                    source,
                    predicate,
                    cuts: cuts[i..i + BLOCK].to_vec(),
                    pattern: Pattern::Translated { delta },
                });
                i += len;
                pending = i;
            } else {
                i += 1;
            }
        }
        remaining_runs(
            &cuts[pending..],
            base + pending,
            source,
            predicate,
            &mut runs,
        );
        base += cuts.len();
    }
    runs
}

impl Run {
    pub fn emit(&self, ir: &mut String) {
        let Self {
            start,
            end,
            source,
            predicate,
            ref cuts,
            pattern,
        } = *self;
        let len = end - start;
        let metadata = start + 3;
        writeln!(
            ir,
            "  br label %begin{start}
begin{start}:
  br label %bands{start}
bands{start}:
  %i{start} = phi i64 [ 0, %begin{start} ], [ %next{start}, %bands{start} ]"
        )
        .unwrap();
        if matches!(pattern, Pattern::Translated { .. }) {
            writeln!(ir, "  %delta{start} = phi i64 [ 0, %begin{start} ], [ %advance{start}, %bands{start} ]").unwrap();
        }
        writeln!(ir, "  %base{start} = shl i64 %i{start}, 1").unwrap();
        let width = match pattern {
            Pattern::Translated { .. } => cuts.len(),
            Pattern::Table { .. } => BLOCK,
        };
        debug_assert!(len.is_multiple_of(width));
        for (k, cut) in cuts[..width].iter().enumerate() {
            let id = start + k;
            let word = 2 * id;
            match pattern {
                Pattern::Translated { .. } => {
                    // The low 64 bits represent the checked signed cut.
                    writeln!(ir, "  %cut{id} = add i64 %delta{start}, {cut}").unwrap();
                }
                Pattern::Table { bits } => {
                    // Each address depends only on the public slot index.
                    let align = bits / 8;
                    writeln!(
                        ir,
                        "  %idx{id} = add i64 %i{start}, {k}
  %literal{id} = getelementptr i{bits}, ptr @cuts{start}, i64 %idx{id}"
                    )
                    .unwrap();
                    if bits == 64 {
                        writeln!(ir, "  %cut{id} = load i64, ptr %literal{id}, align 8").unwrap();
                    } else {
                        writeln!(
                            ir,
                            "  %small{id} = load i{bits}, ptr %literal{id}, align {align}
  %cut{id} = zext i{bits} %small{id} to i64"
                        )
                        .unwrap();
                    }
                }
            }
            writeln!(
                ir,
                "  %flag{id} = icmp {predicate} i64 %r{source}, %cut{id}
  %val{id} = zext i1 %flag{id} to i64
  %offset{id} = add i64 %base{start}, {word}
  %pair{id} = getelementptr i64, ptr %outputs, i64 %offset{id}
  %pay{id} = getelementptr i64, ptr %pair{id}, i64 1
  store i64 1, ptr %pair{id}, align 1
  store i64 %val{id}, ptr %pay{id}, align 1"
            )
            .unwrap();
        }
        if let Pattern::Translated { delta } = pattern {
            writeln!(ir, "  %advance{start} = add i64 %delta{start}, {delta}").unwrap();
        }
        writeln!(
            ir,
            "  %next{start} = add i64 %i{start}, {width}
  %done{start} = icmp eq i64 %next{start}, {len}
  br i1 %done{start}, label %tail{start}, label %bands{start}, !llvm.loop !{metadata}
tail{start}:"
        )
        .unwrap();
    }
}

pub(super) fn definitions(ir: &mut String, runs: &[Run]) {
    if runs.is_empty() {
        return;
    }
    // Keep this manually blocked loop intact. Re-vectorization increased
    // both code size and latency for long runs on the measured ARM64 host.
    ir.push_str(
        r#"!0 = !{!"llvm.loop.unroll.disable"}
!1 = !{!"llvm.loop.vectorize.enable", i1 false}
!2 = !{!"llvm.loop.interleave.count", i32 1}
"#,
    );
    for run in runs {
        if let Pattern::Table { bits } = run.pattern {
            let len = run.cuts.len();
            write!(
                ir,
                "@cuts{} = private unnamed_addr constant [{len} x i{bits}] [",
                run.start
            )
            .unwrap();
            for (i, k) in run.cuts.iter().enumerate() {
                if i != 0 {
                    ir.push_str(", ");
                }
                write!(ir, "i{bits} {k}").unwrap();
            }
            ir.push_str("], align 16\n");
        }
        let id = run.start + 3;
        writeln!(ir, "!{id} = distinct !{{!{id}, !0, !1, !2}}").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_check_every_difference_and_reject_wraparound() {
        for width in MIN_WIDTH..=BLOCK {
            for delta in [-101_i64, 101] {
                let mut cuts: Vec<_> = (0..5 * width + 3)
                    .map(|i| (i % width) as i64 * 13 + (i / width) as i64 * delta)
                    .collect();
                assert_eq!(translated(&cuts, width), Some((cuts.len(), delta)));
                for i in width..cuts.len() {
                    cuts[i] += 1;
                    let expected = (i >= 2 * width).then_some((i, delta));
                    assert_eq!(translated(&cuts, width), expected);
                    cuts[i] -= 1;
                }
            }
        }
        let mut cuts = [i64::MAX; 2 * BLOCK];
        cuts[BLOCK..].fill(i64::MIN);
        assert_eq!(translated(&cuts, BLOCK), None);
        cuts.reverse();
        assert_eq!(translated(&cuts, BLOCK), None);
    }
}
