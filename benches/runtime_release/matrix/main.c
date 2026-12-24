// Powers of a 2 by 2 integer matrix, a struct of 32 bytes passed and returned by value.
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

static const uint64_t MODULUS = 1000000007;

typedef struct Matrix {
    uint64_t top_left;
    uint64_t top_right;
    uint64_t bottom_left;
    uint64_t bottom_right;
} Matrix;

static Matrix product(Matrix left, Matrix right) {
    return (Matrix){
        .top_left = (left.top_left * right.top_left + left.top_right * right.bottom_left) % MODULUS,
        .top_right = (left.top_left * right.top_right + left.top_right * right.bottom_right) % MODULUS,
        .bottom_left = (left.bottom_left * right.top_left + left.bottom_right * right.bottom_left) % MODULUS,
        .bottom_right = (left.bottom_left * right.top_right + left.bottom_right * right.bottom_right) % MODULUS,
    };
}

static Matrix power(Matrix base, uint64_t exponent) {
    Matrix result = { .top_left = 1, .top_right = 0, .bottom_left = 0, .bottom_right = 1 };
    Matrix square = base;
    uint64_t rest = exponent;
    while (rest != 0) {
        if (rest % 2 == 1) {
            result = product(result, square);
        }
        square = product(square, square);
        rest = rest / 2;
    }
    return result;
}

int main(void) {
    Matrix step = { .top_left = 1, .top_right = 1, .bottom_left = 1, .bottom_right = 0 };
    uint64_t start = (uint64_t)(uint32_t)rand();
    uint64_t sum = 0;
    uint64_t index = 0;
    while (index < 2000) {
        sum = (sum + power(step, start + index).top_right) % MODULUS;
        index = index + 1;
    }
    print_number(sum);
}
