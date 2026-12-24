//! The sieve of Eratosthenes over a slice of bytes.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut u8;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const main := fn() {
    let count := 200000 + u64.(rand() % 2);
    let crossed := Slice(*mut u8).{ start = calloc(count, 1), count = count };
    let mut found: u64 = 0;
    let mut number: u64 = 2;
    while number < crossed.count {
        if crossed[number] == 0 {
            found = found + 1;
            let mut multiple := number * number;
            while multiple < crossed.count {
                crossed[multiple] = 1;
                multiple = multiple + number;
            }
        }
        number = number + 1;
    }
    print_number(found);
};
