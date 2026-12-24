//! The queens puzzle over bit sets, a struct of 16 bytes passed by value down a recursion.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const Board := struct {
    full: u32;
    columns: u32;
    rising: u32;
    falling: u32;
};

const solutions_count := fn(board: Board) -> u32 {
    if board.columns == board.full {
        return 1;
    }
    let mut free := board.full & (board.full ^ (board.columns | (board.rising | board.falling)));
    let mut count: u32 = 0;
    while free != 0 {
        let place := free ^ (free & (free - 1));
        free = free ^ place;
        let next: Board = .{
            full = board.full,
            columns = board.columns | place,
            rising = ((board.rising | place) * 2) & board.full,
            falling = (board.falling | place) / 2,
        };
        count = count + solutions_count(next);
    }
    return count;
};

const main := fn() {
    let full: u32 = 255 + 256 * (rand() % 2);
    let start: Board = .{ full = full, columns = 0, rising = 0, falling = 0 };
    print_number(u64.(solutions_count(start)));
};
