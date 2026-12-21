//! EVM runtime for a single public account. Storage slots 0..fields mirror
//! memory words 0..fields. The constructor owns the next slot (controller).
use super::ast::{Cond, Contract, Dest, Expr, Stmt};
use super::evm_facts::{spills, Facts, Range};
use crate::Result;

const LIMIT: usize = 24_576; // EIP-170
const TOO_LARGE: &str = "EVM state runtime exceeds the 24576-byte code limit";
const SCALE: u64 = 1_000_000_000_000_000_000;

const ADD: u8 = 0x01;
const MUL: u8 = 0x02;
const SUB: u8 = 0x03;
const DIV: u8 = 0x04;
const MOD: u8 = 0x06;
const LT: u8 = 0x10;
const GT: u8 = 0x11;
const EQ: u8 = 0x14;
const ISZERO: u8 = 0x15;
const OR: u8 = 0x17;
const AND: u8 = 0x16;
const SHR: u8 = 0x1c;
const CALLER: u8 = 0x33;
const CALLVALUE: u8 = 0x34;
const CALLDATALOAD: u8 = 0x35;
const CALLDATASIZE: u8 = 0x36;
const RETURNDATASIZE: u8 = 0x3d;
const POP: u8 = 0x50;
const MLOAD: u8 = 0x51;
const MSTORE: u8 = 0x52;
const SLOAD: u8 = 0x54;
const SSTORE: u8 = 0x55;
const JUMP: u8 = 0x56;
const JUMPI: u8 = 0x57;
const JUMPDEST: u8 = 0x5b;
const PUSH1: u8 = 0x60;
const PUSH2: u8 = 0x61;
const DUP1: u8 = 0x80;
const DUP2: u8 = 0x81;
const DUP3: u8 = 0x82;
const SWAP1: u8 = 0x90;
const SWAP2: u8 = 0x91;
const RETURN: u8 = 0xf3;
const REVERT: u8 = 0xfd;

struct Emitter {
    code: Vec<u8>,
    fields: usize,
    facts: Facts,
    stack: Vec<usize>,
    spill: Vec<bool>,
    cached: usize,
    exits: Vec<usize>,
    reject: u8,
}

impl Emitter {
    fn push(&mut self, n: u64) {
        if n == 0 {
            // No external calls. The return data buffer remains empty.
            self.code.push(RETURNDATASIZE);
            return;
        }
        let skip = (n.leading_zeros() as usize / 8).min(7);
        self.code.push(PUSH1 + (7 - skip) as u8);
        self.code.extend_from_slice(&n.to_be_bytes()[skip..]);
    }

    fn offset(&mut self, dest: Dest) {
        let word = match dest {
            Dest::Field(i) => i,
            Dest::Local(i) => self.fields + i,
        };
        self.push((word * 32) as u64);
    }

    fn branch(&mut self, op: u8) -> usize {
        self.code.extend([PUSH2, 0, 0, op]);
        self.code.len() - 3
    }

    fn bind(&mut self, at: usize) -> Result<()> {
        let target = u16::try_from(self.code.len()).map_err(|_| TOO_LARGE)?;
        self.code[at..at + 2].copy_from_slice(&target.to_be_bytes());
        self.code.push(JUMPDEST);
        Ok(())
    }

    fn reject_if(&mut self) {
        self.code.extend([PUSH1, self.reject, JUMPI]);
    }

    fn check_word(&mut self) {
        // Subtraction underflow wraps to a high 256-bit value and fails here too.
        self.code.extend([DUP1, PUSH1, 64, SHR]);
        self.reject_if();
    }

    fn nonzero(&mut self) {
        self.code.extend([DUP1, ISZERO]);
        self.reject_if();
    }

    fn scaled_product(&mut self) {
        self.code.push(MUL);
        self.push(SCALE);
        self.code.extend([SWAP1, DIV]);
    }

