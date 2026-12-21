//! Preserve the observable trace, including slot order and silence.
//! Rewrite roots only. In particular, assumptions always use the original SSA.
use crate::{
    policy::Policy,
    symbolic::{self, Rewrite},
    Inst, Program, Result, Ty,
};

const MAX_QUERIES: usize = 64;
const MAX_CANDIDATES: usize = 16;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub tag: Option<usize>,
    pub value: usize,
    pub remask: bool,
}

pub(super) struct Plan {
    pub slots: Vec<Slot>,
    pub live: Vec<bool>,
    pub before: usize,
    pub rewrites: usize,
    pub queries: usize,
}

fn mark(program: &Program, roots: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut live = vec![false; program.code.len()];
    let mut stack: Vec<_> = roots.collect();
    while let Some(id) = stack.pop() {
        if !live[id] {
            live[id] = true;
            stack.extend_from_slice(&program.code[id].args);
        }
    }
    live
}

fn slice(program: &Program, policy: &Policy, slots: &[Slot]) -> Vec<bool> {
    let guards = policy.assumptions.iter().copied();
    let outputs = slots
        .iter()
        .flat_map(|s| s.tag.into_iter().chain([s.value]));
    mark(program, guards.chain(outputs))
}

fn count(live: &[bool]) -> usize {
    live.iter().filter(|&&x| x).count()
}

impl Plan {
    pub fn make(program: &mut Program, policy: &Policy, optimize: bool) -> Result<Self> {
        let slots: Vec<_> = program
            .releases
            .iter()
            .map(|s| Slot {
                tag: s.enabled,
                value: s.reg,
                remask: false, // Front end already masks each original payload.
            })
            .collect();
        let live = slice(program, policy, &slots);
        let mut plan = Self {
            before: count(&live),
            live,
            slots,
            rewrites: 0,
            queries: 0,
        };
        if !optimize {
            return Ok(plan);
        }
        let literals = program.code.len();
        for op in ["const false", "const true"] {
            program.code.push(Inst {
                at: 0,
                ty: Ty::Bool,
                op: op.into(),
                args: vec![],
            });
        }
        plan.live.resize(program.code.len(), false);
        let mut proposals = vec![];
        let mut targets = vec![];
        let mut earlier = vec![];
        'slots: for (idx, release) in program.releases.iter().enumerate() {
            let scope = policy
                .scopes
                .iter()
                .find(|s| s.name == release.receiver)
                .ok_or("unbound native recipient")?;
            let roots = release
                .enabled
                .into_iter()
                .map(|id| (id, true))
                .chain([(release.reg, false)]);
            for (original, is_tag) in roots {
                let inst = &program.code[original];
                if inst.args.is_empty() {
                    continue;
                }
                let candidates = scope
                    .allowed
                    .iter()
                    .chain(&scope.known)
                    .copied()
                    .chain(earlier.iter().rev().copied())
                    .take(MAX_CANDIDATES)
                    .chain(literals..literals + 2);
                for replacement in candidates {
                    if proposals.len() == MAX_QUERIES {
                        break 'slots;
                    }
                    if original == replacement || inst.ty != program.code[replacement].ty {
                        continue;
                    }
                    let when = if is_tag { None } else { release.enabled };
                    let check = proposals.len();
                    proposals.push(Rewrite {
                        original,
                        replacement,
                        when,
                    });
                    // An unconditional equality also proves that the candidate
                    // is zero on absent worlds, even if that follows only from
                    // domain assumptions. Otherwise we must reapply the mask.
                    let full = if when.is_some() && proposals.len() < MAX_QUERIES {
                        proposals.push(Rewrite {
                            original,
                            replacement,
                            when: None,
                        });
                        Some(check + 1)
                    } else {
                        None
                    };
                    targets.push((idx, is_tag, check, full));
                }
                earlier.push(original);
            }
        }

        plan.queries = proposals.len();
        let proved = symbolic::check_rewrites(program, policy, &proposals)?;
        let mut cost = plan.before;
        // Recompute the whole slice for each proven alternative to account
        // for shared work. Never introduce a previously unused input.
        for (idx, is_tag, check, full) in targets {
            let proposal = &proposals[check];
            let exact = full.is_some_and(|i| proved[i]);
            if !proved[check] && !exact {
                continue;
            }
            let old = plan.slots[idx];
            if is_tag {
                plan.slots[idx].tag = Some(proposal.replacement);
            } else {
                plan.slots[idx].value = proposal.replacement;
                plan.slots[idx].remask = proposal.when.is_some() && !exact;
            }
            let next = slice(program, policy, &plan.slots);
            let new_cost = count(&next);
            if new_cost < cost && policy.inputs.iter().all(|&id| !next[id] || plan.live[id]) {
                plan.live = next;
                cost = new_cost;
            } else {
                plan.slots[idx] = old;
            }
        }
        plan.rewrites = plan
            .slots
            .iter()
            .zip(&program.releases)
            .map(|(new, old)| {
                usize::from(new.tag != old.enabled) + usize::from(new.value != old.reg)
            })
            .sum();
        Ok(plan)
    }

    pub fn live_count(&self) -> usize {
        count(&self.live)
    }
}
