#![no_std]

const SLOTS: usize = include!("slots.rs");

/// # Safety
/// At the expected lengths the input and output must be valid aligned
/// buffers for the indicated number of i64 words. They may overlap.
#[no_mangle]
pub unsafe extern "C" fn raspel_eval(input: *const i64, n: u64, out: *mut i64, words: u64) -> i32 {
    let prefix = if cfg!(redact) { 1 } else { 2 };
    if input.is_null()
        || out.is_null()
        || n != (SLOTS + prefix) as u64
        || words != (2 * SLOTS) as u64
    {
        return 2;
    }
    #[cfg(redact)]
    let show = *input;
    #[cfg(redact)]
    if show as u64 > 1 {
        return 2;
    }
    #[cfg(not(redact))]
    let (lo, hi) = (*input, *input.add(1));
    #[cfg(not(redact))]
    if lo > hi {
        return 2;
    }
    #[cfg(stream)]
    {
        if show == 0 {
            out.write_bytes(0, 2 * SLOTS);
            return 0;
        }
        let mut fields = input.add(prefix);
        let saved;
        if fields.add(SLOTS) > out.cast_const() && out.add(2 * SLOTS).cast_const() > fields {
            saved = *fields.cast::<[i64; SLOTS]>();
            fields = saved.as_ptr();
        }
        #[cfg(unrolled)]
        include!("unrolled.rs");
        #[cfg(not(unrolled))]
        for i in 0..SLOTS {
            *out.add(2 * i) = 1;
            *out.add(2 * i + 1) = *fields.add(i);
        }
    }
    #[cfg(not(stream))]
    {
        let values = *input.add(prefix).cast::<[i64; SLOTS]>();
        for (i, x) in values.into_iter().enumerate() {
            #[cfg(redact)]
            let pair = (
                show,
                if cfg!(mask) {
                    x & -show
                } else if show == 1 {
                    x
                } else {
                    0
                },
            );
            #[cfg(not(redact))]
            let pair = (1, x.clamp(lo, hi));
            *out.add(2 * i) = pair.0;
            *out.add(2 * i + 1) = pair.1;
        }
    }
    0
}
