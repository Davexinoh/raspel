#![no_std]

#[cfg(custom_slots)]
const SLOTS: usize = include!("slots.rs");
#[cfg(not(custom_slots))]
const SLOTS: usize = 16;
#[cfg(custom_stride)]
const STRIDE: i64 = include!("stride.rs");
#[cfg(not(any(custom_stride, table)))]
const STRIDE: i64 = 1;

#[cfg(custom_stride)]
const PERIOD: usize = include!("period.rs");
#[cfg(not(any(custom_stride, table)))]
const PERIOD: usize = 1;

#[cfg(table)]
include!("cuts.rs");

/// # Safety
/// For matching non-null shapes the caller supplies three readable and
/// 2 * SLOTS writable aligned i64 words, as in compiler/include/raspel.h.
#[no_mangle]
pub unsafe extern "C" fn raspel_eval(input: *const i64, n: u64, out: *mut i64, words: u64) -> i32 {
    if input.is_null() || out.is_null() || n != 3 || words != 2 * SLOTS as u64 {
        return 2;
    }
    let (reading, ceiling) = (*input, *input.add(2));
    if reading > ceiling {
        return 2;
    }
    #[cfg(routed)]
    let pivot = *input.add(1);
    for i in 0..SLOTS {
        #[cfg(table)]
        let cut = CUTS[i] as i64;
        #[cfg(not(table))]
        let cut = {
            let j = if cfg!(descending) { SLOTS - i - 1 } else { i };
            (j as i64 + 1) * STRIDE + (j % PERIOD) as i64
        };
        #[cfg(routed)]
        let above = if reading >= pivot {
            pivot >= cut || reading >= cut
        } else {
            pivot >= cut && reading >= cut
        };
        #[cfg(not(routed))]
        let above = reading >= cut;
        *out.add(2 * i) = 1;
        *out.add(2 * i + 1) = i64::from(above);
    }
    0
}
