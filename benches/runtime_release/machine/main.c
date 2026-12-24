// A state machine over a union, a tagged union in C.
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

typedef struct Event {
    enum : uint8_t { EVENT_DIGIT, EVENT_LETTER, EVENT_SPACE, EVENT_END } tag;
    union {
        uint32_t digit;
        uint32_t letter;
    };
} Event;

typedef struct Machine {
    uint32_t number;
    uint32_t numbers;
    uint32_t words;
    bool is_word;
} Machine;

static Event event_of(uint32_t code) {
    if (code < 10) {
        return (Event){ .tag = EVENT_DIGIT, .digit = code };
    }
    if (code < 26) {
        return (Event){ .tag = EVENT_LETTER, .letter = code - 10 };
    }
    if (code < 31) {
        return (Event){ .tag = EVENT_SPACE };
    }
    return (Event){ .tag = EVENT_END };
}

static void step(Machine *machine, Event event) {
    switch (event.tag) {
        case EVENT_DIGIT: {
            machine->number = (machine->number * 10 + event.digit) & 65535;
        } break;
        case EVENT_LETTER: {
            if (machine->is_word == false) {
                machine->words = machine->words + 1;
            }
            machine->is_word = true;
            machine->number = machine->number ^ event.letter;
        } break;
        case EVENT_SPACE: {
            machine->is_word = false;
        } break;
        case EVENT_END: {
            machine->numbers = machine->numbers + machine->number;
            machine->number = 0;
            machine->is_word = false;
        } break;
    }
}

int main(void) {
    Machine machine = { .number = 0, .numbers = 0, .words = 0, .is_word = false };
    uint32_t state = (uint32_t)rand() % 65536;
    uint32_t round = 0;
    while (round < 200000) {
        state = (state * 25173 + 13849) % 65536;
        step(&machine, event_of(state / 2048));
        round = round + 1;
    }
    print_number((uint64_t)machine.numbers + (uint64_t)machine.words);
}
