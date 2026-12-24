// Fibonacci numbers by double recursion.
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

static uint64_t fibonacci(uint32_t index) {
    if (index < 2) {
        return (uint64_t)index;
    }
    return fibonacci(index - 1) + fibonacci(index - 2);
}

int main(void) {
    print_number(fibonacci(24 + ((uint32_t)rand() % 2)));
}
