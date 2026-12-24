//! A running sum, for `main.nl` to call across files.
scope accumulator;

pub const Accumulator := struct {
    sum: u64;
    count: u64;
    largest: u64;
};

pub const scramble := fn(state: u64) -> u64 {
    return (state * 1103515245 + 12345) & 2147483647;
};

pub const add := fn(accumulator: *mut Accumulator, value: u64) {
    accumulator.sum = accumulator.sum + value;
    accumulator.count = accumulator.count + 1;
    if value > accumulator.largest {
        accumulator.largest = value;
    }
};

pub const average := fn(accumulator: Accumulator) -> u64 {
    return accumulator.sum / accumulator.count;
};
