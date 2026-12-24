// A heap sort of random integers through a slice.
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

#include "../slice.h"

static void print_number(uint64_t number) {
    if (number >= 10) {
        print_number(number / 10);
    }
    (void)write(1, &"0123456789"[number % 10], 1);
}

SLICE(Values, uint64_t);

static const uint64_t COUNT = 8192;

static void sift(Values values, uint64_t first, uint64_t end) {
    uint64_t parent = first;
    uint64_t child = parent * 2 + 1;
    while (child < end) {
        if (child + 1 < end) {
            if (AT(values, child) < AT(values, child + 1)) {
                child = child + 1;
            }
        }
        if (AT(values, parent) >= AT(values, child)) {
            return;
        }
        uint64_t held = AT(values, parent);
        AT(values, parent) = AT(values, child);
        AT(values, child) = held;
        parent = child;
        child = parent * 2 + 1;
    }
}

static void sort(Values values) {
    uint64_t first = values.count / 2;
    while (first > 0) {
        first = first - 1;
        sift(values, first, values.count);
    }
    uint64_t end = values.count;
    while (end > 1) {
        end = end - 1;
        uint64_t held = AT(values, 0);
        AT(values, 0) = AT(values, end);
        AT(values, end) = held;
        sift(values, 0, end);
    }
}

int main(void) {
    Values values = {.start = calloc(COUNT, 8), .count = COUNT};
    uint64_t index = 0;
    while (index < COUNT) {
        AT(values, index) = (uint64_t)(uint32_t)rand();
        index = index + 1;
    }
    sort(values);
    uint64_t ordered = 1;
    index = 1;
    while (index < COUNT) {
        if (AT(values, index - 1) <= AT(values, index)) {
            ordered = ordered + 1;
        }
        index = index + 1;
    }
    print_number(ordered);
    print_number(AT(values, COUNT / 2));
}
