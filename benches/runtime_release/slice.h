// nya's `Slice` in C: a start and a count, by value, its index checked where nya checks it, in the `checked` column.
#pragma once
#include <stdint.h>

#define SLICE(name, type)                                                                                              \
    typedef struct {                                                                                                   \
        type *start;                                                                                                   \
        uint64_t count;                                                                                                \
    } name

#ifdef CHECKS
#define AT(slice, index)                                                                                               \
    (*({                                                                                                               \
        uint64_t at = (index);                                                                                         \
        if (at >= (slice).count) {                                                                                     \
            __builtin_trap();                                                                                          \
        }                                                                                                              \
        &(slice).start[at];                                                                                            \
    }))
#else
#define AT(slice, index) ((slice).start[index])
#endif
