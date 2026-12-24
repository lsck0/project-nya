// Primes by trial division.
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

static bool is_prime(uint32_t number) {
    uint32_t divisor = 2;
    while (divisor * divisor <= number) {
        if (number % divisor == 0) {
            return false;
        }
        divisor = divisor + 1;
    }
    return true;
}

int main(void) {
    uint32_t bound = 20000 + ((uint32_t)rand() % 2);
    uint32_t count = 0;
    uint32_t number = 2;
    while (number < bound) {
        if (is_prime(number)) {
            count = count + 1;
        }
        number = number + 1;
    }
    print_number((uint64_t)count);
}
