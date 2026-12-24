// Bits counted and reversed one at a time.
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

static uint64_t bits_count(uint64_t word) {
    uint64_t rest = word;
    uint64_t count = 0;
    while (rest != 0) {
        rest = rest & (rest - 1);
        count = count + 1;
    }
    return count;
}

static uint64_t bits_reverse(uint64_t word) {
    uint64_t rest = word;
    uint64_t reversed = 0;
    uint32_t place = 0;
    while (place < 32) {
        reversed = (reversed * 2) | (rest & 1);
        rest = rest / 2;
        place = place + 1;
    }
    return reversed;
}

int main(void) {
    uint64_t state = (uint64_t)(uint32_t)rand();
    uint64_t sum = 0;
    uint32_t round = 0;
    while (round < 20000) {
        state = (state * 1103515245 + 12345) & 2147483647;
        sum = sum + (bits_count(state) ^ (bits_reverse(state) & 255));
        round = round + 1;
    }
    print_number(sum);
}
