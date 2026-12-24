// Structs of 24 bytes written through pointers and read by value, signed arithmetic.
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

typedef struct Body {
    int64_t position;
    int64_t velocity;
    int64_t mass;
} Body;

static int64_t energy(Body body) {
    return body.mass * body.velocity * body.velocity + body.position;
}

static void advance(Body *body, int64_t pull) {
    body->velocity = body->velocity + pull;
    body->position = body->position + body->velocity;
}

static void attract(Body *left, Body *right) {
    if (left->position < right->position) {
        advance(left, right->mass);
        advance(right, 0 - left->mass);
    } else {
        advance(left, 0 - right->mass);
        advance(right, left->mass);
    }
}

int main(void) {
    Body first = { .position = 0 - (int64_t)((uint32_t)rand() % 4), .velocity = 0, .mass = 3 };
    Body second = { .position = (int64_t)((uint32_t)rand() % 4), .velocity = 1, .mass = 2 };
    int64_t peak = 0;
    uint64_t peaks = 0;
    uint32_t round = 0;
    while (round < 200000) {
        attract(&first, &second);
        int64_t total = energy(first) + energy(second);
        if (total > peak) {
            peak = total;
            peaks = peaks + 1;
        }
        round = round + 1;
    }
    print_number(peaks);
}
