// The queens puzzle over bit sets, a struct of 16 bytes passed by value down a recursion.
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

typedef struct Board {
    uint32_t full;
    uint32_t columns;
    uint32_t rising;
    uint32_t falling;
} Board;

static uint32_t solutions_count(Board board) {
    if (board.columns == board.full) {
        return 1;
    }
    uint32_t free = board.full & (board.full ^ (board.columns | (board.rising | board.falling)));
    uint32_t count = 0;
    while (free != 0) {
        uint32_t place = free ^ (free & (free - 1));
        free = free ^ place;
        Board next = {
            .full = board.full,
            .columns = board.columns | place,
            .rising = ((board.rising | place) * 2) & board.full,
            .falling = (board.falling | place) / 2,
        };
        count = count + solutions_count(next);
    }
    return count;
}

int main(void) {
    uint32_t full = 255 + 256 * ((uint32_t)rand() % 2);
    Board start = { .full = full, .columns = 0, .rising = 0, .falling = 0 };
    print_number((uint64_t)solutions_count(start));
}
