//! Fibonacci numbers by double recursion.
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

const fibonacci := fn(index: u32) -> u64 {
    if index < 2 {
        return u64.(index);
    }
    return fibonacci(index - 1) + fibonacci(index - 2);
};

const main := fn() {
    print_number(fibonacci(24 + (rand() % 2)));
};
