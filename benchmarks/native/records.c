#include "raspel.h"
#include <string.h>

int32_t raspel_eval(const int64_t *in, uint64_t n, int64_t *out, uint64_t words) {
#ifdef REDACT
    if (!in || !out || n != SLOTS + 1 || words != 2 * SLOTS) return 2;
    const int64_t show = in[0];
    if ((uint64_t)show > 1) return 2;
    const int64_t *fields = in + 1;
#else
    if (!in || !out || n != SLOTS + 2 || words != 2 * SLOTS) return 2;
    const int64_t lo = in[0], hi = in[1];
    if (lo > hi) return 2;
    const int64_t *fields = in + 2;
#endif
#ifdef STREAM
    if (!show) {
        memset(out, 0, words * sizeof(*out));
        return 0;
    }
    int64_t saved[SLOTS];
    if ((uintptr_t)(fields + SLOTS) > (uintptr_t)out &&
        (uintptr_t)(out + words) > (uintptr_t)fields) {
        memcpy(saved, fields, sizeof saved);
        fields = saved;
    }
#ifdef UNROLLED
#include "unrolled.h"
#else
    for (int i = 0; i < SLOTS; ++i) {
        out[2*i] = 1;
        out[2*i+1] = fields[i];
    }
#endif
#else
    // Fully overlapping and partially overlapping inputs are legal.
    int64_t values[SLOTS];
    memcpy(values, fields, sizeof values);
    for (int i = 0; i < SLOTS; ++i) {
        const int64_t x = values[i];
#ifdef REDACT
        out[2*i] = show;
#ifdef MASK
        out[2*i+1] = x & -show;
#else
        out[2*i+1] = show ? x : 0;
#endif
#else
        out[2*i] = 1;
        out[2*i+1] = x < lo ? lo : x > hi ? hi : x;
#endif
    }
#endif
    return 0;
}
