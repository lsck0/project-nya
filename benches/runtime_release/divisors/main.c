// Greatest common divisors by Euclid's algorithm, nested loops.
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

static uint64_t divisor_greatest(uint64_t first, uint64_t second) {
    uint64_t left = first;
    uint64_t right = second;
    while (right != 0) {
        uint64_t rest = left % right;
        left = right;
        right = rest;
    }
    return left;
}

int main(void) {
    uint64_t bound = 300 + (uint64_t)((uint32_t)rand() % 2);
    uint64_t sum = 0;
    uint64_t row = 1;
    while (row < bound) {
        uint64_t column = 1;
        while (column < bound) {
            sum = sum + divisor_greatest(row, column);
            column = column + 1;
        }
        row = row + 1;
    }
    print_number(sum);
}
