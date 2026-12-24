// The spectral norm of an infinite matrix by the power method, its vectors in slices.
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

#include <math.h>

SLICE(Floats, double);

static const uint64_t COUNT = 60;

static double entry(uint64_t row, uint64_t column) {
    uint64_t corner = row + column;
    return 1.0 / (double)(corner * (corner + 1) / 2 + row + 1);
}

static void multiply(Floats vector, Floats result, bool transposed) {
    uint64_t row = 0;
    while (row < COUNT) {
        double sum = 0.0;
        uint64_t column = 0;
        while (column < COUNT) {
            if (transposed) {
                sum = sum + entry(column, row) * AT(vector, column);
            } else {
                sum = sum + entry(row, column) * AT(vector, column);
            }
            column = column + 1;
        }
        AT(result, row) = sum;
        row = row + 1;
    }
}

static double dot(Floats left, Floats right) {
    double sum = 0.0;
    uint64_t index = 0;
    while (index < left.count) {
        sum = sum + AT(left, index) * AT(right, index);
        index = index + 1;
    }
    return sum;
}

int main(void) {
    Floats vector = {.start = calloc(COUNT, 8), .count = COUNT};
    Floats between = {.start = calloc(COUNT, 8), .count = COUNT};
    Floats result = {.start = calloc(COUNT, 8), .count = COUNT};
    uint64_t index = 0;
    while (index < COUNT) {
        AT(vector, index) = (double)((uint32_t)rand() % 2 + 1);
        index = index + 1;
    }
    uint32_t round = 0;
    while (round < 10) {
        multiply(vector, between, false);
        multiply(between, result, true);
        multiply(result, between, false);
        multiply(between, vector, true);
        round = round + 1;
    }
    double norm = sqrt(dot(vector, result) / dot(result, result));
    print_number((uint64_t)(norm * 1000000.0));
}