    fn power(&mut self) -> Result<()> {
        // Stack (bottom first): base, exponent. Both are already U64.
        self.code.extend([DUP1, PUSH1, 16, SHR]);
        self.reject_if();
        self.push(SCALE);
        self.code.extend([DUP3, GT]);
        self.reject_if();

        // Invariant: base, exponent, accumulator. At most 16 iterations.
        // Each scaled product is <= SCALE and fits exactly before division.
        self.push(SCALE);
        let top = self.code.len();
        self.code.extend([JUMPDEST, DUP2, ISZERO]);
        let done = self.branch(JUMPI);
        self.code.extend([DUP2, PUSH1, 1, AND, ISZERO]);
        let even = self.branch(JUMPI);
        self.code.push(DUP3);
        self.scaled_product();
        self.bind(even)?;
        self.code.extend([SWAP1, PUSH1, 1, SHR, SWAP1]);
        self.code.extend([SWAP2, DUP1]);
        self.scaled_product();
        self.code.push(SWAP2);
        self.push(top as u64);
        self.code.push(JUMP);
        self.bind(done)?;
        self.code.extend([SWAP2, POP, POP]);
        Ok(())
    }

    fn depth(&self, i: usize) -> Option<usize> {
        self.stack.iter().rev().position(|v| *v == i).map(|n| n + 1)
    }

    // Extra counts temporaries above the live locals. Every expression
    // consumes no caller words and returns one checked word.
    fn expr(&mut self, expr: &Expr, extra: usize) -> Result<Range> {
        if let Some(r) = self.facts.get(expr) {
            if let Some(n) = r.single() {
                if n <= 255 || matches!(expr, Expr::Literal(_)) {
                    self.push(n);
                    return Ok(r);
                }
            }
            match expr {
                Expr::Input(i) if *i < self.cached && self.stack.len() + extra + i < 16 => {
                    self.code.push(DUP1 + (self.stack.len() + extra + i) as u8);
                }
                Expr::Input(i) => {
                    self.push((i * 32) as u64);
                    self.code.push(CALLDATALOAD);
                }
                Expr::Read(Dest::Local(i)) if !self.spill[*i] => {
                    let depth = self.depth(*i).ok_or("missing EVM local")? + extra;
                    if depth > 16 {
                        return Err("EVM local exceeds DUP range".into());
                    }
                    self.code.push(DUP1 + (depth - 1) as u8);
                }
                Expr::Read(d) => {
                    self.offset(*d);
                    self.code.push(MLOAD);
                }
                _ => unreachable!(),
            }
            return Ok(r);
        }
        let Expr::Call(op, args) = expr else {
            unreachable!()
        };
        let range = match (op.as_str(), args.as_slice()) {
            ("pow_scaled", [base, exp]) => {
                self.expr(base, extra)?;
                self.expr(exp, extra + 1)?;
                self.power()?;
                Range(0, SCALE)
            }
            ("muldiv" | "muldiv_up" | "muldiv_strict", [a, b, d]) => {
                let den = self.expr(d, extra)?;
                if den.0 == 0 {
                    self.nonzero();
                }
                let x = self.expr(a, extra + 1)?;
                let y = self.expr(b, extra + 2)?;
                self.code.push(MUL);
                let up = op == "muldiv_up";
                if up {
                    self.code.extend([DUP2, ADD, PUSH1, 1, SWAP1, SUB]);
                } else if op == "muldiv_strict" {
                    if x.0 == 0 || y.0 == 0 {
                        self.nonzero();
                    }
                    self.code.extend([PUSH1, 1, SWAP1, SUB]);
                }
                self.code.push(DIV);
                // The biased numerator fits in 128 bits even at U64::MAX.
                let product = x.1 as u128 * y.1 as u128;
                let divisor = den.0.max(1) as u128;
                let max = if up {
                    product.div_ceil(divisor)
                } else {
                    product / divisor
                };
                if max > u64::MAX as u128 {
                    self.check_word();
                }
                Range(0, max.min(u64::MAX as u128) as u64)
            }
            ("/" | "%", [lhs, rhs]) => {
                let b = self.expr(rhs, extra)?;
                if b.0 == 0 {
                    self.nonzero();
                }
                let a = self.expr(lhs, extra + 1)?;
                if op == "/" {
                    self.code.push(DIV);
                    Range(a.0 / b.1.max(1), a.1 / b.0.max(1))
                } else {
                    self.code.push(MOD);
                    Range(0, a.1.min(b.1.saturating_sub(1)))
                }
            }
            ("+" | "-" | "*", [lhs, rhs]) => {
                let b = self.expr(rhs, extra)?;
                let a = self.expr(lhs, extra + 1)?;
                let (opcode, min, max, safe) = match op.as_str() {
                    "+" => (
                        ADD,
                        a.0.saturating_add(b.0),
                        a.1.saturating_add(b.1),
                        a.1.checked_add(b.1).is_some(),
                    ),
                    "-" => (
                        SUB,
                        a.0.saturating_sub(b.1),
                        a.1.saturating_sub(b.0),
                        a.0 >= b.1,
                    ),
                    _ => (
                        MUL,
                        a.0.saturating_mul(b.0),
                        a.1.saturating_mul(b.1),
                        a.1.checked_mul(b.1).is_some(),
                    ),
                };
                self.code.push(opcode);
                if !safe {
                    self.check_word();
                }
                Range(min, max)
            }
            _ => return Err(format!("unsupported EVM state operation: {op}")),
        };
        Ok(range)
    }

