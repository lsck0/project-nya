//! Powers of a 2 by 2 integer matrix, a struct of 32 bytes passed and returned by value.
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

const MODULUS: u64 = 1000000007;

const Matrix := struct {
    top_left: u64;
    top_right: u64;
    bottom_left: u64;
    bottom_right: u64;
};

const product := fn(left: Matrix, right: Matrix) -> Matrix {
    return .{
        top_left = (left.top_left * right.top_left + left.top_right * right.bottom_left) % MODULUS,
        top_right = (left.top_left * right.top_right + left.top_right * right.bottom_right) % MODULUS,
        bottom_left = (left.bottom_left * right.top_left + left.bottom_right * right.bottom_left) % MODULUS,
        bottom_right = (left.bottom_left * right.top_right + left.bottom_right * right.bottom_right) % MODULUS,
    };
};

const power := fn(base: Matrix, exponent: u64) -> Matrix {
    let mut result: Matrix = .{ top_left = 1, top_right = 0, bottom_left = 0, bottom_right = 1 };
    let mut square := base;
    let mut rest := exponent;
    while rest != 0 {
        if rest % 2 == 1 {
            result = product(result, square);
        }
        square = product(square, square);
        rest = rest / 2;
    }
    return result;
};

const main := fn() {
    let step: Matrix = .{ top_left = 1, top_right = 1, bottom_left = 1, bottom_right = 0 };
    let start := u64.(rand());
    let mut sum: u64 = 0;
    let mut index: u64 = 0;
    while index < 2000 {
        sum = (sum + power(step, start + index).top_right) % MODULUS;
        index = index + 1;
    }
    print_number(sum);
};
