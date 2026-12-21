//! A contiguous record can use pairs of signed words and interleaved
//! presence/payload stores. Recognize the whole tuple or keep scalar code.
use super::{Plan, Policy, Program, Slot};
use crate::Ty;
use std::fmt::Write;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Op {
    Redact(usize),
    Clip(usize, usize),
}

fn field(program: &Program, slot: Slot) -> Option<(Op, usize)> {
    let code = &program.code;
    let select = |id: usize| match code[id].args.as_slice() {
        &[g, t, f] if code[id].op == "select" => Some((g, t, f)),
        _ => None,
    };
    if let Some(tag) = slot.tag {
        // A guarded rewrite can replace only the visible payload. Both
        // representations below must produce zero when the guard is false.
        let x = if slot.remask {
            slot.value
        } else {
            let (g, x, pad) = select(slot.value)?;
            if g != tag || code[pad].op != "const 0" {
                return None;
            }
            x
        };
        return Some((Op::Redact(tag), x));
    }
    // Retain the original test order, even for crossed bounds.
    let (below, lo, inner) = select(slot.value)?;
    let (above, hi, x) = select(inner)?;
    if code[below].ordered_operands()? != (">", [lo, x])
        || code[above].ordered_operands()? != (">", [x, hi])
    {
        return None;
    }
    Some((Op::Clip(lo, hi), x))
}

pub(super) fn publish(ir: &mut String, program: &Program, policy: &Policy, plan: &Plan) -> bool {
    if !(16..=256).contains(&plan.slots.len()) {
        return false;
    }
    let Some((op, first)) = field(program, plan.slots[0]) else {
        return false;
    };
    let Some(start) = policy.inputs.iter().position(|&r| r == first) else {
        return false;
    };
    let Some(inputs) = policy.inputs.get(start..start + plan.slots.len()) else {
        return false;
    };
    // Only input registers have guaranteed definitions in the caller.
    let input = |id: usize| program.code[id].op.starts_with("input ");
    let supported = match op {
        Op::Redact(tag) => plan.guard.is_some() || input(tag),
        Op::Clip(lo, hi) => input(lo) && input(hi),
    };
    if !supported
        || plan.slots.iter().zip(inputs).any(|(&slot, &x)| {
            program.code[x].ty != Ty::Int || field(program, slot) != Some((op, x))
        })
    {
        return false;
    }

    if let (Some(g), Op::Redact(_)) = (&plan.guard, op) {
        g.stream(ir, first, inputs.len());
        return true;
    }

    // Capture every pair before the first store. The ABI permits overlap
    // in either direction. A final singleton never reads past the buffer.
    for (i, pair) in inputs.chunks(2).enumerate() {
        let r = pair[0];
        if pair.len() == 2 {
            writeln!(ir, "  %pair{i} = load <2 x i64>, ptr %p{r}, align 1").unwrap();
        } else {
            writeln!(
                ir,
                "  %pair{i} = insertelement <2 x i64> zeroinitializer, i64 %r{r}, i32 0"
            )
            .unwrap();
        }
    }
    let splat = |ir: &mut String, name: &str, value: &str| {
        writeln!(
            ir,
            "  %first_{name} = insertelement <2 x i64> poison, i64 {value}, i32 0
  %{name} = shufflevector <2 x i64> %first_{name}, <2 x i64> poison, <2 x i32> zeroinitializer"
        )
        .unwrap();
    };
    match op {
        Op::Redact(tag) => {
            splat(ir, "tags", &format!("%r{tag}"));
            // The caller has already checked that tag is exactly zero or one.
            writeln!(ir, "  %bits = sub i64 0, %r{tag}").unwrap();
            splat(ir, "masks", "%bits");
        }
        Op::Clip(lo, hi) => {
            splat(ir, "tags", "1");
            splat(ir, "lower", &format!("%r{lo}"));
            splat(ir, "upper", &format!("%r{hi}"));
        }
    }
    for (i, pair) in inputs.chunks(2).enumerate() {
        match op {
            Op::Redact(_) => writeln!(ir, "  %values{i} = and <2 x i64> %pair{i}, %masks"),
            Op::Clip(..) => writeln!(
                ir,
                "  %below{i} = icmp slt <2 x i64> %pair{i}, %lower
  %above{i} = icmp sgt <2 x i64> %pair{i}, %upper
  %bounded{i} = select <2 x i1> %above{i}, <2 x i64> %upper, <2 x i64> %pair{i}
  %values{i} = select <2 x i1> %below{i}, <2 x i64> %lower, <2 x i64> %bounded{i}"
            ),
        }
        .unwrap();
        let mask = if pair.len() == 2 {
            "<4 x i32> <i32 0, i32 2, i32 1, i32 3>"
        } else {
            "<2 x i32> <i32 0, i32 2>"
        };
        let offset = 4 * i;
        let words = 2 * pair.len();
        writeln!(
            ir,
            "  %packed{i} = shufflevector <2 x i64> %tags, <2 x i64> %values{i}, {mask}
  %dst{i} = getelementptr i64, ptr %outputs, i64 {offset}
  store <{words} x i64> %packed{i}, ptr %dst{i}, align 1"
        )
        .unwrap();
    }
    true
}
