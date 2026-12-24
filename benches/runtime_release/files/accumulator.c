// A running sum, for `main.c` to call across files.
#include "accumulator.h"

uint64_t scramble(uint64_t state) {
    return (state * 1103515245 + 12345) & 2147483647;
}

void add(Accumulator *accumulator, uint64_t value) {
    accumulator->sum = accumulator->sum + value;
    accumulator->count = accumulator->count + 1;
    if (value > accumulator->largest) {
        accumulator->largest = value;
    }
}

uint64_t average(Accumulator accumulator) {
    return accumulator.sum / accumulator.count;
}
