#ifndef RASPEL_EVAL_H
#define RASPEL_EVAL_H
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Host-only scalar ABI. Supply valid buffers for the declared lengths.
 * Inputs follow policy order. Every release writes [present, value] in
 * program order, with [0, 0] for absence. Bool words must be 0 or 1.
 * Return 0 on success or 2 on shape/domain rejection (no output writes).
 * All slots are visible to this caller. No policy history or delivery. */
int32_t raspel_eval(const int64_t *inputs, uint64_t input_count,
                    int64_t *outputs, uint64_t output_words);

#ifdef __cplusplus
}
#endif
#endif
