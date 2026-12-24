//! Bits counted and reversed one at a time.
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

const bits_count := fn(word: u64) -> u64 {
    let mut rest := word;
    let mut count: u64 = 0;
    while rest != 0 {
        rest = rest & (rest - 1);
        count = count + 1;
    }
    return count;
};

const bits_reverse := fn(word: u64) -> u64 {
    let mut rest := word;
    let mut reversed: u64 = 0;
    let mut place: u32 = 0;
    while place < 32 {
        reversed = (reversed * 2) | (rest & 1);
        rest = rest / 2;
        place = place + 1;
    }
    return reversed;
};

const main := fn() {
    let mut state := u64.(rand());
    let mut sum: u64 = 0;
    let mut round: u32 = 0;
    while round < 20000 {
        state = (state * 1103515245 + 12345) & 2147483647;
        sum = sum + (bits_count(state) ^ (bits_reverse(state) & 255));
        round = round + 1;
    }
    print_number(sum);
};
