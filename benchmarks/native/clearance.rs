#![no_std]

/// # Safety
/// For matching non-null shapes the caller provides three readable and
/// two writable aligned i64 words, as in compiler/include/raspel.h.
#[no_mangle]
pub unsafe extern "C" fn raspel_eval(input: *const i64, n: u64, out: *mut i64, words: u64) -> i32 {
    if input.is_null() || out.is_null() || n != 3 || words != 2 {
        return 2;
    }
    let (bid, reserve) = (*input, *input.add(1));
    if bid < 0 || reserve < 0 {
        return 2;
    }
    #[cfg(routed)]
    let clears = {
        let pivot = *input.add(2);
        if bid >= pivot {
            pivot >= reserve || bid >= reserve
        } else {
            pivot >= reserve && bid >= reserve
        }
    };
    #[cfg(not(routed))]
    let clears = bid >= reserve;
    *out = 1;
    *out.add(1) = i64::from(clears);
    0
}
