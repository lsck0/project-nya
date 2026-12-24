//! Ackermann's function, deep recursion with calls as arguments.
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

const ackermann := fn(left: u64, right: u64) -> u64 {
    if left == 0 {
        return right + 1;
    }
    if right == 0 {
        return ackermann(left - 1, 1);
    }
    return ackermann(left - 1, ackermann(left, right - 1));
};

const main := fn() {
    print_number(ackermann(2, 300 + u64.(rand() % 2)));
};
