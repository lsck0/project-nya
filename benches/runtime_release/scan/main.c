// A text scanned for its words and the longest of them, byte by byte through a slice.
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
SLICE(Text, const uint8_t);

typedef struct {
    uint64_t count;
    uint64_t longest;
} Words;

static Words words_scan(Text text) {
    Words words = {.count = 0, .longest = 0};
    uint64_t length = 0;
    uint64_t index = 0;
    while (index < text.count) {
        if (AT(text, index) == 32) {
            length = 0;
        } else {
            if (length == 0) {
                words.count = words.count + 1;
            }
            length = length + 1;
            if (length > words.longest) {
                words.longest = length;
            }
        }
        index = index + 1;
    }
    return words;
}

int main(void) {
    Bytes text = {.start = calloc(16384, 1), .count = 16384};
    uint64_t index = 0;
    while (index < text.count) {
        if ((uint32_t)rand() % 6 == 0) {
            AT(text, index) = 32;
        } else {
            AT(text, index) = 97;
        }
        index = index + 1;
    }
    uint64_t total = 0;
    uint64_t round = 0;
    while (round < 50) {
        AT(text, round) = 32;
        Words words = words_scan((Text){.start = text.start, .count = text.count});
        total = total + words.count + words.longest;
        round = round + 1;
    }
    print_number(total);
}
