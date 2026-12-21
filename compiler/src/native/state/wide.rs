//! Unsigned arithmetic for sBPF v3. Arguments in r1..r3, result in r0,
//! failure bit in r1. The VM saves r6..r9 across local calls.
use super::Code;

const ADD: u8 = 0x0f;
const SUB: u8 = 0x1f;
const MUL: u8 = 0x2f;
const DIV: u8 = 0x3f;
const OR: u8 = 0x4f;
const REM: u8 = 0x9f;
const LOW: u8 = 0xbc; // v3 MOV32_REG zero extends
const LSH: u8 = 0x67;
const RSH: u8 = 0x77;
const INC: u8 = 0x07;
const JA: u8 = 0x05;
const EQ: u8 = 0x15;
const NE: u8 = 0x55;
const LT_REG: u8 = 0xad;
const GE_REG: u8 = 0x3d;
const EXIT: u8 = 0x95;

const RADIX: u64 = 1 << 32;
const SCALE: u64 = 1_000_000_000_000_000_000;

fn product(c: &mut Code) {
    // Also handle products that fit a single word, including the case
    // where rounding alone takes the numerator past u64::MAX.
    c.label("big_muldiv_strict");
    c.imm(4, u64::MAX);
    c.jump(JA, 0, 0, 0, "wide_big");
    c.label("big_muldiv_up");
    c.mov(4, 3);
    c.emit(INC, 4, 0, 0, -1);
    c.jump(JA, 0, 0, 0, "wide_big");
    c.label("big_muldiv");
    c.imm(4, 0);
    c.label("wide_big");
    limbs(c, false);
}

// Here 0 < d and a <= d. Pre-scale a instead of scaling both
// limbs of a*y. Since k*d >= 2^63 and k*a <= k*d, we can go
// directly to normalized division. The quotient is at most y.
fn unit(c: &mut Code) {
    c.label("unit_muldiv");
    c.imm(4, u64::MAX);
    c.emit(DIV, 4, 3, 0, 0);
    c.emit(MUL, 1, 4, 0, 0);
    c.emit(MUL, 3, 4, 0, 0);
    c.label("normalized");
    c.imm(4, RADIX);
    limbs(c, true);
    c.jump(JA, 0, 0, 0, "wide_digits");
}

fn limbs(c: &mut Code, unit: bool) {
    let carry = c.fresh();
    c.mov(0, 1);
    c.emit(MUL, 0, 2, 0, 0);

    // a=A*B+x, b=C*B+y for B=2^32. The middle sum is
    // A*y + floor(x*y/B) + x*C. Only the last addition can carry.
    c.emit(LOW, 6, 1, 0, 0); // x
    c.emit(LOW, 5, 2, 0, 0); // y
    c.emit(RSH, 1, 0, 0, 32);
    c.emit(RSH, 2, 0, 0, 32);
    c.mov(8, 6);
    c.emit(MUL, 8, 5, 0, 0);
    c.emit(RSH, 8, 0, 0, 32);
    c.emit(MUL, 5, 1, 0, 0);
    c.emit(ADD, 5, 8, 0, 0);
    if !unit {
        c.jump(EQ, 2, 0, 0, "wide_small_factor");
    }
    c.emit(MUL, 1, 2, 0, 0); // A*C
    c.emit(MUL, 6, 2, 0, 0);
    c.emit(ADD, 5, 6, 0, 0);
    c.jump(GE_REG, 5, 6, 0, &carry);
    c.imm(7, RADIX);
    c.emit(ADD, 1, 7, 0, 0);
    c.label(&carry);
    c.emit(RSH, 5, 0, 0, 32);
    c.emit(ADD, 5, 1, 0, 0);
    if unit {
        return;
    }
    c.jump(JA, 0, 0, 0, "wide_bias");
    c.label("wide_small_factor");
    c.emit(RSH, 5, 0, 0, 32);
}

fn bias(c: &mut Code) {
    // Adjust the full numerator before testing quotient overflow. In
    // particular a strict subtraction may rescue a quotient of 2^64.
    c.label("wide_bias");
    c.jump(EQ, 4, 0, 0, "wide_div");
    c.jump(EQ, 4, 0, -1, "wide_strict");
    c.emit(ADD, 0, 4, 0, 0);
    c.jump(GE_REG, 0, 4, 0, "wide_div");
    c.emit(INC, 5, 0, 0, 1);
    c.jump(JA, 0, 0, 0, "wide_div");
    c.label("wide_strict");
    c.jump(NE, 0, 0, 0, "wide_dec");
    c.jump(EQ, 5, 0, 0, "wide_error");
    c.emit(INC, 5, 0, 0, -1);
    c.label("wide_dec");
    c.emit(INC, 0, 0, 0, -1);
}

