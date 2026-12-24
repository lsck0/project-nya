//! The longest Collatz sequence below a limit.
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

const steps_count := fn(start: u64) -> u32 {
    let mut value := start;
    let mut steps: u32 = 0;
    while value != 1 {
        if value % 2 == 0 {
            value = value / 2;
        } else {
            value = value * 3 + 1;
        }
        steps = steps + 1;
    }
    return steps;
};

const main := fn() {
    let bound := 6000 + u64.(rand() % 2);
    let mut longest: u32 = 0;
    let mut longest_start: u64 = 0;
    let mut start: u64 = 1;
    while start < bound {
        let steps := steps_count(start);
        if steps > longest {
            longest = steps;
            longest_start = start;
        }
        start = start + 1;
    }
    print_number(longest_start);
};
