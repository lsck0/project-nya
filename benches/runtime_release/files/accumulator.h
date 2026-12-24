#pragma once
#include <stdint.h>

typedef struct Accumulator {
    uint64_t sum;
    uint64_t count;
    uint64_t largest;
} Accumulator;

uint64_t scramble(uint64_t state);
void add(Accumulator *accumulator, uint64_t value);
uint64_t average(Accumulator accumulator);
