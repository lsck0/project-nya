// Ackermann's function, deep recursion with calls as arguments.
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

static uint64_t ackermann(uint64_t left, uint64_t right) {
    if (left == 0) {
        return right + 1;
    }
    if (right == 0) {
        return ackermann(left - 1, 1);
    }
    return ackermann(left - 1, ackermann(left, right - 1));
}

int main(void) {
    print_number(ackermann(2, 300 + (uint64_t)((uint32_t)rand() % 2)));
}
