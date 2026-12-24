//! Greatest common divisors by Euclid's algorithm, nested loops.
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

const divisor_greatest := fn(first: u64, second: u64) -> u64 {
    let mut left := first;
    let mut right := second;
    while right != 0 {
        let rest := left % right;
        left = right;
        right = rest;
    }
    return left;
};

const main := fn() {
    let bound := 300 + u64.(rand() % 2);
    let mut sum: u64 = 0;
    let mut row: u64 = 1;
    while row < bound {
        let mut column: u64 = 1;
        while column < bound {
            sum = sum + divisor_greatest(row, column);
            column = column + 1;
        }
        row = row + 1;
    }
    print_number(sum);
};
