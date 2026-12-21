#include "raspel.h"

#ifndef PERIOD
#define PERIOD 1
#endif
#ifndef STRIDE
#define STRIDE 1LL
#endif
#ifndef SLOTS
#define SLOTS 16
#endif

#ifdef TABLE
#include "cuts.h"
#endif

int32_t raspel_eval(const int64_t *in, uint64_t n, int64_t *out, uint64_t words) {
    if (!in || !out || n != 3 || words != 2 * SLOTS) return 2;
    const int64_t reading = in[0], ceiling = in[2];
    if (reading > ceiling) return 2;
#ifdef ROUTED
    const int64_t pivot = in[1];
    const int upper = reading >= pivot;
#endif
    for (int i = 0; i < SLOTS; ++i) {
#ifdef TABLE
        const int64_t cut = (int64_t)CUTS[i];
#else
#ifdef DESCENDING
        const int j = SLOTS - i - 1;
#else
        const int j = i;
#endif
        const int64_t cut = (j + 1) * STRIDE + j % PERIOD;
#endif
#ifdef ROUTED
        const int above = upper ? (pivot >= cut || reading >= cut)
                                : (pivot >= cut && reading >= cut);
#else
        const int above = reading >= cut;
#endif
        out[2*i] = 1;
        out[2*i + 1] = above;
    }
    return 0;
}
