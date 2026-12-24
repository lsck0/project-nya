// The points of a grid that stay in the Mandelbrot set for fifty steps.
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

static bool stays(double real, double imaginary) {
    double x = 0.0;
    double y = 0.0;
    uint32_t step = 0;
    while (step < 50) {
        if (x * x + y * y > 4.0) {
            return false;
        }
        double next = x * x - y * y + real;
        y = 2.0 * x * y + imaginary;
        x = next;
        step = step + 1;
    }
    return true;
}

int main(void) {
    uint32_t size = 128 + (uint32_t)rand() % 2;
    uint64_t inside = 0;
    uint32_t row = 0;
    while (row < size) {
        uint32_t column = 0;
        while (column < size) {
            if (stays(3.0 * (double)column / (double)size - 2.0, 2.0 * (double)row / (double)size - 1.0)) {
                inside = inside + 1;
            }
            column = column + 1;
        }
        row = row + 1;
    }
    print_number(inside);
}
