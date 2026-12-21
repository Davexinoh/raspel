//! Lower consecutive, unconditional signed comparisons over one value.
//! Every trip count, threshold and output address is fixed at compile time.
use super::{signed_predicate, Program, Slot, Ty};
use std::fmt::Write;

const BLOCK: usize = 32;

pub(super) struct Run {
    pub start: usize,
    pub end: usize,
    pub source: usize,
    predicate: &'static str,
    cuts: [i64; BLOCK],
    delta: i64,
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

pub(super) fn find(program: &Program, numbers: &[usize], slots: &[Slot]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut start = 0;
    while slots.len() - start >= 2 * BLOCK {
        let Some((source, predicate, first)) = threshold(program, numbers, slots[start]) else {
            start += 1;
            continue;
        };
        // Each lane has a fixed starting value. Only the change
        // between corresponding lanes in successive blocks is shared.
        let literal = |slot| {
            let (r, p, k) = threshold(program, numbers, slot)?;
            (r == source && p == predicate).then_some(k)
        };
        let Some(delta) = literal(slots[start + BLOCK])
            .and_then(|next| next.checked_sub(first))
            .filter(|&d| d != 0)
        else {
            start += 1;
            continue;
        };
        let mut cuts = [0; BLOCK];
        let mut end = start;
        'blocks: for chunk in slots[start..].chunks_exact(BLOCK) {
            let offset = i128::from(delta) * ((end - start) / BLOCK) as i128;
            for (k, slot) in cuts.iter_mut().zip(chunk) {
                let Some(value) = literal(*slot) else {
                    break 'blocks;
                };
                if end == start {
                    *k = value;
                } else if i128::from(*k) + offset != i128::from(value) {
                    break 'blocks;
                }
            }
            end += BLOCK;
        }
        if end - start >= 2 * BLOCK {
            runs.push(Run {
                start,
                end,
                source,
                predicate,
                cuts,
                delta,
            });
            start = end;
        } else {
            start += 1;
        }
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
            cuts,
            delta,
        } = *self;
        let len = end - start;
        let metadata = start + 3;
        writeln!(
            ir,
            "  br label %begin{start}
begin{start}:
  br label %bands{start}
bands{start}:
  %i{start} = phi i64 [ 0, %begin{start} ], [ %next{start}, %bands{start} ]
  %delta{start} = phi i64 [ 0, %begin{start} ], [ %advance{start}, %bands{start} ]
  %base{start} = shl i64 %i{start}, 1"
        )
        .unwrap();
        // These unflagged additions are modulo 2^64. Every final
        // signed cut was verified in widened arithmetic during detection.
        for (k, cut) in cuts.iter().enumerate() {
            let id = start + k;
            let word = 2 * id;
            writeln!(ir, "  %cut{id} = add i64 %delta{start}, {cut}").unwrap();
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
        writeln!(
            ir,
            "  %advance{start} = add i64 %delta{start}, {delta}
  %next{start} = add i64 %i{start}, {BLOCK}
  %done{start} = icmp eq i64 %next{start}, {len}
  br i1 %done{start}, label %tail{start}, label %bands{start}, !llvm.loop !{metadata}
tail{start}:"
        )
        .unwrap();
    }
}

pub(super) fn metadata(ir: &mut String, runs: &[Run]) {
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
        let id = run.start + 3;
        writeln!(ir, "!{id} = distinct !{{!{id}, !0, !1, !2}}").unwrap();
    }
}
