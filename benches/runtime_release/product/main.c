// A product of two square matrices of floats, held row by row in slices.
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

SLICE(Floats, double);
SLICE(ReadFloats, const double);

static const uint64_t SIZE = 64;

static void fill(Floats matrix) {
    uint64_t index = 0;
    while (index < matrix.count) {
        AT(matrix, index) = (double)((uint32_t)rand() % 16);
        index = index + 1;
    }
}

static void product(ReadFloats left, ReadFloats right, Floats result) {
    uint64_t row = 0;
    while (row < SIZE) {
        uint64_t column = 0;
        while (column < SIZE) {
            double sum = 0.0;
            uint64_t inner = 0;
            while (inner < SIZE) {
                sum = sum + AT(left, row * SIZE + inner) * AT(right, inner * SIZE + column);
                inner = inner + 1;
            }
            AT(result, row * SIZE + column) = sum;
            column = column + 1;
        }
        row = row + 1;
    }
}

int main(void) {
    Floats left = {.start = calloc(SIZE * SIZE, 8), .count = SIZE * SIZE};
    Floats right = {.start = calloc(SIZE * SIZE, 8), .count = SIZE * SIZE};
    Floats result = {.start = calloc(SIZE * SIZE, 8), .count = SIZE * SIZE};
    fill(left);
    fill(right);
    product((ReadFloats){left.start, left.count}, (ReadFloats){right.start, right.count}, result);
    double trace = 0.0;
    uint64_t row = 0;
    while (row < SIZE) {
        trace = trace + AT(result, row * SIZE + row);
        row = row + 1;
    }
    print_number((uint64_t)trace);
}
