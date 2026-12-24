//! Primes by trial division.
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

const is_prime := fn(number: u32) -> b8 {
    let mut divisor: u32 = 2;
    while divisor * divisor <= number {
        if number % divisor == 0 {
            return false;
        }
        divisor = divisor + 1;
    }
    return true;
};

const main := fn() {
    let bound: u32 = 20000 + (rand() % 2);
    let mut count: u32 = 0;
    let mut number: u32 = 2;
    while number < bound {
        if is_prime(number) {
            count = count + 1;
        }
        number = number + 1;
    }
    print_number(u64.(count));
};
