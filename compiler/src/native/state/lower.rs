//! Public U64 lowering. r6 is the immutable loader base. r1..r5 hold
//! expression temporaries. r0 is scratch or the return value. r7..r9
//! can keep locals across helper calls. Branch offsets are linked last.
use super::{
    ast::{Cond, Contract, Dest, Expr, Stmt},
    bounded, short, wide, Code, Result,
};

const FAIL: &str = "reject";
const DATA: i16 = 96;
const BASE: u8 = 6;
const FP: u8 = 10;
const LD: u8 = 0x79;
const ST: u8 = 0x7b;
const EQ: u8 = 0x15;
const NE: u8 = 0x55;
const GT: u8 = 0x25;
const GE: u8 = 0x35;
const LT: u8 = 0xa5;
const LE: u8 = 0xb5;
const REG: u8 = 8;

fn entry(c: &mut Code, contract: &Contract) -> Result<i16> {
    if contract.fields.is_empty() || contract.fields.len() > 1024 || contract.inputs.len() > 128 {
        return Err("state requires 1..1024 account words and at most 128 input words".into());
    }
    // One aligned Solana account. Data is followed by 10 KiB of growth
    // space and the rent epoch. Never address the tail before checking size.
    let size = (contract.fields.len() * 8) as i16;
    let payload = (contract.inputs.len() * 8) as i16;
    let input = DATA + size + 10240 + 8 + 8;
    c.mov(BASE, 1);
    for (load, off, expected) in [
        (LD, 0, 1),
        (0x71, 10, 1),
        (LD, 88, size),
        (LD, input - 8, payload),
    ] {
        c.emit(load, 2, BASE, off, 0);
        c.jump(NE, 2, 0, i32::from(expected), FAIL);
    }
    if contract.signer {
        c.emit(0x71, 2, BASE, 9, 0);
        c.jump(NE, 2, 0, 1, FAIL);
    }
    // Compare the complete account owner with the loader's program ID.
    for i in [0, 8, 16, 24] {
        c.emit(LD, 2, BASE, 48 + i, 0);
        c.emit(LD, 3, BASE, input + payload + i, 0);
        c.jump(NE | REG, 2, 3, 0, FAIL);
    }
    Ok(input)
}

#[derive(Clone, Copy)]
struct Range(u64, u64);
const ANY: Range = Range(0, u64::MAX);
impl Range {
    fn narrow(&mut self, cmp: &str, k: u64, truth: bool) {
        match (cmp, truth) {
            ("<", true) | (">=", false) => self.1 = self.1.min(k.saturating_sub(1)),
            ("<=", true) | (">", false) => self.1 = self.1.min(k),
            (">", true) | ("<=", false) => self.0 = self.0.max(k.saturating_add(1)),
            (">=", true) | ("<", false) => self.0 = self.0.max(k),
            ("==", true) | ("!=", false) => *self = Range(k, k),
            ("!=", true) | ("==", false) if k == 0 => self.0 = self.0.max(1),
            _ => {}
        }
        if self.0 > self.1 {
            *self = ANY;
        }
    }
}

// Try decimal factors for fixed-point denominators. Bounds on the inner
// product and combined quotient establish all U64 operations including bias.
fn split(x: u64, y: u64, d: u64, up: bool) -> Option<(i32, i32)> {
    let mut s = d;
    let mut t = 1u64;
    loop {
        if s <= i32::MAX as u64 && t <= i32::MAX as u64 {
            let bias = if up { s - 1 } else { 0 };
            let tail = x.min(s - 1) as u128 * y as u128 + bias as u128;
            let combined = (x as u128 * y as u128 + bias as u128) / s as u128
                + u128::from(if up { t - 1 } else { 0 });
            if tail <= u64::MAX as u128 && combined <= u64::MAX as u128 {
                return Some((s as i32, t as i32));
            }
        }
        if !s.is_multiple_of(10) || t > i32::MAX as u64 {
            return None;
        }
        s /= 10;
        t *= 10;
    }
}

