//! Trusted policy expressions may depend only on declared input registers.
use super::{parser, require, Block, Program, Reg, Result, Ty};

#[derive(Default)]
pub struct Scope {
    pub name: String,
    pub members: Vec<usize>,
    pub budget: u32,
    pub known: Vec<usize>,
    pub allowed: Vec<usize>,
    pub protected: Vec<(usize, usize)>, // (target register, policy line)
    pub trace: Vec<usize>,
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
}

pub fn parse(source: &str, program: &mut Program) -> Result<Policy> {
    let mut p = parser(source)?;
    let mut policy = Policy::default();
    let mut b = Block {
        code: std::mem::take(&mut program.code),
        ..Block::default()
    };
    let mut inputs = std::collections::HashMap::new();
    for (id, i) in b.code.iter().enumerate() {
        if let Some(name) = i.op.strip_prefix("input ") {
            inputs.insert(name.to_string(), Reg { id, ty: i.ty });
        }
    }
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
                let r = match inputs.remove(&name.text) {
                    Some(r) => {
                        require(&name, r.ty, ty)?;
                        r
                    }
                    None => b.emit(op.line, ty, &format!("input {}", name.text), vec![]),
                };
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
    if let Some(input) = inputs.keys().min() {
        return Err(format!(
            "program input '{input}' missing from trusted policy"
        ));
    }
    for e in &program.releases {
        let i = policy
            .index(&e.receiver)
            .map_err(|s| format!("release line {}: {s}", e.line))?;
        if !policy.scopes[i].members.is_empty() {
            return Err(format!("line {}: cannot send to a coalition", e.line));
        }
        for (j, s) in policy.scopes.iter_mut().enumerate() {
            if j == i || s.members.contains(&i) {
                s.trace.push(e.reg)
            }
        }
    }
    for i in 0..policy.scopes.len() {
        for m in policy.scopes[i].members.clone() {
            let known = policy.scopes[m].known.clone();
            policy.scopes[i].known.extend(known);
        }
    }
    program.code = b.code;
    Ok(policy)
}
