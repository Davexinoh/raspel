//! Trusted policy expressions may depend only on declared input registers.
use super::{parser, require, Block, Program, Result, Ty};

pub struct Gate {
    pub line: usize,
    pub prefix: usize, // Columns visible before this slot, excluding its own tag.
    pub request: bool,
}

#[derive(Default)]
pub struct Scope {
    pub name: String,
    pub members: Vec<usize>,
    pub budget: u32,
    pub known: Vec<usize>,
    pub allowed: Vec<usize>,
    pub protected: Vec<(usize, usize)>, // (target register, policy line)
    pub trace: Vec<usize>,
    pub gates: Vec<Gate>,
}

#[derive(Default)]
pub struct Policy {
    pub inputs: Vec<usize>,
    pub assumptions: Vec<usize>,
    pub scopes: Vec<Scope>,
}

impl Policy {
    fn index(&self, name: &str) -> Result<usize> {
        self.scopes
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| format!("unknown observer or group '{name}'"))
    }

    fn route(&mut self, releases: &[super::Release]) -> Result<()> {
        for e in releases {
            let i = self
                .index(&e.receiver)
                .map_err(|s| format!("release line {}: {s}", e.line))?;
            if !self.scopes[i].members.is_empty() {
                return Err(format!("line {}: cannot send to a coalition", e.line));
            }
            for (j, s) in self.scopes.iter_mut().enumerate() {
                if j == i || s.members.contains(&i) {
                    if let Some(tag) = e.enabled {
                        s.gates.push(Gate {
                            line: e.line,
                            prefix: s.trace.len(),
                            request: e.request,
                        });
                        s.trace.push(tag);
                    }
                    s.trace.push(e.reg)
                }
            }
        }
        Ok(())
    }

    // Each program has a private namespace. Only policy inputs cross step boundaries.
    pub fn link(&mut self, graph: &mut Program, mut step: Program) -> Result<()> {
        let inputs: std::collections::HashMap<_, _> = self
            .inputs
            .iter()
            .map(|&r| (graph.code[r].op.clone(), r))
            .collect();
        let mut ids = Vec::with_capacity(step.code.len());
        for mut inst in step.code {
            let r = if let Some(name) = inst.op.strip_prefix("input ") {
                let &id = inputs
                    .get(&inst.op)
                    .ok_or_else(|| format!("program input '{name}' missing from trusted policy"))?;
                if graph.code[id].ty != inst.ty {
                    return Err(format!(
                        "line {}: type mismatch for input '{name}'",
                        inst.at
                    ));
                }
                id
            } else {
                for arg in &mut inst.args {
                    *arg = ids[*arg];
                }
                graph.code.push(inst);
                graph.code.len() - 1
            };
            ids.push(r);
        }
        for e in &mut step.releases {
            e.reg = ids[e.reg];
            e.enabled = e.enabled.map(|r| ids[r]);
        }
        self.route(&step.releases)?;
        graph.releases.extend(step.releases);
        Ok(())
    }
}

pub fn parse(source: &str) -> Result<(Program, Policy)> {
    let mut p = parser(source)?;
    let mut policy = Policy::default();
    let mut b = Block::default();
    while p.peek() != "<end>" {
        let op = p.take();
        match op.text.as_str() {
            "input" => {
                let name = p.name()?;
                if b.vars.contains_key(&name.text) {
                    return Err(name.error("duplicate policy input"));
                }
                p.expect(":")?;
                let ty = p.ty()?;
                let r = b.emit(op.line, ty, &format!("input {}", name.text), vec![]);
                b.vars.insert(name.text, r);
                policy.inputs.push(r.id);
            }
            "assume" => {
                let r = p.expr(&mut b, 0, 0)?;
                require(&op, r.ty, Ty::Bool)?;
                policy.assumptions.push(r.id);
            }
            "observer" | "coalition" => {
                let name = p.name()?;
                if policy.index(&name.text).is_ok() {
                    return Err(name.error("duplicate scope"));
                }
                let mut members = vec![];
                if op.text == "coalition" {
                    while p.peek() != "budget" {
                        let member = p.name()?;
                        let i = policy.index(&member.text).map_err(|e| member.error(&e))?;
                        if !policy.scopes[i].members.is_empty() || members.contains(&i) {
                            return Err(member.error("expected distinct individual observers"));
                        }
                        members.push(i);
                    }
                    if members.len() < 2 {
                        return Err(name.error("coalition requires at least two members"));
                    }
                }
                p.expect("budget")?;
                let k = p.take();
                let budget = k
                    .text
                    .parse::<u32>()
                    .map_err(|_| k.error("expected a nonnegative integer budget"))?;
                policy.scopes.push(Scope {
                    name: name.text,
                    members,
                    budget,
                    ..Scope::default()
                });
            }
            "allow" | "knows" | "preserve" => {
                let who = p.name()?;
                let i = policy.index(&who.text).map_err(|e| who.error(&e))?;
                let r = p.expr(&mut b, 0, 0)?;
                let s = &mut policy.scopes[i];
                match op.text.as_str() {
                    "allow" => s.allowed.push(r.id),
                    "preserve" => s.protected.push((r.id, op.line)),
                    _ if s.members.is_empty() => s.known.push(r.id),
                    _ => return Err(op.error("coalitions inherit member baselines")),
                }
            }
            "max_lift" | "weights" => {
                return Err(
                    op.error("probability requires a measure; use the weighted finite checker")
                )
            }
            _ => return Err(op.error("unknown symbolic policy declaration")),
        }
        p.expect(";")?;
    }
    if policy.scopes.is_empty() {
        return Err("policy requires at least one observer".into());
    }
    for i in 0..policy.scopes.len() {
        for m in policy.scopes[i].members.clone() {
            let known = policy.scopes[m].known.clone();
            policy.scopes[i].known.extend(known);
        }
    }
    Ok((
        Program {
            code: b.code,
            releases: Vec::new(),
        },
        policy,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_policy_inputs_cross_step_boundaries() {
        let (mut g, mut p) = parse(
            "input y: Bool; input x: Bool; observer a budget 1; observer b budget 1; coalition c a b budget 1;"
        ).unwrap();
        for src in [
            "input x: Bool; let r = !x; reveal r to a;",
            "input x: Bool; input y: Bool; let r = x == y; reveal r to b;",
        ] {
            p.link(&mut g, parser(src).unwrap().program().unwrap())
                .unwrap();
        }
        assert_eq!(g.code.len(), 4);
        assert_eq!(g.code[2].args, [1]);
        assert_eq!(g.code[3].args, [1, 0]);
        assert_eq!(p.scopes[0].trace, [2]);
        assert_eq!(p.scopes[1].trace, [3]);
        assert_eq!(p.scopes[2].trace, [2, 3]);
        assert!(parser("reveal r to a;").unwrap().program().is_err());
    }
}
