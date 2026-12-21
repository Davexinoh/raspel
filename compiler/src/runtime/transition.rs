//! A changing runtime keeps one lifetime policy over legal paths. Neither
//! the concrete path nor a list of previous input values enters the SMT query.
use super::{load, Basis};
use crate::{
    eval, parser,
    policy::{self, Policy},
    require, symbolic, Block, Program, Reg, Result, Ty,
};
use std::{collections::HashSet, io, path::Path};

#[derive(Clone, PartialEq)]
pub(super) struct Timeline {
    pub edge: String,
    pub summary: Option<String>,
    pub epoch: usize,
}

// Include the epoch in the actual IR operation: value numbering must never
// treat identically named fields in different rows as one expression.
fn stamp(graph: &mut Program, epoch: usize, stable: &HashSet<String>) {
    for inst in &mut graph.code {
        if let Some(name) = inst.op.strip_prefix("input ") {
            let row = if stable.contains(name) { 0 } else { epoch };
            inst.op = format!("input e{row}_{name}");
        }
    }
}

#[derive(Clone, Copy)]
enum Targets {
    All,
    Successor,
}

// Prove two sufficient cases over the current row of the policy SSA.
// STABLE transfers the previous target's proof. FREE can realize the
// entire expression range independently of any predecessor and view.
// A mixture of the two kinds requires the ordinary path proof.
fn transferable(graph: &Program, policy: &Policy, fields: usize) -> (Vec<bool>, HashSet<String>) {
    const STABLE: u8 = 1;
    const FREE: u8 = 2;
    let code = &graph.code;
    let mut used = vec![false; code.len()];
    let mut required = vec![false; code.len()];
    for &root in &policy.assumptions {
        used[root] = true;
        required[root] = true;
    }
    let mut equalities = HashSet::new();
    for (id, inst) in code.iter().enumerate().rev() {
        if used[id] {
            for &arg in &inst.args {
                used[arg] = true;
                if required[id] && inst.op == "&&" {
                    required[arg] = true;
                }
            }
        }
        if required[id] && inst.op == "==" {
            let a = inst.args[0];
            let b = inst.args[1];
            equalities.insert((a.min(b), a.max(b)));
        }
    }
    let offset = policy.inputs.len() - 2 * fields;
    let (prev, next) = policy.inputs[offset..].split_at(fields);
    let mut proof = vec![0; code.len()];
    let mut stable = HashSet::new();
    for (index, (&a, &b)) in prev.iter().zip(next).enumerate() {
        if equalities.contains(&(a, b)) {
            proof[b] = STABLE;
            // Each row instantiates the identical schema and relation.
            // A mandatory self-equality therefore holds at every step.
            let original = &code[policy.inputs[index]].op;
            stable.insert(original.strip_prefix("input e0_").unwrap().to_owned());
        } else if !used[b] {
            proof[b] = FREE;
        }
    }
    for (id, inst) in code.iter().enumerate() {
        if inst.op.starts_with("const ") {
            proof[id] = STABLE | FREE;
        } else if !inst.args.is_empty() {
            proof[id] = inst
                .args
                .iter()
                .fold(STABLE | FREE, |flags, &arg| flags & proof[arg]);
        }
    }
    (proof.into_iter().map(|bits| bits != 0).collect(), stable)
}

struct PathProof {
    graph: Program,
    contract: Policy,
    stable: HashSet<String>,
}

impl PathProof {
    fn link(&mut self, source: &str, epoch: usize) -> Result<()> {
        let mut step = parser(source)?.program()?;
        // Only the proof sees aliases. All epoch registers and all
        // equalities stay in the domain. Delivery reads current inputs.
        stamp(&mut step, epoch, &self.stable);
        self.contract.link(&mut self.graph, step)
    }
}

fn path(rules: &str, edge: &str, epoch: usize, targets: Targets) -> Result<PathProof> {
    let (mut graph, mut contract) = policy::parse(rules)?;
    let mut previous = contract.inputs.clone();
    stamp(&mut graph, 0, &HashSet::new());
    for time in 1..=epoch {
        let row = policy::append(rules, &mut graph)?;
        let mut block = Block {
            code: std::mem::take(&mut graph.code),
            ..Block::default()
        };
        for (&prev, &next) in previous.iter().zip(&row.inputs) {
            let name = block.code[next].op.strip_prefix("input ").unwrap();
            for (prefix, id) in [("prev", prev), ("next", next)] {
                block.vars.insert(
                    format!("{prefix}_{name}"),
                    Reg {
                        id,
                        ty: block.code[id].ty,
                    },
                );
            }
            block.code[next].op = format!("input e{time}_{name}");
        }
        let mut p = parser(edge)?;
        if p.peek() == "<end>" {
            return Err("transition requires at least one assume clause".into());
        }
        while p.peek() != "<end>" {
            let token = p.take();
            if token.text != "assume" {
                return Err(token.error("expected a transition assumption"));
            }
            let r = p.expr(&mut block, 0, 0)?;
            require(&token, r.ty, Ty::Bool)?;
            p.expect(";")?;
            contract.assumptions.push(r.id);
        }
        graph.code = block.code;
        previous = row.inputs;
        contract.inputs.extend_from_slice(&previous);
        contract.assumptions.extend(row.assumptions);
        // The same policy is parsed each time. Only the first baseline
        // is free. Never replace a scope or reset a lifetime budget.
        for (scope, fresh) in contract.scopes.iter_mut().zip(row.scopes) {
            scope.allowed.extend(fresh.allowed);
            if matches!(targets, Targets::Successor) {
                scope.protected.clear();
                scope.minimums.clear();
            }
            scope.protected.extend(fresh.protected);
            scope.minimums.extend(fresh.minimums);
        }
    }
    let mut stable = HashSet::new();
    if epoch > 0 {
        let (proved, fields) = transferable(&graph, &contract, previous.len());
        stable = fields;
        if matches!(targets, Targets::Successor) {
            for s in &mut contract.scopes {
                s.protected.retain(|&(r, _)| !proved[r]);
                s.minimums.retain(|m| !proved[m.target]);
            }
        }
    }
    Ok(PathProof {
        graph,
        contract,
        stable,
    })
}

