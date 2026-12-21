//! A changing runtime keeps one lifetime policy over legal paths. Neither
//! the concrete path nor a list of previous input values enters the SMT query.
use super::{load, Basis};
use crate::{
    eval, parser,
    policy::{self, Policy},
    require, symbolic, Block, Program, Reg, Result, Ty,
};
use std::{io, path::Path};

#[derive(Clone, PartialEq)]
pub(super) struct Timeline {
    pub edge: String,
    pub epoch: usize,
}

// Include the epoch in the actual IR operation: value numbering must never
// treat identically named fields in different rows as one expression.
fn stamp(graph: &mut Program, epoch: usize) {
    for inst in &mut graph.code {
        if let Some(name) = inst.op.strip_prefix("input ") {
            inst.op = format!("input e{epoch}_{name}");
        }
    }
}

fn path(rules: &str, edge: &str, epoch: usize) -> Result<(Program, Policy)> {
    let (mut graph, mut contract) = policy::parse(rules)?;
    let mut previous = contract.inputs.clone();
    stamp(&mut graph, 0);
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
            scope.protected.extend(fresh.protected);
            scope.minimums.extend(fresh.minimums);
        }
    }
    Ok((graph, contract))
}

impl Timeline {
    pub(super) fn new(rules: &str, edge: String, base: (&Program, &Policy)) -> Result<Self> {
        if base.1.inputs.is_empty() {
            return Err("transition requires policy inputs".into());
        }
        let (graph, contract) = path(rules, &edge, 1)?;
        if !symbolic::total_transition(base, (&graph, &contract))? {
            return Err("transition is not total over the policy domain".into());
        }
        Ok(Self { edge, epoch: 0 })
    }

    pub(super) fn verify(&self, basis: &Basis, candidate: Option<&str>) -> Result<bool> {
        let (mut graph, mut contract) = path(&basis.rules, &self.edge, self.epoch)?;
        let prior = basis.history.iter().map(|(t, s)| (*t, s.as_str()));
        for (epoch, source) in prior.chain(candidate.map(|s| (self.epoch, s))) {
            let mut step = parser(source)?.program()?;
            stamp(&mut step, epoch);
            contract.link(&mut graph, step)?;
        }
        symbolic::verify(&graph, &contract, false, false)
    }
}

pub(super) fn advance(dir: &Path, expected: usize) -> Result<bool> {
    let inputs = io::read_to_string(io::stdin()).map_err(|_| "expected UTF-8 input")?;
    let basis = {
        let (_lock, state) = load(dir)?;
        let timeline = state
            .timeline
            .as_ref()
            .ok_or("fixed runtime cannot advance")?;
        if expected != timeline.epoch {
            return Err("stale epoch".into());
        }
        let (graph, contract) = path(&state.rules, &timeline.edge, 1)?;
        eval::validate_pair(&graph, &contract, &state.inputs, &inputs)?;
        Basis::from_state(&state)
    };
    let mut next = basis.timeline.clone().ok_or("missing transition")?;
    next.epoch = expected.checked_add(1).ok_or("epoch overflow")?;
    // Even a silent step creates new protected targets. An old message
    // could already determine one of them through the declared relation.
    if !next.verify(&basis, None)? {
        eprintln!("DENIED | no transition committed");
        return Ok(false);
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
