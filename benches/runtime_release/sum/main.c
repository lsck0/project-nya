// A buffer of integers summed, the loop whose overflow check keeps LLVM from vector adds.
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

static const uint64_t COUNT = 4096;

static void fill(uint64_t *values, uint64_t count) {
    uint64_t index = 0;
    while (index < count) {
        values[index] = (uint64_t)((uint32_t)rand() % 1024);
        index = index + 1;
    }
}

static uint64_t total(const uint64_t *values, uint64_t count) {
    uint64_t sum = 0;
    uint64_t index = 0;
    while (index < count) {
        sum = sum + values[index];
        index = index + 1;
    }
    return sum;
}

int main(void) {
    uint64_t *values = calloc(COUNT, 8);
    fill(values, COUNT);
    uint64_t sum = 0;
    uint64_t round = 0;
    while (round < 100) {
        values[round] = round;
        sum = sum + total(values, COUNT);
        round = round + 1;
    }
    print_number(sum);
}
