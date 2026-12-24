// Calls into another file: `release` copies small functions across nya files,
// while clang compiles each C file alone.
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

#include "accumulator.h"

static void print_number(uint64_t number) {
    if (number >= 10) {
        print_number(number / 10);
    }
    (void)write(1, &"0123456789"[number % 10], 1);
}

int main(void) {
    Accumulator total = { .sum = 0, .count = 0, .largest = 0 };
    uint64_t state = (uint64_t)(uint32_t)rand();
    uint32_t round = 0;
    while (round < 200000) {
        state = scramble(state);
        add(&total, state / 65536);
        round = round + 1;
    }
    print_number(average(total) + total.largest);
}