struct Builder {
    c: Code,
    input: i16,
    local: usize,
    input_index: usize,
    stack: usize,
    ranges: Vec<Range>,
    helpers: bool,
    call_regions: Vec<(usize, usize)>,
    pinned: Option<usize>,
    // Relations only involve immutable inputs, never mutable slots.
    ratios: Vec<(usize, usize)>,
}

impl Builder {
    fn index(&self, d: Dest) -> usize {
        match d {
            Dest::Local(i) => i,
            Dest::Field(i) => self.local + i,
        }
    }

    fn slot(&self, e: &Expr) -> Option<usize> {
        match e {
            Expr::Input(i) => Some(self.input_index + i),
            Expr::Read(d) => Some(self.index(*d)),
            _ => None,
        }
    }

    fn fact(&mut self, cond: &Cond, truth: bool) {
        if let (Some(x), Some(y)) = (self.slot(&cond.0), self.slot(&cond.2)) {
            let (lo, hi) = match (cond.1.as_str(), truth) {
                ("<" | "<=", true) | (">" | ">=", false) => (x, y),
                (">" | ">=", true) | ("<" | "<=", false) => (y, x),
                _ => return,
            };
            let top = self.ranges[hi].1;
            self.ranges[lo].narrow("<=", top, true);
            let bottom = self.ranges[lo].0;
            self.ranges[hi].narrow(">=", bottom, true);
        }
        if let Expr::Literal(k) = cond.2 {
            let index = match cond.0 {
                Expr::Input(i) => self.input_index + i,
                Expr::Read(d) => self.index(d),
                _ => return,
            };
            self.ranges[index].narrow(&cond.1, k, truth);
        }
    }

    fn save(&mut self, r: u8) -> Result<()> {
        if self.stack >= 512 {
            return Err("state expression exceeds one stack frame".into());
        }
        self.stack += 1;
        self.c.emit(ST, FP, r, -8 * (self.stack as i16), 0);
        Ok(())
    }
    fn restore(&mut self, r: u8) {
        self.c.emit(LD, r, FP, -8 * (self.stack as i16), 0);
        self.stack -= 1;
    }

    // Let d = s*t and x = qs+r. Round x*y/d by first rounding r*y/s,
    // adding q*y, then dividing by t. Floor and ceiling both compose.
    fn ratio(&mut self, op: &str, args: &[Expr]) -> Result<Range> {
        // A successful checked sum is at least each summand. Pure
        // arguments may exchange order because all faults reject atomically.
        let sum = op == "muldiv"
            && matches!(&args[2], Expr::Call(op,terms) if op=="+" && terms.contains(&args[1]));
        let a = self.expr(&args[usize::from(sum)], 1)?;
        let b = self.expr(&args[usize::from(!sum)], 2)?;
        if op == "pow_scaled" {
            self.c.call(op);
            self.helpers = true;
            self.c.jump(NE, 1, 0, 0, FAIL);
            self.c.mov(1, 0);
            return Ok(Range(0, 1_000_000_000_000_000_000));
        }
        let up = op == "muldiv_up";
        let bound = |den: u64| {
            let prod = a.1 as u128 * b.1 as u128;
            let max = (prod + if up { den as u128 - 1 } else { 0 }) / den as u128;
            Range(0, max.min(u64::MAX as u128) as u64)
        };
        if let Expr::Literal(d) = args[2] {
            if d != 0 && op != "muldiv_strict" {
                let (x, y) = if a.1 >= b.1 { (1, 2) } else { (2, 1) };
                if let Some((s, t)) = split(a.1.max(b.1), a.1.min(b.1), d, up) {
                    let c = &mut self.c;
                    c.mov(3, x);
                    c.emit(0x37, 3, 0, 0, s);
                    c.emit(0x97, x, 0, 0, s);
                    c.emit(0x2f, x, y, 0, 0);
                    if up {
                        c.emit(0x07, x, 0, 0, s - 1);
                    }
                    c.emit(0x37, x, 0, 0, s);
                    c.emit(0x2f, 3, y, 0, 0);
                    c.emit(0x0f, x, 3, 0, 0);
                    if t > 1 {
                        if up {
                            c.emit(0x07, x, 0, 0, t - 1);
                        }
                        c.emit(0x37, x, 0, 0, t);
                    }
                    c.mov(1, x);
                    return Ok(bound(d));
                }
            }
        }
        let d = self.expr(&args[2], 3)?;
        if let (Expr::Input(x), Expr::Input(y)) = (&args[0], &args[2]) {
            if op == "muldiv" && d.0 > 0 && self.ratios.contains(&(*x, *y)) {
                self.helpers = true;
                self.c.call("bounded_ratio");
                self.c.mov(1, 0);
                return Ok(Range(0, b.1));
            }
        }
        if sum && d.0 > 0 {
            self.helpers = true;
            self.c.call("unit_muldiv");
            self.c.mov(1, 0);
            return Ok(Range(0, b.1));
        }
        self.c.call(&format!("big_{op}"));
        self.helpers = true;
        self.c.jump(NE, 1, 0, 0, FAIL);
        self.c.mov(1, 0);
        Ok(bound(d.0.max(1)))
    }