// One quotient digit of (r5*B + next) / r3, with 0 <= r5 < r3.
// B=2^32, r3=v*B+w >= B^2/2, r7=v, r8=w, r4=B.
fn digit(c: &mut Code, high: bool) {
    let (q, next, prefix) = if high {
        (0, 1, "wide_hi")
    } else {
        (1, 2, "wide_lo")
    };
    let normal = format!("{prefix}_normal");
    let combine = format!("{prefix}_combine");
    let done = format!("{prefix}_done");
    c.mov(q, 5);
    c.emit(DIV, q, 7, 0, 0);
    c.jump(LT_REG, q, 4, 0, &normal);
    // If the estimate reaches B, take exactly B. Then r5-v*B < w
    // and the shift below already discards v*B.
    c.mov(q, 4);
    c.jump(JA, 0, 0, 0, &combine);
    c.label(&normal);
    c.emit(REM, 5, 7, 0, 0);
    c.label(&combine);
    c.emit(LSH, 5, 0, 0, 32);
    c.emit(OR, 5, next, 0, 0);
    c.mov(9, q);
    c.emit(MUL, 9, 8, 0, 0);
    // Residual = ((r5-q*v)*B + next) - q*w. Both terms fit u64.
    // The deficit is below B^2, so adding r3 at most twice suffices.
    // A carry on the first addition already covers any possible q*w.
    c.jump(GE_REG, 5, 9, 0, &done);
    c.emit(INC, q, 0, 0, -1);
    c.emit(ADD, 5, 3, 0, 0);
    c.jump(LT_REG, 5, 3, 0, &done);
    c.jump(GE_REG, 5, 9, 0, &done);
    c.emit(INC, q, 0, 0, -1);
    if high {
        c.emit(ADD, 5, 3, 0, 0);
    }
    c.label(&done);
    if high {
        // Only the high quotient digit needs the residual.
        c.emit(SUB, 5, 9, 0, 0);
    }
}

fn divide(c: &mut Code) {
    c.label("wide_div");
    c.jump(GE_REG, 5, 3, 0, "wide_error"); // includes d=0
    c.jump(NE, 5, 0, 0, "wide_split");
    c.emit(DIV, 0, 3, 0, 0);
    c.jump(JA, 0, 0, 0, "wide_ok");

    c.label("wide_split");
    c.imm(4, RADIX);
    c.jump(0xc5, 3, 0, 0, "wide_digits"); // sign bit set, already normalized
    c.jump(GE_REG, 3, 4, 0, "wide_normalize");
    // Single-limb divisor. Each partial dividend is below d*B.
    c.emit(LOW, 2, 0, 0, 0);
    c.emit(RSH, 0, 0, 0, 32);
    c.emit(LSH, 5, 0, 0, 32);
    c.emit(OR, 0, 5, 0, 0);
    c.mov(1, 0);
    c.emit(DIV, 0, 3, 0, 0);
    c.emit(REM, 1, 3, 0, 0);
    c.emit(LSH, 1, 0, 0, 32);
    c.emit(OR, 1, 2, 0, 0);
    c.emit(DIV, 1, 3, 0, 0);
    c.jump(JA, 0, 0, 0, "wide_pack");

    // Normalize by k=floor((B^2-1)/d). Here B <= d < B^2/2, so k
    // fits one limb and k*d >= B^2-d >= B^2/2. Since r5<d, the high
    // word of the scaled numerator also fits. Division is unchanged.
    c.label("wide_normalize");
    c.imm(6, u64::MAX);
    c.emit(DIV, 6, 3, 0, 0);
    c.emit(MUL, 3, 6, 0, 0);
    c.emit(MUL, 5, 6, 0, 0);
    c.emit(LOW, 7, 0, 0, 0);
    c.emit(MUL, 7, 6, 0, 0);
    c.emit(RSH, 7, 0, 0, 32);
    c.mov(8, 0);
    c.emit(RSH, 8, 0, 0, 32);
    c.emit(MUL, 8, 6, 0, 0);
    c.emit(ADD, 8, 7, 0, 0);
    c.emit(RSH, 8, 0, 0, 32);
    c.emit(ADD, 5, 8, 0, 0);
    c.emit(MUL, 0, 6, 0, 0);
    c.label("wide_digits");
    c.mov(7, 3);
    c.emit(RSH, 7, 0, 0, 32);
    c.emit(LOW, 8, 3, 0, 0);
    c.emit(LOW, 2, 0, 0, 0);
    c.mov(1, 0);
    c.emit(RSH, 1, 0, 0, 32);
    digit(c, true);
    digit(c, false);
    c.label("wide_pack");
    c.emit(LSH, 0, 0, 0, 32);
    c.emit(OR, 0, 1, 0, 0);
}

