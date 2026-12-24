//! The spectral norm of an infinite matrix by the power method, its vectors in slices.
scope main;

const convert := scope "std/convert";
const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut f64;
@c_import(.{ library = "m" }) const sqrt: fn(value: f64) -> f64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const COUNT: u64 = 60;

const entry := fn(row: u64, column: u64) -> f64 {
    let corner := row + column;
    return 1.0 / convert.round_nearest(f64, corner * (corner + 1) / 2 + row + 1);
};

const multiply := fn(vector: Slice(*mut f64), result: Slice(*mut f64), transposed: b8) {
    let mut row: u64 = 0;
    while row < COUNT {
        let mut sum: f64 = 0.0;
        let mut column: u64 = 0;
        while column < COUNT {
            if transposed {
                sum = sum + entry(column, row) * vector[column];
            } else {
                sum = sum + entry(row, column) * vector[column];
            }
            column = column + 1;
        }
        result[row] = sum;
        row = row + 1;
    }
};

const dot := fn(left: Slice(*mut f64), right: Slice(*mut f64)) -> f64 {
    let mut sum: f64 = 0.0;
    let mut index: u64 = 0;
    while index < left.count {
        sum = sum + left[index] * right[index];
        index = index + 1;
    }
    return sum;
};

const main := fn() {
    let vector := Slice(*mut f64).{ start = calloc(COUNT, 8), count = COUNT };
    let between := Slice(*mut f64).{ start = calloc(COUNT, 8), count = COUNT };
    let result := Slice(*mut f64).{ start = calloc(COUNT, 8), count = COUNT };
    let mut index: u64 = 0;
    while index < COUNT {
        vector[index] = f64.(rand() % 2 + 1);
        index = index + 1;
    }
    let mut round: u32 = 0;
    while round < 10 {
        multiply(vector, between, false);
        multiply(between, result, true);
        multiply(result, between, false);
        multiply(between, vector, true);
        round = round + 1;
    }
    let norm := sqrt(dot(vector, result) / dot(result, result));
    print_number(convert.truncate(u64, norm * 1000000.0));
};
