//! A heap sort of random integers through a slice.
scope main;

const meta := scope "std/meta";

@c_import(.{ library = "c" }) const rand: fn() -> u32;
@c_import(.{ library = "c" }) const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
@c_import(.{ library = "c" }) const calloc: fn(count: u64, size: u64) -> *mut u64;

const print_number := fn(number: u64) {
    if number >= 10 {
        print_number(number / 10);
    }
    write(1, meta.element("0123456789".start, number % 10), 1);
};

const COUNT: u64 = 8192;

const sift := fn(values: Slice(*mut u64), first: u64, end: u64) {
    let mut parent := first;
    let mut child := parent * 2 + 1;
    while child < end {
        if child + 1 < end {
            if values[child] < values[child + 1] {
                child = child + 1;
            }
        }
        if values[parent] >= values[child] {
            return;
        }
        let held: u64 = values[parent];
        values[parent] = values[child];
        values[child] = held;
        parent = child;
        child = parent * 2 + 1;
    }
};

const sort := fn(values: Slice(*mut u64)) {
    let mut first := values.count / 2;
    while first > 0 {
        first = first - 1;
        sift(values, first, values.count);
    }
    let mut end := values.count;
    while end > 1 {
        end = end - 1;
        let held: u64 = values[0];
        values[0] = values[end];
        values[end] = held;
        sift(values, 0, end);
    }
};

const main := fn() {
    let values := Slice(*mut u64).{ start = calloc(COUNT, 8), count = COUNT };
    let mut index: u64 = 0;
    while index < COUNT {
        values[index] = u64.(rand());
        index = index + 1;
    }
    sort(values);
    let mut ordered: u64 = 1;
    index = 1;
    while index < COUNT {
        if values[index - 1] <= values[index] {
            ordered = ordered + 1;
        }
        index = index + 1;
    }
    print_number(ordered);
    print_number(values[COUNT / 2]);
};
