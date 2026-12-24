// A hash table of counts with open addressing over a slice of structs.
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

typedef struct {
    uint64_t key;
    uint64_t count;
} Slot;
SLICE(Slots, Slot);

static const uint64_t SLOTS = 4096;

static uint64_t count_add(Slots slots, uint64_t key) {
    uint64_t index = (key ^ (key / 128)) % slots.count;
    while (true) {
        Slot *slot = &AT(slots, index);
        if (slot->key == key) {
            slot->count = slot->count + 1;
            return slot->count;
        }
        if (slot->key == 0) {
            slot->key = key;
            slot->count = 1;
            return 1;
        }
        index = (index + 1) % slots.count;
    }
}

int main(void) {
    Slots slots = {.start = calloc(SLOTS, 16), .count = SLOTS};
    uint64_t most = 0;
    uint32_t round = 0;
    while (round < 100000) {
        uint64_t count = count_add(slots, (uint64_t)((uint32_t)rand() % 3000) + 1);
        if (count > most) {
            most = count;
        }
        round = round + 1;
    }
    print_number(most);
}