    fn expr(&mut self, e: &Expr, r: u8) -> Result<Range> {
        match e {
            Expr::Literal(n) => {
                self.c.imm(r, *n);
                Ok(Range(*n, *n))
            }
            Expr::Input(i) => {
                self.c.emit(LD, r, BASE, self.input + 8 * (*i as i16), 0);
                Ok(self.ranges[self.input_index + i])
            }
            Expr::Read(d) => {
                let (base, offset) = location(*d);
                self.c.emit(LD, r, base, offset, 0);
                Ok(self.ranges[self.index(*d)])
            }
            Expr::Call(op, args) => {
                let builtin = matches!(
                    op.as_str(),
                    "muldiv" | "muldiv_strict" | "muldiv_up" | "pow_scaled"
                );
                if r > 1 && (builtin || r == 5) {
                    for i in 1..r {
                        self.save(i)?;
                    }
                    let range = self.expr(e, 1)?;
                    self.c.mov(r, 1);
                    for i in (1..r).rev() {
                        self.restore(i);
                    }
                    return Ok(range);
                }
                if builtin {
                    return self.ratio(op, args);
                }
                let swap = matches!(op.as_str(), "+" | "*") && matches!(args[0], Expr::Literal(_));
                let a = self.expr(&args[usize::from(swap)], r)?;
                let (mode, src, k, b) = self.operand(&args[usize::from(!swap)], r + 1)?;
                let c = &mut self.c;
                let range = match op.as_str() {
                    "+" => {
                        c.emit(0x07 | mode, r, src, 0, k);
                        if a.1.checked_add(b.1).is_none() {
                            c.jump(LT | mode, r, src, k, FAIL);
                        }
                        Range(a.0.saturating_add(b.0), a.1.saturating_add(b.1))
                    }
                    "-" => {
                        if a.0 < b.1 {
                            c.jump(LT | mode, r, src, k, FAIL);
                        }
                        c.emit(0x17 | mode, r, src, 0, k);
                        Range(a.0.saturating_sub(b.1), a.1.saturating_sub(b.0))
                    }
                    "*" => {
                        if a.1.checked_mul(b.1).is_none() {
                            if b.0 == b.1 {
                                let limit = u64::MAX / b.0;
                                if short(limit) {
                                    c.jump(GT, r, 0, limit as i32, FAIL);
                                } else {
                                    c.imm(0, limit);
                                    c.jump(GT | REG, r, 0, 0, FAIL);
                                }
                            } else {
                                let ok = c.fresh();
                                if b.0 == 0 {
                                    c.jump(EQ, src, 0, 0, &ok);
                                }
                                c.imm(0, u64::MAX);
                                c.emit(0x3f, 0, src, 0, 0);
                                c.jump(GT | REG, r, 0, 0, FAIL);
                                c.label(&ok);
                            }
                        }
                        c.emit(0x27 | mode, r, src, 0, k);
                        Range(a.0.saturating_mul(b.0), a.1.saturating_mul(b.1))
                    }
                    "/" | "%" => {
                        // Never emit an immediate zero divisor, even in dead code.
                        if mode == 0 && k == 0 {
                            c.jump(0x05, 0, 0, 0, FAIL);
                            return Ok(ANY);
                        }
                        if b.0 == 0 {
                            c.jump(EQ, src, 0, 0, FAIL);
                        }
                        if op == "/" {
                            c.emit(0x37 | mode, r, src, 0, k);
                            Range(a.0 / b.1.max(1), a.1 / b.0.max(1))
                        } else {
                            c.emit(0x97 | mode, r, src, 0, k);
                            Range(0, a.1.min(b.1.saturating_sub(1)))
                        }
                    }
                    _ => return Err("unsupported checked operator".into()),
                };
                Ok(range)
            }
        }
    }

