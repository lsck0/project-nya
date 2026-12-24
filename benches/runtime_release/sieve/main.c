// The sieve of Eratosthenes over a slice of bytes.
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

SLICE(Bytes, uint8_t);

int main(void) {
    uint64_t count = 200000 + (uint64_t)((uint32_t)rand() % 2);
    Bytes crossed = {.start = calloc(count, 1), .count = count};
    uint64_t found = 0;
    uint64_t number = 2;
    while (number < crossed.count) {
        if (AT(crossed, number) == 0) {
            found = found + 1;
            uint64_t multiple = number * number;
            while (multiple < crossed.count) {
                AT(crossed, multiple) = 1;
                multiple = multiple + number;
            }
        }
        number = number + 1;
    }
    print_number(found);
}
