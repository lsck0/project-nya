//! Calls into another file: `release` copies small functions across nya files,
//! while clang compiles each C file alone.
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

const accumulator := scope "accumulator";

const main := fn() {
    let mut total := accumulator.Accumulator.{ sum = 0, count = 0, largest = 0 };
    let mut state: u64 = u64.(rand());
    let mut round: u32 = 0;
    while round < 200000 {
        state = accumulator.scramble(state);
        accumulator.add(&mut total, state / 65536);
        round = round + 1;
    }
    print_number(accumulator.average(total) + total.largest);
};
