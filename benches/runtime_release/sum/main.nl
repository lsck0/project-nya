//! A buffer of integers summed, the loop whose overflow check keeps LLVM from vector adds.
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
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut u64;

const COUNT: u64 = 4096;

const fill := fn(values: *mut u64, count: u64) {
    let mut index: u64 = 0;
    while index < count {
        *meta.element(values, index) = u64.(rand() % 1024);
        index = index + 1;
    }
};

const total := fn(values: *u64, count: u64) -> u64 {
    let mut sum: u64 = 0;
    let mut index: u64 = 0;
    while index < count {
        sum = sum + *meta.element(values, index);
        index = index + 1;
    }
    return sum;
};

const main := fn() {
    let values := calloc(COUNT, 8);
    fill(values, COUNT);
    let mut sum: u64 = 0;
    let mut round: u64 = 0;
    while round < 100 {
        *meta.element(values, round) = round;
        sum = sum + total(values, COUNT);
        round = round + 1;
    }
    print_number(sum);
};
