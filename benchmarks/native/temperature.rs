#![no_std]

/// # Safety
/// For matching non-null shapes the caller provides three readable and
/// four writable aligned i64 words, as in compiler/include/raspel.h.
#[no_mangle]
pub unsafe extern "C" fn raspel_eval(input: *const i64, n: u64, out: *mut i64, words: u64) -> i32 {
    if input.is_null() || out.is_null() || n != 3 || words != 4 {
        return 2;
    }
    let (reading, lower, upper) = (*input, *input.add(1), *input.add(2));
    if lower > upper {
        return 2;
    }
    let active = reading >= lower;
    *out = 1;
    *out.add(1) = i64::from(active);
    *out.add(2) = i64::from(active);
    #[cfg(routed)]
    let value = {
        let hot = if reading < lower {
            true
        } else {
            reading > upper
        };
        if active {
            hot
        } else {
            false
        }
    };
    #[cfg(not(routed))]
    let value = reading > upper;
    *out.add(3) = i64::from(value);
    0
}
