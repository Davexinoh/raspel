//! Direct sBPF v3. r1 points to the loader's serialized parameters.
//! No syscalls, accounts, pointers from the caller or stores outside the frame.
use super::{plan::Plan, Policy, Program, Result, Ty};

pub(super) fn elf(text: &[u8]) -> Vec<u8> {
    // Strict v3 ELF64, one executable PT_LOAD, no rodata, relocations
    // or section names. Text starts immediately after the program table.
    let mut out = vec![0u8; 64 + 56];
    let base = 1u64 << 32;
    out[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    for (i, n) in [(16, 3u16), (18, 247), (52, 64), (54, 56), (56, 1)] {
        out[i..i + 2].copy_from_slice(&n.to_le_bytes());
    }
    for (i, n) in [(20, 1u32), (48, 3), (64, 1), (68, 1)] {
        out[i..i + 4].copy_from_slice(&n.to_le_bytes());
    }
    let size = text.len() as u64;
    for (i, n) in [
        (24, base),
        (32, 64),
        (72, 120),
        (80, base),
        (88, base),
        (96, size),
        (104, size),
        (112, 8),
    ] {
        out[i..i + 8].copy_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(text);
    out
}

const MOV: u8 = 0xb7;
const LDX: u8 = 0x79;
const STX: u8 = 0x7b;
const EXIT: u8 = 0x95;
const REG: u8 = 8;
const JEQ: u8 = 0x15;
const JNE: u8 = 0x55;
const JGT: u8 = 0x25;

#[derive(Default)]
struct Code {
    bytes: Vec<u8>,
    failures: Vec<usize>,
}

impl Code {
    fn emit(&mut self, op: u8, dst: u8, src: u8, off: i16, imm: i32) {
        self.bytes.extend([op, dst | (src << 4)]);
        self.bytes.extend(off.to_le_bytes());
        self.bytes.extend(imm.to_le_bytes());
    }

    fn fail_if(&mut self, op: u8, dst: u8, src: u8, imm: i32) {
        self.failures.push(self.bytes.len());
        self.emit(op, dst, src, 0, imm);
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        self.emit(MOV, 0, 0, 0, 0);
        self.emit(EXIT, 0, 0, 0, 0);
        let reject = self.bytes.len();
        self.emit(MOV, 0, 0, 0, 1);
        self.emit(EXIT, 0, 0, 0, 0);
        for at in self.failures {
            let off = i16::try_from((reject - at) / 8 - 1)
                .map_err(|_| "sBPF branch exceeds signed 16-bit reach")?;
            self.bytes[at + 2..at + 4].copy_from_slice(&off.to_le_bytes());
        }
        Ok(elf(&self.bytes))
    }
}

#[derive(Clone, Copy)]
enum Place {
    Reg(u8),
    Stack(i16),
    Input(i16),
    Literal(i64),
}

impl Place {
    fn load(self, c: &mut Code, scratch: u8) -> u8 {
        match self {
            Place::Reg(r) => return r,
            Place::Stack(off) => c.emit(LDX, scratch, 10, off, 0),
            Place::Input(off) => c.emit(LDX, scratch, 1, off, 0),
            Place::Literal(n) => {
                if let Ok(k) = i32::try_from(n) {
                    c.emit(MOV, scratch, 0, 0, k);
                } else {
                    c.emit(0x18, scratch, 0, 0, n as i32);
                    c.emit(0, 0, 0, 0, (n >> 32) as i32);
                }
            }
        }
        scratch
    }
}

// Signed order comparisons. The inverse jump can branch directly to
// the shared rejection block without first constructing a Boolean.
fn comparison(op: &str) -> Option<(u8, u8)> {
    Some(match op {
        "==" => (JEQ, JNE),
        "!=" => (JNE, JEQ),
        ">" => (0x65, 0xd5),
        "<=" => (0xd5, 0x65),
        ">=" => (0x75, 0xc5),
        "<" => (0xc5, 0x75),
        _ => return None,
    })
}

pub(super) fn generate(
    program: &Program,
    policy: &Policy,
    plan: &Plan,
    fuse: bool,
) -> Result<Vec<u8>> {
    let n = program.code.len();
    let bytes = policy
        .inputs
        .len()
        .checked_mul(8)
        .filter(|&len| len <= 1024)
        .ok_or("sBPF target supports at most 128 public input words")?;
    let mut c = Code::default();
    c.emit(LDX, 2, 1, 0, 0);
    c.fail_if(JNE, 2, 0, 0);
    c.emit(LDX, 2, 1, 8, 0);
    c.fail_if(JNE, 2, 0, bytes as i32);

    // Flatten shared conjunctions once. Smaller SSA ids are always
    // dependencies, so one reverse pass also counts materialized uses.
    let mut check = vec![false; n];
    let mut uses = vec![0usize; n];
    for &id in policy.assumptions.iter().chain([&plan.slots[0].value]) {
        check[id] = true;
    }
    for (id, inst) in program.code.iter().enumerate().rev() {
        if fuse && check[id] && inst.op == "&&" {
            check[id] = false;
            for &a in &inst.args {
                check[a] = true;
            }
        }
        if check[id] || uses[id] != 0 {
            for &a in &inst.args {
                uses[a] += 1;
            }
        }
    }

    // r2..r4 are operand scratch, r0 a temporary spill destination.
    // Allocate a fresh result until every source has been read.
    let mut free: Vec<_> = (1..=512)
        .rev()
        .map(|i| Place::Stack(-8 * i))
        .chain((5..=9).rev().map(Place::Reg))
        .collect();
    let mut places = vec![None; n];
    let mut offset = 16;
    for (id, inst) in program.code.iter().enumerate() {
        let input = inst.op.starts_with("input ");
        let field = offset;
        if input {
            offset += 8;
        }
        let needed = uses[id] != 0 || check[id];
        if !needed && !(input && inst.ty == Ty::Bool) {
            continue;
        }
        // r1 is immutable and the complete payload length has passed.
        // A single-use Int can stay in the input buffer until consumed.
        // Every Bool must still be validated, even when it is dead.
        if fuse && input && inst.ty == Ty::Int && uses[id] == 1 {
            places[id] = Some(Place::Input(field));
            continue;
        }
        let op = inst.op.as_str();
        let literal = op
            .strip_prefix("const ")
            .map(|raw| match raw {
                "true" => Ok(1),
                "false" => Ok(0),
                _ => raw
                    .parse::<i64>()
                    .map_err(|_| "sBPF requires scalar literals"),
            })
            .transpose()?;
        if let Some(v) = literal {
            if inst.ty == Ty::Text {
                return Err("sBPF does not support live Text expressions".into());
            }
            places[id] = Some(Place::Literal(v));
            if check[id] && v == 0 {
                c.fail_if(0x05, 0, 0, 0);
            }
            continue;
        }
        let cmp = comparison(op);
        let branch = fuse && check[id] && uses[id] == 0 && cmp.is_some();
        let alloc = if uses[id] != 0 {
            Some(free.pop().ok_or("sBPF frame exhausted")?)
        } else {
            None
        };
        let dst = if let Some(Place::Reg(r)) = alloc {
            r
        } else {
            0
        };
        let arg = |idx: usize| places[inst.args[idx]].expect("live SSA operand");
        if input {
            c.emit(LDX, dst, 1, field, 0);
            if inst.ty == Ty::Bool {
                c.fail_if(JGT, dst, 0, 1);
            }
        } else if let Some((yes, no)) = cmp {
            let left = arg(0).load(&mut c, 2);
            let (mode, src, k) = match arg(1) {
                Place::Literal(v) if fuse && i32::try_from(v).is_ok() => (0, 0, v as i32),
                right => (REG, right.load(&mut c, 3), 0),
            };
            if branch {
                c.fail_if(no | mode, left, src, k);
            } else {
                c.emit(MOV, dst, 0, 0, 1);
                c.emit(yes | mode, left, src, 1, k);
                c.emit(MOV, dst, 0, 0, 0);
            }
        } else {
            let x = arg(0).load(&mut c, 2);
            match op {
                "!" => {
                    c.emit(MOV | REG, dst, x, 0, 0);
                    c.emit(0xa7, dst, 0, 0, 1);
                }
                "&&" | "||" => {
                    let y = arg(1).load(&mut c, 3);
                    c.emit(MOV | REG, dst, x, 0, 0);
                    c.emit(if op == "&&" { 0x5f } else { 0x4f }, dst, y, 0, 0);
                }
                "select" => {
                    let y = arg(1).load(&mut c, 3);
                    let z = arg(2).load(&mut c, 4);
                    c.emit(MOV | REG, dst, y, 0, 0);
                    c.emit(JNE, x, 0, 1, 0);
                    c.emit(MOV | REG, dst, z, 0, 0);
                }
                _ => return Err("unsupported sBPF instruction".into()),
            }
        }
        if !branch && check[id] {
            c.fail_if(JEQ, dst, 0, 0);
        }
        if let Some(Place::Stack(off)) = alloc {
            c.emit(STX, 10, dst, off, 0);
        }
        places[id] = alloc;
        for &a in &inst.args {
            uses[a] -= 1;
            if uses[a] == 0 {
                if let Some(p @ (Place::Stack(_) | Place::Reg(_))) = places[a].take() {
                    free.push(p);
                }
            }
        }
    }
    c.finish()
}
