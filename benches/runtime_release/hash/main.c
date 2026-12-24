// An integer hash over a linear congruential generator, products that never overflow.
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

static uint64_t mix(uint64_t hash, uint64_t word) {
    uint64_t folded = ((hash ^ word) * 16777619) & 4294967295;
    return folded ^ (folded / 32768);
}

int main(void) {
    uint64_t state = (uint64_t)(uint32_t)rand();
    uint64_t hash = 2166136261;
    uint32_t round = 0;
    while (round < 200000) {
        state = (state * 1103515245 + 12345) & 2147483647;
        hash = mix(hash, state / 65536);
        round = round + 1;
    }
    print_number(hash);
}
