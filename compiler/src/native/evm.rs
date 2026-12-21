//! Stateless EVM runtime code. Public words arrive in policy order with no selector.
//! Validation and each SSA instruction use bounded stack depth, even for deep graphs.
use super::plan::Plan;
use crate::{policy::Policy, Program, Result, Ty};

const MAX_CODE: usize = 24_576; // EIP-170
const TOO_LARGE: &str = "EVM runtime exceeds the 24576-byte code limit";

const MUL: u8 = 0x02;
const SIGNEXTEND: u8 = 0x0b;
const SLT: u8 = 0x12;
const SGT: u8 = 0x13;
const EQ: u8 = 0x14;
const ISZERO: u8 = 0x15;
const AND: u8 = 0x16;
const OR: u8 = 0x17;
const XOR: u8 = 0x18;
const NOT: u8 = 0x19;
const CALLVALUE: u8 = 0x34;
const CALLDATALOAD: u8 = 0x35;
const CALLDATASIZE: u8 = 0x36;
const MLOAD: u8 = 0x51;
const MSTORE: u8 = 0x52;
const JUMPI: u8 = 0x57;
const JUMPDEST: u8 = 0x5b;
const PUSH1: u8 = 0x60;
const PUSH2: u8 = 0x61;
const DUP1: u8 = 0x80;
const RETURN: u8 = 0xf3;
const REVERT: u8 = 0xfd;

// PUSH1 through PUSH8, including PUSH1 0 on chains without PUSH0.
fn push(code: &mut Vec<u8>, n: u64) {
    let bytes = n.to_be_bytes();
    let skip = (n.leading_zeros() as usize / 8).min(7);
    code.push(PUSH1 + (7 - skip) as u8);
    code.extend_from_slice(&bytes[skip..]);
}

#[derive(Clone, Copy)]
enum Word {
    Input(usize),
    Literal(i64),
    Memory(usize),
}

impl Word {
    fn load(self, code: &mut Vec<u8>) {
        match self {
            Self::Input(offset) => {
                push(code, offset as u64);
                code.push(CALLDATALOAD);
            }
            Self::Literal(n) if n < 0 => {
                // Complement in 256 bits to sign-extend even i64::MIN.
                push(code, !n as u64);
                code.push(NOT);
            }
            Self::Literal(n) => push(code, n as u64),
            Self::Memory(offset) => {
                push(code, offset as u64);
                code.push(MLOAD);
            }
        }
    }
}

pub(super) fn generate(program: &Program, policy: &Policy, plan: &Plan) -> Result<Vec<u8>> {
    let mut words = vec![None; program.code.len()];
    // Accumulate every mismatch, including fields eliminated by optimization.
    let mut code = vec![CALLVALUE, CALLDATASIZE];
    push(&mut code, policy.inputs.len() as u64 * 32);
    code.extend([XOR, OR]);
    for (index, &id) in policy.inputs.iter().enumerate() {
        let word = Word::Input(32 * index);
        words[id] = Some(word);
        word.load(&mut code);
        code.push(DUP1);
        match program.code[id].ty {
            Ty::Bool => code.extend([PUSH1, 1, AND]),
            Ty::Int => code.extend([PUSH1, 7, SIGNEXTEND]),
            Ty::Text => return Err("EVM does not support Text".into()),
        }
        code.extend([XOR, OR]);
    }
    // A malformed call reverts with empty data. A well-formed call always
    // produces a Boolean, including false for inputs outside the assumptions.
    code.extend([ISZERO, PUSH2]);
    let fixup = code.len();
    code.extend([0, 0, JUMPI, PUSH1, 0, DUP1, REVERT]);
    let body = u16::try_from(code.len()).map_err(|_| TOO_LARGE)?;
    code[fixup..fixup + 2].copy_from_slice(&body.to_be_bytes());
    code.push(JUMPDEST);

    let mut offset = 0;
    for (id, inst) in program.code.iter().enumerate() {
        if !plan.live[id] || words[id].is_some() {
            continue;
        }
        if let Some(token) = inst.op.strip_prefix("const ") {
            let n = match (inst.ty, token) {
                (Ty::Bool, "true") => 1,
                (Ty::Bool, "false") => 0,
                (Ty::Int, s) => s.parse().map_err(|_| "invalid EVM integer")?,
                _ => return Err("unsupported EVM constant".into()),
            };
            words[id] = Some(Word::Literal(n));
            continue;
        }
        let word = |id: usize| words[id].ok_or("unavailable EVM operand");
        match (inst.op.as_str(), inst.args.as_slice()) {
            ("!", &[arg]) => {
                word(arg)?.load(&mut code);
                code.push(ISZERO);
            }
            ("select", &[guard, yes, no]) => {
                // no XOR (guard * (yes XOR no)). The guard is always 0 or 1.
                word(no)?.load(&mut code);
                code.push(DUP1);
                word(yes)?.load(&mut code);
                code.push(XOR);
                word(guard)?.load(&mut code);
                code.extend([MUL, XOR]);
            }
            (op, &[lhs, rhs]) => {
                // The EVM takes its left operand from the top of the stack.
                word(rhs)?.load(&mut code);
                word(lhs)?.load(&mut code);
                match op {
                    "==" => code.push(EQ),
                    "!=" => code.extend([EQ, ISZERO]),
                    "<" => code.push(SLT),
                    ">" => code.push(SGT),
                    "<=" => code.extend([SGT, ISZERO]),
                    ">=" => code.extend([SLT, ISZERO]),
                    "&&" => code.push(AND),
                    "||" => code.push(OR),
                    _ => return Err(format!("unsupported EVM operation: {op}")),
                }
            }
            _ => return Err(format!("unsupported EVM instruction: {}", inst.op)),
        }
        push(&mut code, offset);
        code.push(MSTORE);
        words[id] = Some(Word::Memory(offset as usize));
        offset += 32;
        if code.len() > MAX_CODE {
            return Err(TOO_LARGE.into());
        }
    }

    words[plan.slots[0].value]
        .ok_or("missing EVM result")?
        .load(&mut code);
    for &id in &policy.assumptions {
        words[id].ok_or("missing EVM assumption")?.load(&mut code);
        code.push(AND);
    }
    code.extend([PUSH1, 0, MSTORE, PUSH1, 32, PUSH1, 0, RETURN]);
    if code.len() > MAX_CODE {
        return Err(TOO_LARGE.into());
    }
    Ok(code)
}
