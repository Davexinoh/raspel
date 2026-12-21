//! Successful-path facts for public U64 state. A bound is never permission
//! to skip evaluating a potentially failing subexpression.
use super::ast::{Cond, Contract, Dest, Expr, Stmt};

#[derive(Clone, Copy)]
pub(super) struct Range(pub u64, pub u64);
pub(super) const ANY: Range = Range(0, u64::MAX);

impl Range {
    pub fn join(self, other: Self) -> Self {
        Self(self.0.min(other.0), self.1.max(other.1))
    }
    fn intersect(self, other: Self) -> Self {
        let r = Self(self.0.max(other.0), self.1.min(other.1));
        if r.0 <= r.1 {
            r
        } else {
            ANY
        }
    }
    pub fn single(self) -> Option<u64> {
        (self.0 == self.1).then_some(self.0)
    }
}

#[derive(Clone)]
pub(super) struct Facts {
    slots: Vec<Range>,
    locals: usize,
    inputs: usize,
}

impl Facts {
    pub fn new(c: &Contract) -> Self {
        let inputs = c.fields.len() + c.locals;
        Self {
            slots: vec![ANY; inputs + c.inputs.len()],
            locals: c.fields.len(),
            inputs,
        }
    }
    fn key(&self, d: Dest) -> usize {
        match d {
            Dest::Field(i) => i,
            Dest::Local(i) => self.locals + i,
        }
    }
    pub fn set(&mut self, d: Dest, v: Range) {
        let i = self.key(d);
        self.slots[i] = v;
    }
    fn index(&self, e: &Expr) -> Option<usize> {
        match e {
            Expr::Input(i) => Some(self.inputs + i),
            Expr::Read(d) => Some(self.key(*d)),
            _ => None,
        }
    }
    pub fn get(&self, e: &Expr) -> Option<Range> {
        match e {
            Expr::Literal(n) => Some(Range(*n, *n)),
            _ => self.index(e).map(|i| self.slots[i]),
        }
    }
    pub fn known(&self, Cond(a, op, b): &Cond) -> Option<bool> {
        let (x, y) = (self.get(a)?, self.get(b)?);
        match op.as_str() {
            "==" | "!=" if x.1 < y.0 || y.1 < x.0 => Some(op == "!="),
            "==" | "!=" if x.single().is_some() && x.single() == y.single() => Some(op == "=="),
            "<" | ">=" if x.1 < y.0 || x.0 >= y.1 => Some((op == "<") == (x.1 < y.0)),
            ">" | "<=" if x.0 > y.1 || x.1 <= y.0 => Some((op == ">") == (x.0 > y.1)),
            _ => None,
        }
    }
    fn limit(&mut self, e: &Expr, r: Range) {
        if let Some(i) = self.index(e) {
            self.slots[i] = self.slots[i].intersect(r);
        }
    }
    pub fn assume(&mut self, Cond(a, op, b): &Cond, truth: bool) {
        let (Some(x), Some(y)) = (self.get(a), self.get(b)) else {
            return;
        };
        let (lo, hi, l, h, delta) = match (op.as_str(), truth) {
            ("==", true) | ("!=", false) => {
                self.limit(a, y);
                self.limit(b, x);
                return;
            }
            ("==", false) | ("!=", true) => {
                if y.1 == 0 {
                    self.limit(a, Range(1, u64::MAX));
                }
                if x.1 == 0 {
                    self.limit(b, Range(1, u64::MAX));
                }
                return;
            }
            ("<", true) | (">=", false) => (a, b, x, y, 1),
            ("<=", true) | (">", false) => (a, b, x, y, 0),
            (">", true) | ("<=", false) => (b, a, y, x, 1),
            (">=", true) | ("<", false) => (b, a, y, x, 0),
            _ => return,
        };
        self.limit(lo, Range(0, h.1.saturating_sub(delta)));
        self.limit(hi, Range(l.0.saturating_add(delta), u64::MAX));
    }
    pub fn merge(&mut self, other: &Self) {
        for (x, y) in self.slots.iter_mut().zip(&other.slots) {
            *x = x.join(*y);
        }
    }
}