    fn operand(&mut self, e: &Expr, r: u8) -> Result<(u8, u8, i32, Range)> {
        if let Expr::Literal(k) = e {
            if short(*k) {
                return Ok((0, 0, *k as i32, Range(*k, *k)));
            }
        }
        Ok((REG, r, 0, self.expr(e, r)?))
    }

    fn unless(&mut self, test: &Cond, target: &str) -> Result<()> {
        // Skip only a comparison of already-evaluated words. Expressions
        // with possible faults must always execute, even if their range
        // on success makes the branch redundant.
        if let (Some(i), Expr::Literal(k)) = (self.slot(&test.0), &test.2) {
            let Range(lo, hi) = self.ranges[i];
            if match test.1.as_str() {
                ">" => lo > *k,
                ">=" => lo >= *k,
                "<" => hi < *k,
                "<=" => hi <= *k,
                "==" => lo == *k && hi == *k,
                "!=" => hi < *k || lo > *k,
                _ => false,
            } {
                return Ok(());
            }
        }
        // Keep immutable operands of successive guards in distinct
        // scratch registers when possible, including argument registers.
        let home = |i: usize| [1, 5, 3, 4, 0][i % 5];
        let pair = matches!((&test.0, &test.2), (Expr::Input(_), Expr::Input(_)));
        let lhs = if matches!(test.0,Expr::Input(i) if self.pinned==Some(i)) {
            9
        } else if matches!(test.0, Expr::Input(_)) && (pair || matches!(test.2, Expr::Literal(_))) {
            let Expr::Input(i) = test.0 else {
                unreachable!()
            };
            let r = if pair && home(i) == 5 { 1 } else { home(i) };
            self.expr(&test.0, r)?;
            r
        } else {
            self.expr(&test.0, 1)?;
            1
        };
        let rhs = match test.2 {
            Expr::Input(i) if pair && home(i) != lhs => home(i),
            _ => 2,
        };
        let (mode, src, k, _) = self.operand(&test.2, rhs)?;
        let op = match test.1.as_str() {
            "==" => NE,
            "!=" => EQ,
            ">" => LE,
            ">=" => LT,
            "<" => GE,
            "<=" => GT,
            _ => return Err("invalid comparison".into()),
        };
        self.c.jump(op | mode, lhs, src, k, target);
        Ok(())
    }

