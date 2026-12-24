//! A product of two square matrices of floats, held row by row in slices.
scope main;

const convert := scope "std/convert";
const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut f64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const SIZE: u64 = 64;

const fill := fn(matrix: Slice(*mut f64)) {
    let mut index: u64 = 0;
    while index < matrix.count {
        matrix[index] = f64.(rand() % 16);
        index = index + 1;
    }
};

const product := fn(left: Slice(*f64), right: Slice(*f64), result: Slice(*mut f64)) {
    let mut row: u64 = 0;
    while row < SIZE {
        let mut column: u64 = 0;
        while column < SIZE {
            let mut sum: f64 = 0.0;
            let mut inner: u64 = 0;
            while inner < SIZE {
                sum = sum + left[row * SIZE + inner] * right[inner * SIZE + column];
                inner = inner + 1;
            }
            result[row * SIZE + column] = sum;
            column = column + 1;
        }
        row = row + 1;
    }
};

const main := fn() {
    let left := Slice(*mut f64).{ start = calloc(SIZE * SIZE, 8), count = SIZE * SIZE };
    let right := Slice(*mut f64).{ start = calloc(SIZE * SIZE, 8), count = SIZE * SIZE };
    let result := Slice(*mut f64).{ start = calloc(SIZE * SIZE, 8), count = SIZE * SIZE };
    fill(left);
    fill(right);
    product(left, right, result);
    let mut trace: f64 = 0.0;
    let mut row: u64 = 0;
    while row < SIZE {
        trace = trace + result[row * SIZE + row];
        row = row + 1;
    }
    print_number(convert.truncate(u64, trace));
};