// Plan with *all* lexical bindings resident. Spilling any subset only
// decreases the distance to surviving locals. DUP1..DUP16 and SWAP1..SWAP16
// reach the same slots when replacing a local with a newly pushed value.
pub(super) fn spills(c: &Contract) -> Vec<bool> {
    struct Plan {
        spill: Vec<bool>,
        active: Vec<usize>,
    }
    impl Plan {
        fn access(&mut self, i: usize, extra: usize) {
            let index = self.active.iter().rposition(|v| *v == i).unwrap();
            if self.active.len() - index + extra > 16 {
                self.spill[i] = true;
            }
        }
        fn expr(&mut self, e: &Expr, extra: usize) {
            match e {
                Expr::Read(Dest::Local(i)) => self.access(*i, extra),
                Expr::Call(op, arguments) => match (op.as_str(), arguments.as_slice()) {
                    ("pow_scaled", [a, b]) => {
                        self.expr(a, extra);
                        self.expr(b, extra + 1);
                    }
                    (_, [a, b]) => {
                        self.expr(b, extra);
                        self.expr(a, extra + 1);
                    }
                    (_, [a, b, d]) => {
                        self.expr(d, extra);
                        self.expr(a, extra + 1);
                        self.expr(b, extra + 2);
                    }
                    _ => unreachable!(),
                },
                _ => {}
            }
        }
        fn block(&mut self, body: &[Stmt]) {
            let mark = self.active.len();
            for s in body {
                match s {
                    Stmt::Set(d, e) => {
                        self.expr(e, 0);
                        if let Dest::Local(i) = d {
                            if self.active.contains(i) {
                                self.access(*i, 0);
                            } else {
                                self.active.push(*i);
                            }
                        }
                    }
                    Stmt::If(cond, ..) | Stmt::Require(cond) => {
                        self.expr(&cond.2, 0);
                        self.expr(&cond.0, 1);
                        if let Stmt::If(_, yes, no) = s {
                            self.block(yes);
                            self.block(no);
                        }
                    }
                }
            }
            self.active.truncate(mark);
        }
    }
    let mut plan = Plan {
        spill: vec![false; c.locals],
        active: vec![],
    };
    plan.block(&c.body);
    plan.spill
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::state::ast::parse;

    #[test]
    fn assumptions_enclose_every_surviving_pair() {
        let edges = [0, 1, 2, 31, 1 << 63, u64::MAX - 1, u64::MAX];
        let mut intervals = vec![];
        for lo in edges {
            for hi in edges {
                if lo <= hi {
                    intervals.push(Range(lo, hi));
                }
            }
        }
        let c=parse("public input a: U64; public input b: U64; public account out mut owned signer { x: U64; } out.x = a;").unwrap();
        for &x in &intervals {
            for &y in &intervals {
                let mut facts = Facts::new(&c);
                facts.slots[1] = x;
                facts.slots[2] = y;
                for op in ["<", "<=", ">", ">=", "==", "!="] {
                    let cond = Cond(Expr::Input(0), op.into(), Expr::Input(1));
                    for truth in [false, true] {
                        let mut arm = facts.clone();
                        arm.assume(&cond, truth);
                        for a in edges.into_iter().filter(|a| (x.0..=x.1).contains(a)) {
                            for b in edges.into_iter().filter(|b| (y.0..=y.1).contains(b)) {
                                let result = match op {
                                    "<" => a < b,
                                    "<=" => a <= b,
                                    ">" => a > b,
                                    ">=" => a >= b,
                                    "==" => a == b,
                                    _ => a != b,
                                };
                                if let Some(known) = facts.known(&cond) {
                                    assert_eq!(known, result);
                                }
                                if result == truth {
                                    for (v, r) in [(a, arm.slots[1]), (b, arm.slots[2])] {
                                        assert!((r.0..=r.1).contains(&v));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
