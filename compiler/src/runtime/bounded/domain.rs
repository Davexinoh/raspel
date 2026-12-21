//! Exact enumeration of the current policy domain. Only mandatory
//! comparisons can bound an integer. All predicates are evaluated again.
use super::Mask;
use crate::{
    eval::{eval, Value},
    policy::Policy,
    Program, Result, Ty,
};

type Input = Vec<Value<'static>>;

fn choices(graph: &Program, policy: &Policy, field: usize) -> Result<Input> {
    match graph.code[field].ty {
        Ty::Bool => return Ok(vec![Value::Bool(false), Value::Bool(true)]),
        Ty::Text => return Err("bounded analysis requires Bool or bounded Int inputs".into()),
        Ty::Int => {}
    }
    let (mut lo, mut hi) = (i64::MIN as i128, i64::MAX as i128);
    let mut required = policy.assumptions.clone();
    let mut visited = vec![false; graph.code.len()];
    while let Some(root) = required.pop() {
        if std::mem::replace(&mut visited[root], true) {
            continue;
        }
        let op = &graph.code[root];
        if op.op == "&&" {
            required.extend_from_slice(&op.args);
            continue;
        }
        let [a, b] = op.args.as_slice() else { continue };
        let literal = if *a == field {
            *b
        } else if *b == field {
            *a
        } else {
            continue;
        };
        let Some(n) = graph.code[literal]
            .op
            .strip_prefix("const ")
            .and_then(|s| s.parse::<i128>().ok())
        else {
            continue;
        };
        match (op.op.as_str(), *a == field) {
            ("==", _) => {
                lo = lo.max(n);
                hi = hi.min(n);
            }
            (">=", true) | ("<=", false) => lo = lo.max(n),
            ("<=", true) | (">=", false) => hi = hi.min(n),
            (">", true) | ("<", false) => lo = lo.max(n + 1),
            ("<", true) | (">", false) => hi = hi.min(n - 1),
            _ => {}
        }
    }
    if lo > hi {
        return Err("empty bounded domain".into());
    }
    if hi - lo >= 64 {
        return Err("bounded Int needs explicit bounds spanning at most 64 values".into());
    }
    Ok((lo..=hi).map(|i| Value::Int(i as i64)).collect())
}

fn evaluate<'a>(
    graph: &'a Program,
    policy: &Policy,
    mut fields: impl Iterator<Item = Value<'static>>,
) -> Result<Option<Vec<Value<'a>>>> {
    let mut row = Vec::with_capacity(graph.code.len());
    for inst in &graph.code {
        let val = if inst.op.starts_with("input ") {
            fields.next().ok_or("bounded input mismatch")?
        } else {
            eval(inst, &row)?
        };
        row.push(val);
    }
    if fields.next().is_some() {
        return Err("bounded input mismatch".into());
    }
    Ok(policy
        .assumptions
        .iter()
        .all(|&id| row[id] == Value::Bool(true))
        .then_some(row))
}

pub(super) struct Domain<'a> {
    inputs: Vec<Input>,
    rows: Vec<Vec<Value<'a>>>,
}

impl<'a> Domain<'a> {
    pub fn new(graph: &'a Program, policy: &Policy) -> Result<Self> {
        if policy.inputs.is_empty() {
            return Err("bounded analysis requires policy inputs".into());
        }
        let mut tuples = vec![vec![]];
        for &field in &policy.inputs {
            let values = choices(graph, policy, field)?;
            if tuples.len() * values.len() > 64 {
                return Err(
                    "bounded analysis supports at most 64 input tuples before filtering".into(),
                );
            }
            tuples = tuples
                .into_iter()
                .flat_map(|prefix| {
                    values.iter().map(move |v| {
                        let mut t = prefix.clone();
                        t.push(*v);
                        t
                    })
                })
                .collect();
        }
        let mut inputs = vec![];
        let mut rows = vec![];
        for fields in tuples {
            if let Some(row) = evaluate(graph, policy, fields.iter().copied())? {
                inputs.push(fields);
                rows.push(row);
            }
        }
        if inputs.is_empty() {
            return Err("empty bounded domain".into());
        }
        Ok(Self { inputs, rows })
    }

    pub fn all(&self) -> Mask {
        u64::MAX >> (64 - self.rows.len())
    }

    // Each mask contains precisely the states with one value of the tuple.
    // Row order determines the bit positions across processes and programs.
    pub fn partition(&self, cols: &[usize]) -> Vec<Mask> {
        let mut groups: Vec<(usize, Mask)> = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let bit = 1u64 << i;
            if let Some((_, mask)) = groups
                .iter_mut()
                .find(|(j, _)| cols.iter().all(|&r| row[r] == self.rows[*j][r]))
            {
                *mask |= bit;
            } else {
                groups.push((i, bit));
            }
        }
        groups.into_iter().map(|(_, mask)| mask).collect()
    }

    pub fn successors(&self, pair: &Program, contract: &Policy) -> Result<Vec<Mask>> {
        let mut edges = vec![];
        for x in &self.inputs {
            let mut image = 0;
            for (j, y) in self.inputs.iter().enumerate() {
                if evaluate(pair, contract, x.iter().chain(y).copied())?.is_some() {
                    image |= 1u64 << j;
                }
            }
            if image == 0 {
                return Err("transition is not total over the policy domain".into());
            }
            edges.push(image);
        }
        Ok(edges)
    }
}