// In radix T=10^9, SCALE=T^2. Write factor = A*T+x and accumulator
// = C*T+y. Each scaled product is exactly
// A*C + floor((A*y + C*x + floor(x*y/T))/T).
// A,C <= T and x,y < T, so even the middle sum is below 2*T^2.
fn power(c: &mut Code) {
    const T: i32 = 1_000_000_000;
    const DIV_K: u8 = 0x37;
    const REM_K: u8 = 0x97;
    c.label("pow_scaled");
    c.imm(9, SCALE);
    c.jump(0x2d, 1, 9, 0, "wide_error");
    c.jump(0x25, 2, 0, 65535, "wide_error");
    c.mov(0, 9); // accumulator
    c.jump(EQ, 2, 0, 0, "wide_power_done");
    c.jump(0x1d, 1, 9, 0, "wide_power_done");
    c.label("wide_power_bit");
    c.jump(EQ, 1, 0, 0, "wide_zero");
    c.mov(3, 1);
    c.emit(DIV_K, 3, 0, 0, T); // A
    c.mov(4, 1);
    c.emit(REM_K, 4, 0, 0, T); // x
    c.jump(0x45, 2, 0, 1, "wide_take");
    c.jump(JA, 0, 0, 0, "wide_next");
    c.label("wide_take");
    c.jump(0x5d, 0, 9, 0, "wide_multiply");
    c.mov(0, 1);
    c.jump(JA, 0, 0, 0, "wide_next");
    c.label("wide_multiply");
    c.mov(5, 0);
    c.emit(REM_K, 5, 0, 0, T); // y
    c.emit(DIV_K, 0, 0, 0, T); // C
    c.mov(6, 4);
    c.emit(MUL, 6, 5, 0, 0);
    c.emit(DIV_K, 6, 0, 0, T);
    c.emit(MUL, 5, 3, 0, 0);
    c.emit(ADD, 6, 5, 0, 0);
    c.mov(1, 0);
    c.emit(MUL, 1, 4, 0, 0);
    c.emit(ADD, 6, 1, 0, 0);
    c.emit(DIV_K, 6, 0, 0, T);
    c.emit(MUL, 0, 3, 0, 0);
    c.emit(ADD, 0, 6, 0, 0);
    c.label("wide_next");
    c.emit(RSH, 2, 0, 0, 1);
    c.jump(EQ, 2, 0, 0, "wide_power_done");
    // Square using the same factor split. The cross terms are equal.
    c.mov(1, 4);
    c.emit(MUL, 1, 4, 0, 0);
    c.emit(DIV_K, 1, 0, 0, T);
    c.emit(MUL, 4, 3, 0, 0);
    c.emit(ADD, 4, 4, 0, 0);
    c.emit(ADD, 1, 4, 0, 0);
    c.emit(DIV_K, 1, 0, 0, T);
    c.emit(MUL, 3, 3, 0, 0);
    c.emit(ADD, 1, 3, 0, 0);
    c.jump(JA, 0, 0, 0, "wide_power_bit");
    // Remaining exponent is positive, so a zero factor absorbs the result.
    c.label("wide_zero");
    c.imm(0, 0);
    c.label("wide_power_done");
    c.imm(1, 0);
    c.emit(EXIT, 0, 0, 0, 0);
}

pub(super) fn helpers(c: &mut Code) -> crate::Result<()> {
    unit(c);
    product(c);
    bias(c);
    divide(c);
    c.label("wide_ok");
    c.imm(1, 0);
    c.emit(EXIT, 0, 0, 0, 0);
    c.label("wide_error");
    c.imm(1, 1);
    c.emit(EXIT, 0, 0, 0, 0);
    power(c);
    Ok(())
}
