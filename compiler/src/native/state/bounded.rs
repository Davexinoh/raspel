//! Floor(a*y/d) with a proven nonzero d and 0 <= a <= d. Inputs are
//! r1..r3, result in r0. Large divisors tail-call normalized division.
use super::Code;

const ADD: u8 = 0x0f;
const MUL: u8 = 0x2f;
const DIV: u8 = 0x3f;
const REM: u8 = 0x9f;
const AND_K: u8 = 0x57;
const LSH: u8 = 0x67;
const RSH: u8 = 0x77;
const BITS: i32 = 21;

pub(super) fn ratio(c: &mut Code) {
    c.label("bounded_ratio");
    c.imm(4, 1 << (2 * BITS));
    c.jump(0x3d, 3, 4, 0, "unit_muldiv"); // unsigned d >= 2^42

    c.label("small_ratio");
    // y = q*d + r. The whole part a*q <= d*q <= y fits one word.
    c.mov(0, 2);
    c.emit(DIV, 0, 3, 0, 0);
    c.emit(MUL, 0, 1, 0, 0);
    c.emit(REM, 2, 3, 0, 0);

    c.label("ratio_tail");
    // a = h*B + l for B = 2^21. Both h*r and l*r (even r=d) are below
    // B*d < 2^63. Split h*r = t*d + u to avoid forming a*r.
    c.mov(4, 1);
    c.emit(RSH, 4, 0, 0, BITS);
    c.emit(MUL, 4, 2, 0, 0);
    c.emit(AND_K, 1, 0, 0, (1 << BITS) - 1);
    c.emit(MUL, 1, 2, 0, 0);
    c.mov(5, 4);
    c.emit(DIV, 5, 3, 0, 0);
    c.emit(REM, 4, 3, 0, 0);

    // u*B + l*r < 2*B*d < 2^64. Each nonnegative partial sum of
    // a*q + t*B + floor((u*B + l*r)/d) is at most the result, <= y.
    c.emit(LSH, 4, 0, 0, BITS);
    c.emit(ADD, 1, 4, 0, 0);
    c.emit(DIV, 1, 3, 0, 0);
    c.emit(LSH, 5, 0, 0, BITS);
    c.emit(ADD, 1, 5, 0, 0);
    c.emit(ADD, 0, 1, 0, 0);
    c.emit(0x95, 0, 0, 0, 0);
}
