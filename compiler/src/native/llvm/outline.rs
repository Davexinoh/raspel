//! Bound register pressure on wide tuples of independent choices. Each
//! helper evaluates one closed slice from a private snapshot of its inputs.
use super::{emit, store_run, Choices, Plan, Policy, Program, Result};
use std::collections::HashMap;
use std::fmt::Write;

pub(super) struct Parts {
    inputs: Vec<usize>,
    bodies: Vec<Body>,
}

struct Body {
    reads: Vec<usize>,
    code: Vec<usize>,
}

pub(super) fn partition(
    program: &Program,
    policy: &Policy,
    plan: &Plan,
    numbers: &[usize],
) -> Option<Parts> {
    // These are cost thresholds, not language limits. Keep small and
    // heavily shared expressions on the ordinary first-use schedule.
    if !(16..=128).contains(&plan.slots.len()) || !(48..=128).contains(&policy.inputs.len()) {
        return None;
    }
    let mut seen = vec![usize::MAX; program.code.len()];
    let mut bodies = Vec::new();
    let mut total = 0;
    let mut distinct = 0;
    let mut comparisons = HashMap::new();
    let mut complements = 0;
    for (index, slot) in plan.slots.iter().enumerate() {
        let root = numbers[slot.value];
        if slot.tag.is_some()
            || slot.remask
            || program.code[root].op != "select"
            || seen[root] != usize::MAX
        {
            return None;
        }
        let mut stack = vec![root];
        let mut code = Vec::new();
        let mut reads = Vec::new();
        while let Some(id) = stack.pop() {
            if seen[id] == index {
                continue;
            }
            let fresh = seen[id] == usize::MAX;
            seen[id] = index;
            let inst = &program.code[id];
            if inst.op.starts_with("input ") {
                reads.push(id);
                continue;
            }
            distinct += usize::from(fresh);
            // LLVM can share a comparison across slots even if the two
            // tests have opposite polarity. Count x > y and y >= x as
            // one potential live flag for costing only. Keep the actual
            // predicates, value numbers and solver obligations unchanged.
            if fresh {
                if let Some((op, [a, b])) = inst.ordered_operands() {
                    let key = if op == ">" {
                        (numbers[a], numbers[b])
                    } else {
                        (numbers[b], numbers[a])
                    };
                    if let Some(previous) = comparisons.insert(key, index) {
                        complements += usize::from(previous != index);
                    }
                }
            }
            code.push(id);
            // Oversized helpers can spill as much as the original schedule.
            if code.len() > 64 {
                return None;
            }
            stack.extend(inst.args.iter().map(|&r| numbers[r]));
        }
        if code.len() < 32 {
            return None;
        }
        // SSA operands precede users. The root is the last definition.
        reads.sort_unstable();
        code.sort_unstable();
        debug_assert_eq!(code.last(), Some(&root));
        total += code.len();
        bodies.push(Body { reads, code });
    }
    // With little sharing there are few intermediates to keep live
    // across slots, so the calls can cost more than they save. At the
    // other extreme rebuilding shared work dominates. Bound both ends.
    if (total - distinct + complements) * 16 < total || total * 2 > distinct * 3 {
        return None;
    }
    let inputs: Vec<_> = policy
        .inputs
        .iter()
        .copied()
        .filter(|&r| seen[r] != usize::MAX)
        .collect();
    (inputs.len() >= 48).then_some(Parts { inputs, bodies })
}

pub(super) fn publish(
    ir: &mut String,
    program: &Program,
    numbers: &[usize],
    choices: &Choices,
    parts: &Parts,
) -> Result<()> {
    // Every load and domain check has already run. Copy only inputs used
    // in output slices, before any helper can overwrite an aliased buffer.
    writeln!(
        ir,
        "  %snapshot = alloca i64, i64 {}, align 8",
        parts.inputs.len()
    )
    .unwrap();
    for (i, r) in parts.inputs.iter().enumerate() {
        writeln!(
            ir,
            "  %save{i} = getelementptr i64, ptr %snapshot, i64 {i}
  store i64 %r{r}, ptr %save{i}, align 8"
        )
        .unwrap();
    }
    for i in 0..parts.bodies.len() {
        writeln!(
            ir,
            "  call fastcc void @choice{i}(ptr %snapshot, ptr %outputs)"
        )
        .unwrap();
    }
    ir.push_str("  ret i32 0\n}\n");
    for (i, body) in parts.bodies.iter().enumerate() {
        writeln!(
            ir,
            "define internal fastcc void @choice{i}(ptr %snapshot, ptr %outputs) noinline {{"
        )
        .unwrap();
        for (offset, r) in parts.inputs.iter().enumerate() {
            if body.reads.binary_search(r).is_err() {
                continue;
            }
            writeln!(
                ir,
                "  %saved{r} = getelementptr i64, ptr %snapshot, i64 {offset}
  %r{r} = load i64, ptr %saved{r}, align 8"
            )
            .unwrap();
        }
        emit(ir, program, numbers, choices, &body.code)?;
        let root = body.code.last().unwrap();
        store_run(ir, i, i + 1, "1", &format!("%r{root}"));
        ir.push_str("  ret void\n}\n");
    }
    Ok(())
}
