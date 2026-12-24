// Five bodies under gravity in three dimensions, structs of floats in a slice.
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

#include <math.h>

typedef struct {
    double x;
    double y;
    double z;
    double velocity_x;
    double velocity_y;
    double velocity_z;
    double mass;
} Planet;
SLICE(Planets, Planet);

static void pull(Planet *left, Planet *right) {
    double x = left->x - right->x;
    double y = left->y - right->y;
    double z = left->z - right->z;
    double square = x * x + y * y + z * z;
    double strength = 0.01 / (square * sqrt(square));
    left->velocity_x = left->velocity_x - x * right->mass * strength;
    left->velocity_y = left->velocity_y - y * right->mass * strength;
    left->velocity_z = left->velocity_z - z * right->mass * strength;
    right->velocity_x = right->velocity_x + x * left->mass * strength;
    right->velocity_y = right->velocity_y + y * left->mass * strength;
    right->velocity_z = right->velocity_z + z * left->mass * strength;
}

static void advance(Planets planets) {
    uint64_t left = 0;
    while (left < planets.count) {
        uint64_t right = left + 1;
        while (right < planets.count) {
            pull(&AT(planets, left), &AT(planets, right));
            right = right + 1;
        }
        left = left + 1;
    }
    uint64_t index = 0;
    while (index < planets.count) {
        Planet *planet = &AT(planets, index);
        planet->x = planet->x + 0.01 * planet->velocity_x;
        planet->y = planet->y + 0.01 * planet->velocity_y;
        planet->z = planet->z + 0.01 * planet->velocity_z;
        index = index + 1;
    }
}

int main(void) {
    Planets planets = {.start = calloc(5, 56), .count = 5};
    uint64_t index = 0;
    while (index < planets.count) {
        Planet *planet = &AT(planets, index);
        planet->x = (double)((uint32_t)rand() % 100) + 100.0;
        planet->y = (double)((uint32_t)rand() % 100) + 100.0;
        planet->z = (double)((uint32_t)rand() % 100) + 100.0 * (double)index;
        planet->mass = (double)((uint32_t)rand() % 10) + 1.0;
        index = index + 1;
    }
    uint32_t round = 0;
    while (round < 2000) {
        advance(planets);
        round = round + 1;
    }
    print_number((uint64_t)((AT(planets, 0).x + 1000.0) * 1000.0));
}
