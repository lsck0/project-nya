//! The points of a grid that stay in the Mandelbrot set for fifty steps.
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

const stays := fn(real: f64, imaginary: f64) -> b8 {
    let mut x: f64 = 0.0;
    let mut y: f64 = 0.0;
    let mut step: u32 = 0;
    while step < 50 {
        if x * x + y * y > 4.0 {
            return false;
        }
        let next := x * x - y * y + real;
        y = 2.0 * x * y + imaginary;
        x = next;
        step = step + 1;
    }
    return true;
};

const main := fn() {
    let size := 128 + rand() % 2;
    let mut inside: u64 = 0;
    let mut row: u32 = 0;
    while row < size {
        let mut column: u32 = 0;
        while column < size {
            if stays(3.0 * f64.(column) / f64.(size) - 2.0, 2.0 * f64.(row) / f64.(size) - 1.0) {
                inside = inside + 1;
            }
            column = column + 1;
        }
        row = row + 1;
    }
    print_number(inside);
};