    // Recognize explicit policies for overflow, never a bare checked sum.
    // x > MAX-y iff the machine sum wraps. On that edge x-(MAX-y)-1
    // is exactly the wrapped sum. Both branches must write the same slot.
    fn conditional_sum(&mut self, test: &Cond, yes: &[Stmt], no: &[Stmt]) -> Result<bool> {
        let (
            Cond(x, cmp, Expr::Call(sub, args)),
            [Stmt::Set(dst, over)],
            [Stmt::Set(other, Expr::Call(add, sum))],
        ) = (test, yes, no)
        else {
            return Ok(false);
        };
        if cmp != ">"
            || dst != other
            || sub != "-"
            || args[0] != Expr::Literal(u64::MAX)
            || add != "+"
            || sum[0] != *x
            || sum[1] != args[1]
        {
            return Ok(false);
        }
        let sat = matches!(over, Expr::Literal(u64::MAX));
        if !sat {
            let Expr::Call(one, last) = over else {
                return Ok(false);
            };
            let Expr::Call(minus, first) = &last[0] else {
                return Ok(false);
            };
            if one != "-"
                || last[1] != Expr::Literal(1)
                || minus != "-"
                || first[0] != *x
                || first[1] != test.2
            {
                return Ok(false);
            }
        }
        self.expr(x, 1)?;
        let (mode, src, k, _) = self.operand(&args[1], 2)?;
        self.c.emit(0x07 | mode, 1, src, 0, k);
        if sat {
            let done = self.c.fresh();
            self.c.jump(GE | mode, 1, src, k, &done);
            self.c.imm(1, u64::MAX);
            self.c.label(&done);
        }
        let (base, off) = location(*dst);
        self.c.emit(ST, base, 1, off, 0);
        let idx = self.index(*dst);
        self.ranges[idx] = ANY;
        Ok(true)
    }

    // In "if x < y { z = y - x; }", the comparison proves safety and
    // the loaded operands already hold the two values we need.
    fn conditional_difference(&mut self, test: &Cond, yes: &[Stmt], no: &[Stmt]) -> Result<bool> {
        let [Stmt::Set(dst, Expr::Call(op, args))] = yes else {
            return Ok(false);
        };
        if !no.is_empty()
            || !matches!(test.1.as_str(), "<" | "<=")
            || op != "-"
            || args[0] != test.2
            || args[1] != test.0
        {
            return Ok(false);
        }
        let a = self.expr(&test.2, 1)?;
        let (mode, src, k, b) = self.operand(&test.0, 2)?;
        let done = self.c.fresh();
        self.c
            .jump(if test.1 == "<" { LE } else { LT } | mode, 1, src, k, &done);
        self.c.emit(0x17 | mode, 1, src, 0, k);
        let (base, off) = location(*dst);
        self.c.emit(ST, base, 1, off, 0);
        self.c.label(&done);
        let idx = self.index(*dst);
        let old = self.ranges[idx];
        self.ranges[idx] = Range(0, old.1.max(a.1.saturating_sub(b.0)));
        Ok(true)
    }