    fn failed(&mut self, Cond(lhs, cmp, rhs): &Cond) -> Result<()> {
        // For unsigned values x > 0 fails exactly at zero.
        if *rhs == Expr::Literal(0) && matches!(cmp.as_str(), ">" | "!=" | "==") {
            self.expr(lhs, 0)?;
            if cmp != "==" {
                self.code.push(ISZERO);
            }
            return Ok(());
        }
        self.expr(rhs, 0)?;
        self.expr(lhs, 1)?;
        match cmp.as_str() {
            "==" => self.code.extend([EQ, ISZERO]),
            "!=" => self.code.push(EQ),
            "<" => self.code.extend([LT, ISZERO]),
            ">" => self.code.extend([GT, ISZERO]),
            "<=" => self.code.push(GT),
            ">=" => self.code.push(LT),
            _ => return Err("unsupported EVM state comparison".into()),
        }
        Ok(())
    }

    fn block(&mut self, body: &[Stmt], tail: bool) -> Result<()> {
        let mark = self.stack.len();
        for (pos, s) in body.iter().enumerate() {
            let last = tail && pos + 1 == body.len();
            match s {
                Stmt::Set(d, value) => {
                    // Only skip a redundant write of an infallible leaf.
                    // A call that always returns zero may still reject.
                    if let Dest::Field(_) = d {
                        let old = self.facts.get(&Expr::Read(*d)).and_then(Range::single);
                        if old.is_some() && old == self.facts.get(value).and_then(Range::single) {
                            continue;
                        }
                    }
                    let range = self.expr(value, 0)?;
                    if let Dest::Local(i) = d {
                        if self.spill[*i] {
                            self.offset(*d);
                            self.code.push(MSTORE);
                        } else if let Some(depth) = self.depth(*i) {
                            if depth > 16 {
                                return Err("EVM local exceeds SWAP range".into());
                            }
                            self.code.extend([SWAP1 + (depth - 1) as u8, POP]);
                        } else {
                            self.stack.push(*i);
                        }
                    } else {
                        self.offset(*d);
                        self.code.push(MSTORE);
                    }
                    self.facts.set(*d, range);
                }
                Stmt::Require(test) => {
                    if self.facts.known(test) != Some(true) {
                        self.failed(test)?;
                        self.reject_if();
                        self.facts.assume(test, true);
                    }
                }
                Stmt::If(test, yes, no) => {
                    if let Some(truth) = self.facts.known(test) {
                        self.block(if truth { yes } else { no }, last)?;
                        continue;
                    }
                    self.failed(test)?;
                    let otherwise = self.branch(JUMPI);
                    let before = self.facts.clone();
                    self.facts.assume(test, true);
                    self.block(yes, last)?;
                    let after = std::mem::replace(&mut self.facts, before);
                    let done = (!no.is_empty()).then(|| self.branch(JUMP));
                    self.bind(otherwise)?;
                    self.facts.assume(test, false);
                    if let Some(end) = done {
                        self.block(no, last)?;
                        if last {
                            self.exits.push(end);
                        } else {
                            self.bind(end)?;
                        }
                    }
                    self.facts.merge(&after);
                }
            }
            if self.code.len() > LIMIT {
                return Err(TOO_LARGE.into());
            }
        }
        // At the common exit no stack word below the return operands is read.
        if !tail {
            self.code
                .extend(std::iter::repeat_n(POP, self.stack.len() - mark));
        }
        self.stack.truncate(mark);
        Ok(())
    }
}
// Walk backwards from the complete returned state. A field's original
// value is needed if a path can read or return it before replacement.
// Its storage word must still pass canonicality validation in every case.
fn prior_reads(body: &[Stmt], needed: &mut [bool]) {
    fn read(e: &Expr, needed: &mut [bool]) {
        match e {
            Expr::Read(Dest::Field(i)) => needed[*i] = true,
            Expr::Call(_, args) => {
                for a in args {
                    read(a, needed);
                }
            }
            _ => {}
        }
    }
    for s in body.iter().rev() {
        match s {
            Stmt::Set(d, e) => {
                if let Dest::Field(i) = d {
                    needed[*i] = false;
                }
                read(e, needed);
            }
            Stmt::If(cond, yes, no) => {
                let mut alternative = needed.to_vec();
                prior_reads(yes, needed);
                prior_reads(no, &mut alternative);
                for (n, other) in needed.iter_mut().zip(alternative) {
                    *n |= other;
                }
                read(&cond.0, needed);
                read(&cond.2, needed);
            }
            Stmt::Require(cond) => {
                read(&cond.0, needed);
                read(&cond.2, needed);
            }
        }
    }
}

