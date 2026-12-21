//! EVM runtime for a single public account. Storage slots 0..fields mirror
//! memory words 0..fields. The constructor owns the next slot (controller).
use super::ast::{Cond, Contract, Dest, Expr, Stmt};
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
    failures: Vec<usize>,
}

impl Emitter {
    fn push(&mut self, n: u64) {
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
        let jump = self.branch(JUMPI);
        self.failures.push(jump);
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

    // Every expression consumes no caller stack words and leaves exactly one.
    fn expr(&mut self, expr: &Expr) -> Result<()> {
        match expr {
            Expr::Literal(n) => self.push(*n),
            Expr::Input(i) => {
                self.push((i * 32) as u64);
                self.code.push(CALLDATALOAD);
            }
            Expr::Read(dest) => {
                self.offset(*dest);
                self.code.push(MLOAD);
            }
            Expr::Call(op, args) => match (op.as_str(), args.as_slice()) {
                ("pow_scaled", [base, exponent]) => {
                    self.expr(base)?;
                    self.expr(exponent)?;
                    self.power()?;
                }
                ("muldiv" | "muldiv_up" | "muldiv_strict", [a, b, divisor]) => {
                    self.expr(divisor)?;
                    self.nonzero();
                    self.expr(a)?;
                    self.expr(b)?;
                    // Keep the full product and rounding adjustment until DIV.
                    self.code.push(MUL);
                    match op.as_str() {
                        "muldiv_up" => self.code.extend([DUP2, ADD, PUSH1, 1, SWAP1, SUB]),
                        "muldiv_strict" => {
                            self.nonzero();
                            self.code.extend([PUSH1, 1, SWAP1, SUB]);
                        }
                        _ => {}
                    }
                    self.code.push(DIV);
                    self.check_word();
                }
                ("/" | "%", [lhs, rhs]) => {
                    self.expr(rhs)?;
                    self.nonzero();
                    self.expr(lhs)?;
                    self.code.push(if op == "/" { DIV } else { MOD });
                }
                ("+" | "-" | "*", [lhs, rhs]) => {
                    self.expr(rhs)?;
                    self.expr(lhs)?;
                    self.code.push(match op.as_str() {
                        "+" => ADD,
                        "-" => SUB,
                        _ => MUL,
                    });
                    self.check_word();
                }
                _ => return Err(format!("unsupported EVM state operation: {op}")),
            },
        }
        Ok(())
    }

    // Emit the complement so the caller can jump on a failed condition.
    fn failed(&mut self, Cond(lhs, cmp, rhs): &Cond) -> Result<()> {
        self.expr(rhs)?;
        self.expr(lhs)?;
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

    fn block(&mut self, body: &[Stmt]) -> Result<()> {
        for stmt in body {
            match stmt {
                Stmt::Set(dest, value) => {
                    self.expr(value)?;
                    self.offset(*dest);
                    self.code.push(MSTORE);
                }
                Stmt::Require(check) => {
                    self.failed(check)?;
                    self.reject_if();
                }
                Stmt::If(test, yes, no) => {
                    self.failed(test)?;
                    let otherwise = self.branch(JUMPI);
                    self.block(yes)?;
                    let done = (!no.is_empty()).then(|| self.branch(JUMP));
                    self.bind(otherwise)?;
                    if let Some(end) = done {
                        self.block(no)?;
                        self.bind(end)?;
                    }
                }
            }
            if self.code.len() > LIMIT {
                return Err(TOO_LARGE.into());
            }
        }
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
    let mut e = Emitter {
        fields: contract.fields.len(),
        code: vec![CALLVALUE],
        failures: vec![],
    };
    e.reject_if();
    e.push(e.fields as u64);
    e.code.extend([SLOAD, CALLER, EQ, ISZERO]);
    e.reject_if();
    e.push((contract.inputs.len() * 32) as u64);
    e.code.extend([CALLDATASIZE, EQ, ISZERO]);
    e.reject_if();
    // OR cannot cancel a high bit. Separate input and storage checks
    // preserve cheap rejection of malformed calldata before any field read.
    for i in 0..contract.inputs.len() {
        e.push((i * 32) as u64);
        e.code.push(CALLDATALOAD);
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
        }
        if i != 0 {
            e.code.push(OR);
        }
    }
    e.code.extend([PUSH1, 64, SHR]);
    e.reject_if();
    e.block(&contract.body)?;

    // Only the checked public fields are committed. Locals occupy the memory
    // tail and cannot overlap the reserved controller slot in storage.
    for i in 0..e.fields {
        e.offset(Dest::Field(i));
        e.code.push(MLOAD);
        e.push(i as u64);
        e.code.push(SSTORE);
    }
    e.push((e.fields * 32) as u64);
    e.code.extend([PUSH1, 0, RETURN]);
    if e.code.len() + 5 > LIMIT {
        return Err(TOO_LARGE.into());
    }
    let error = (e.code.len() as u16).to_be_bytes();
    for at in e.failures {
        e.code[at..at + 2].copy_from_slice(&error);
    }
    e.code.extend([JUMPDEST, PUSH1, 0, DUP1, REVERT]);
    Ok(e.code)
}