    // Two adjacent floor ratios with the same proven unit fraction.
    // Materialize and normalize x/d once. A second numerator d-z under
    // z <= d already fits [0,d] and can skip the whole-part division.
    fn pair(&mut self, stmts: &[Stmt]) -> Result<bool> {
        let [Stmt::Set(first, Expr::Call(op, a)), Stmt::Set(second, Expr::Call(op2, b)), ..] =
            stmts
        else {
            return Ok(false);
        };
        if op != "muldiv" || op2 != op || a[0] != b[0] || a[2] != b[2] {
            return Ok(false);
        }
        let (Expr::Input(x), Expr::Input(_), Expr::Input(d)) = (&a[0], &a[1], &a[2]) else {
            return Ok(false);
        };
        if self.ranges[self.input_index + d].0 == 0 || !self.ratios.contains(&(*x, *d)) {
            return Ok(false);
        }
        let complement = match &b[1] {
            Expr::Input(_) => false,
            Expr::Call(minus, parts)
                if minus == "-"
                    && parts[0] == a[2]
                    && matches!(parts[1],Expr::Input(z) if self.ratios.contains(&(z,*d))) =>
            {
                true
            }
            _ => return Ok(false),
        };
        self.helpers = true;
        self.expr(&a[0], 1)?;
        self.expr(&a[1], 2)?;
        self.expr(&a[2], 3)?;
        if let Expr::Call(_, parts) = &b[1] {
            self.expr(&parts[1], 4)?;
            self.c.mov(8, 3);
            self.c.emit(0x1f, 8, 4, 0, 0);
        } else {
            self.expr(&b[1], 8)?;
        }
        let (f, fo) = location(*first);
        let (s, so) = location(*second);
        let c = &mut self.c;
        let large = c.fresh();
        let done = c.fresh();
        c.imm(5, 1 << 42);
        c.jump(GE | REG, 3, 5, 0, &large);
        // Both helpers preserve the denominator in r3. The VM preserves
        // r7 (the multiplier) and r8 (the next input) across local calls.
        c.mov(7, 1);
        c.call("small_ratio");
        c.emit(ST, f, 0, fo, 0);
        if complement {
            let nonzero = c.fresh();
            c.jump(NE, 8, 0, 0, &nonzero);
            c.emit(ST, s, 8, so, 0);
            c.jump(0x05, 0, 0, 0, &done);
            c.label(&nonzero);
        }
        c.mov(1, 7);
        c.mov(2, 8);
        if complement {
            c.imm(0, 0);
            c.call("ratio_tail");
        } else {
            c.call("small_ratio");
        }
        c.jump(0x05, 0, 0, 0, &format!("{done}_store"));
        c.label(&large);
        c.imm(5, u64::MAX);
        c.emit(0x3f, 5, 3, 0, 0);
        c.emit(0x2f, 1, 5, 0, 0);
        c.emit(0x2f, 3, 5, 0, 0);
        c.mov(7, 1);
        c.call("normalized");
        c.emit(ST, f, 0, fo, 0);
        c.mov(1, 7);
        c.mov(2, 8);
        c.call("normalized");
        c.label(&format!("{done}_store"));
        c.emit(ST, s, 0, so, 0);
        c.label(&done);
        for dst in [*first, *second] {
            let idx = self.index(dst);
            self.ranges[idx] = ANY;
        }
        Ok(true)
    }
    fn block(&mut self, body: &[Stmt], continuation: &str, root: bool) -> Result<()> {
        // Defer preserving the input pointer through tail dispatch.
        // Outside a call region we can use r1 as the base throughout.
        let start = self.c.text.len() / 8;
        let dispatch=root && body.split_last().is_some_and(|(last,init)| {
            matches!(last,Stmt::If(Cond(Expr::Input(i),_,Expr::Literal(n)),_,_) if self.pinned==Some(*i) && short(*n))
                && init.iter().all(|s|matches!(s,Stmt::Set(Dest::Field(_),Expr::Literal(n)) if short(*n)))
        });
        let mark = self.ratios.len();
        let mut consumed = 0;
        for (i, s) in body.iter().enumerate() {
            if i < consumed {
                continue;
            }
            if self.pair(&body[i..])? {
                consumed = i + 2;
                continue;
            }
            match s {
                Stmt::Set(dest, e) => {
                    let (base, off) = location(*dest);
                    let range = if let Expr::Literal(v) = e {
                        if short(*v) {
                            self.c.emit(0x7a, base, 0, off, *v as i32);
                        } else {
                            self.c.imm(1, *v);
                            self.c.emit(ST, base, 1, off, 0);
                        }
                        Range(*v, *v)
                    } else {
                        let result = self.expr(e, 1)?;
                        self.c.emit(ST, base, 1, off, 0);
                        result
                    };
                    let id = self.index(*dest);
                    self.ranges[id] = range;
                }
                Stmt::Require(test) => {
                    self.unless(test, FAIL)?;
                    self.fact(test, true);
                    if let (Expr::Input(a), Expr::Input(d)) = (&test.0, &test.2) {
                        if matches!(test.1.as_str(), "<=" | "<") {
                            self.ratios.push((*a, *d));
                        }
                    }
                }
                Stmt::If(test, yes, no) => {
                    if self.conditional_sum(test, yes, no)?
                        || self.conditional_difference(test, yes, no)?
                    {
                        continue;
                    }
                    let end = self.c.fresh();
                    let other = self.c.fresh();
                    let tail = i + 1 == body.len();
                    let join = if tail { continuation } else { &end };
                    self.unless(test, if no.is_empty() { join } else { &other })?;
                    let before = self.ranges.clone();
                    self.fact(test, true);
                    self.block(yes, join, dispatch)?;
                    let after = std::mem::replace(&mut self.ranges, before);
                    self.fact(test, false);
                    if !no.is_empty() {
                        if join == "accept" {
                            self.c.imm(0, 0);
                            self.c.emit(0x95, 0, 0, 0, 0);
                        } else {
                            self.c.jump(0x05, 0, 0, 0, join);
                        }
                        self.c.label(&other);
                        self.block(no, join, dispatch)?;
                    }
                    if !tail {
                        self.c.label(&end);
                    }
                    for (a, b) in self.ranges.iter_mut().zip(after) {
                        a.0 = a.0.min(b.0);
                        a.1 = a.1.max(b.1);
                    }
                }
            }
        }
        if root
            && !dispatch
            && self.c.text[start * 8..]
                .chunks_exact(8)
                .any(|i| i[0] == 0x85)
        {
            self.call_regions.push((start, self.c.text.len() / 8));
        }
        self.ratios.truncate(mark);
        Ok(())
    }
}