pub(super) fn runtime(contract: &Contract) -> Result<Vec<u8>> {
    if !contract.signer {
        return Err("EVM state requires a public account out mut owned signer".into());
    }
    // One short jump to a shared empty revert for every failing guard.
    let mut code = vec![CALLVALUE, ISZERO, PUSH1, 0, JUMPI];
    let reject = code.len() as u8;
    code.extend([JUMPDEST, RETURNDATASIZE, DUP1, REVERT]);
    code[3] = code.len() as u8;
    code.push(JUMPDEST);
    let mut e = Emitter {
        fields: contract.fields.len(),
        code,
        reject,
        facts: Facts::new(contract),
        stack: vec![],
        spill: spills(contract),
        cached: contract.inputs.len().min(15),
        exits: vec![],
    };
    e.push(e.fields as u64);
    e.code.extend([SLOAD, CALLER, EQ, ISZERO]);
    e.reject_if();
    e.push((contract.inputs.len() * 32) as u64);
    e.code.extend([CALLDATASIZE, EQ, ISZERO]);
    e.reject_if();
    // The running OR occupies one slot, leaving 15 within DUP16.
    // Keep the first inputs below the locals in reverse order. Every
    // calldata word participates in validation, including uncached inputs.
    for i in (0..e.cached).rev() {
        e.push((i * 32) as u64);
        e.code.push(CALLDATALOAD);
    }
    for i in 0..contract.inputs.len() {
        if i < e.cached {
            e.code.push(DUP1 + i as u8 + u8::from(i != 0));
        } else {
            e.push((i * 32) as u64);
            e.code.push(CALLDATALOAD);
        }
        if i != 0 {
            e.code.push(OR);
        }
    }
    if !contract.inputs.is_empty() {
        e.code.extend([PUSH1, 64, SHR]);
        e.reject_if();
    }
    let mut needed = vec![true; e.fields];
    prior_reads(&contract.body, &mut needed);
    for (i, copy) in needed.into_iter().enumerate() {
        e.push(i as u64);
        e.code.push(SLOAD);
        if copy {
            e.code.push(DUP1);
            e.offset(Dest::Field(i));
            e.code.push(MSTORE);
        } else {
            // This field is definitely overwritten before any read.
            // Its staging word still has the VM's initial zero value.
            e.facts.set(Dest::Field(i), Range(0, 0));
        }
        if i != 0 {
            e.code.push(OR);
        }
    }
    e.code.extend([PUSH1, 64, SHR]);
    e.reject_if();

    e.block(&contract.body, true)?;
    if !e.exits.is_empty() {
        let pc = u16::try_from(e.code.len())
            .map_err(|_| TOO_LARGE)?
            .to_be_bytes();
        for at in e.exits.drain(..) {
            e.code[at..at + 2].copy_from_slice(&pc);
        }
        e.code.push(JUMPDEST);
    }
    // Only the checked public fields are committed. Locals occupy the memory
    // tail and cannot overlap the reserved controller slot in storage.
    for i in 0..e.fields {
        e.offset(Dest::Field(i));
        e.code.push(MLOAD);
        e.push(i as u64);
        e.code.push(SSTORE);
    }
    e.push((e.fields * 32) as u64);

    e.push(0);
    e.code.push(RETURN);
    if e.code.len() > LIMIT {
        return Err(TOO_LARGE.into());
    }
    Ok(e.code)
}
