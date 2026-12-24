//! An integer hash over a linear congruential generator, products that never overflow.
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

const mix := fn(hash: u64, word: u64) -> u64 {
    let folded := ((hash ^ word) * 16777619) & 4294967295;
    return folded ^ (folded / 32768);
};

const main := fn() {
    let mut state := u64.(rand());
    let mut hash: u64 = 2166136261;
    let mut round: u32 = 0;
    while round < 200000 {
        state = (state * 1103515245 + 12345) & 2147483647;
        hash = mix(hash, state / 65536);
        round = round + 1;
    }
    print_number(hash);
};