fn location(d: Dest) -> (u8, i16) {
    match d {
        Dest::Local(i) => (FP, -8 * (i as i16 + 1)),
        Dest::Field(i) => (BASE, DATA + 8 * i as i16),
    }
}

pub(super) fn generate(contract: &Contract) -> Result<Vec<u8>> {
    if contract.locals > 512 {
        return Err("too many state locals".into());
    }
    let mut c = Code::default();
    let input = entry(&mut c, contract)?;
    let input_index = contract.locals + contract.fields.len();
    let mut frequency = vec![0usize; contract.inputs.len()];
    fn count(ss: &[Stmt], frequency: &mut [usize]) {
        for s in ss {
            if let Stmt::If(cond, left, right) = s {
                if let Expr::Input(i) = cond.0 {
                    frequency[i] += 1;
                }
                count(left, frequency);
                count(right, frequency);
            }
        }
    }
    count(&contract.body, &mut frequency);
    let pinned = frequency
        .iter()
        .enumerate()
        .max_by_key(|(_, n)| **n)
        .filter(|(_, n)| **n >= 4)
        .map(|(i, _)| i);
    if let Some(i) = pinned {
        c.emit(LD, 9, BASE, input + 8 * i as i16, 0);
    }
    let mut b = Builder {
        pinned,
        ratios: Vec::new(),
        c,
        input,
        local: contract.locals,
        input_index,
        stack: contract.locals,
        helpers: false,
        call_regions: Vec::new(),
        ranges: vec![ANY; input_index + contract.inputs.len()],
    };
    b.block(&contract.body, "accept", true)?;
    let mut c = b.c;
    c.label("accept");
    c.imm(0, 0);
    c.emit(0x95, 0, 0, 0, 0);
    c.label(FAIL);
    c.imm(0, 1);
    c.emit(0x95, 0, 0, 0, 0);
    super::opt::compact(&mut c, &b.call_regions);
    if b.helpers {
        if c.fixups
            .iter()
            .any(|(_, name)| matches!(name.as_str(), "bounded_ratio" | "small_ratio"))
        {
            bounded::ratio(&mut c);
        }
        wide::helpers(&mut c)?;
    }
    c.finish()
}