pub(super) fn pair(rules: &str, edge: &str) -> Result<(Program, Policy)> {
    let proof = path(rules, edge, 1, Targets::All)?;
    Ok((proof.graph, proof.contract))
}

impl Timeline {
    pub(super) fn new(rules: &str, edge: String, base: (&Program, &Policy)) -> Result<Self> {
        if base.1.inputs.is_empty() {
            return Err("transition requires policy inputs".into());
        }
        let PathProof {
            graph, contract, ..
        } = path(rules, &edge, 1, Targets::All)?;
        if !symbolic::total_transition(base, (&graph, &contract))? {
            return Err("transition is not total over the policy domain".into());
        }
        Ok(Self {
            edge,
            epoch: 0,
            summary: None,
        })
    }

    fn history(&self, basis: &Basis, targets: Targets) -> Result<PathProof> {
        let mut proof = path(&basis.rules, &self.edge, self.epoch, targets)?;
        for (epoch, source) in &basis.history {
            proof.link(source, *epoch)?;
        }
        Ok(proof)
    }

    pub(super) fn release(&self, basis: &Basis, source: &str) -> Result<(bool, bool)> {
        let mut proof = self.history(basis, Targets::All)?;
        let prior: Vec<_> = proof
            .contract
            .scopes
            .iter()
            .map(|s| s.trace.len())
            .collect();
        proof.link(source, self.epoch)?;
        symbolic::check_extension(&proof.graph, &proof.contract, &prior)
    }
}

pub(super) fn advance(dir: &Path, expected: usize) -> Result<bool> {
    let inputs = io::read_to_string(io::stdin()).map_err(|_| "expected UTF-8 input")?;
    let (basis, needs_proof) = {
        let (_lock, mut state) = load(dir)?;
        let timeline = state
            .timeline
            .as_ref()
            .ok_or("fixed runtime cannot advance")?;
        if expected != timeline.epoch {
            return Err("stale epoch".into());
        }
        let PathProof {
            graph, contract, ..
        } = path(&state.rules, &timeline.edge, 1, Targets::Successor)?;
        eval::validate_pair(&graph, &contract, &state.inputs, &inputs)?;
        if let Some(saved) = &timeline.summary {
            let Some(summary) = super::bounded::advance(saved, &state.rules, &graph, &contract)?
            else {
                eprintln!("DENIED | no transition committed");
                return Ok(false);
            };
            let epoch = expected.checked_add(1).ok_or("epoch overflow")?;
            state.timeline = Some(Timeline {
                edge: timeline.edge.clone(),
                epoch,
                summary: Some(summary),
            });
            state.inputs = inputs;
            state.save(dir)?;
            eprintln!("ADVANCED | epoch={epoch}");
            return Ok(true);
        }
        // The two-row transfer test depends only on the pinned edge
        // and schema. No path construction if every target transfers.
        let pending = contract
            .scopes
            .iter()
            .any(|s| !s.protected.is_empty() || !s.minimums.is_empty());
        (Basis::from_state(&state), pending)
    };
    let mut next = basis.timeline.clone().ok_or("missing transition")?;
    next.epoch = expected.checked_add(1).ok_or("epoch overflow")?;
    // Even a silent step creates new protected targets. An old message
    // could already determine one of them through the declared relation.
    if needs_proof {
        let PathProof {
            graph, contract, ..
        } = next.history(&basis, Targets::Successor)?;
        if !symbolic::check_advance(&graph, &contract)? {
            eprintln!("DENIED | no transition committed");
            return Ok(false);
        }
    }
    let (_lock, mut state) = load(dir)?;
    if Basis::from_state(&state) != basis {
        return Err("history changed during transition, retry with current epoch".into());
    }
    state.timeline = Some(next);
    state.inputs = inputs;
    state.save(dir)?;
    eprintln!("ADVANCED | epoch={}", state.epoch());
    Ok(true)
}
