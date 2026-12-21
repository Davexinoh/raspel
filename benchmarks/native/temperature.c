#include "raspel.h"

int32_t raspel_eval(const int64_t *in, uint64_t n, int64_t *out, uint64_t words) {
    if (!in || !out || n != 3 || words != 4) return 2;
    const int64_t reading = in[0], lower = in[1], upper = in[2];
    if (lower > upper) return 2;
    const int active = reading >= lower;
    out[0] = 1;
    out[1] = active;
    out[2] = active;
#ifdef ROUTED
    const int hot = reading < lower ? 1 : reading > upper;
    out[3] = active ? hot : 0;
#else
    out[3] = reading > upper;
#endif
    return 0;
}
