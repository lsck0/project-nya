// The longest Collatz sequence below a limit.
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

static void print_number(uint64_t number) {
    if (number >= 10) {
        print_number(number / 10);
    }
    (void)write(1, &"0123456789"[number % 10], 1);
}

static uint32_t steps_count(uint64_t start) {
    uint64_t value = start;
    uint32_t steps = 0;
    while (value != 1) {
        if (value % 2 == 0) {
            value = value / 2;
        } else {
            value = value * 3 + 1;
        }
        steps = steps + 1;
    }
    return steps;
}

int main(void) {
    uint64_t bound = 6000 + (uint64_t)((uint32_t)rand() % 2);
    uint32_t longest = 0;
    uint64_t longest_start = 0;
    uint64_t start = 1;
    while (start < bound) {
        uint32_t steps = steps_count(start);
        if (steps > longest) {
            longest = steps;
            longest_start = start;
        }
        start = start + 1;
    }
    print_number(longest_start);
}
