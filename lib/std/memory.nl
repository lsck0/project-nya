//! Byte sizes, runs of bytes, and the ceilings: every fixed capacity in the program, ranked by how close it comes to
//! full. A module makes a number of its objects a ceiling with `context.live.capacity_set`, and registers nothing here.
scope memory;

const allocation := scope "std/allocation";
const convert := scope "std/convert";
const live := scope "std/live";
const log := scope "std/log";

pub const KIBIBYTE: u64 = 1024;
pub const MEBIBYTE: u64 = 1024 * KIBIBYTE;
pub const GIBIBYTE: u64 = 1024 * MEBIBYTE;
pub const TEBIBYTE: u64 = 1024 * GIBIBYTE;

pub const KILOBYTE: u64 = 1000;
pub const MEGABYTE: u64 = 1000 * KILOBYTE;
pub const GIGABYTE: u64 = 1000 * MEGABYTE;
pub const TERABYTE: u64 = 1000 * GIGABYTE;

/// Copies between two runs of one length that do not overlap.
pub const copy := fn(target: Slice(*mut $T), source: Slice(*T)) {
    assert target.count == source.count;
    for index in 0 .. source.count {
        target[index] = source[index];
    }
};

/// Copies `values[from]` to the run of the same length at `to`; the two may overlap.
pub const move := fn(values: Slice(*mut $T), from: Range(u64), to: u64) {
    let count := values[from].count;
    let target := values[to .. to + count];
    if to <= from.start {
        for index in 0 .. count {
            target[index] = values[from.start + index];
        }
    } else {
        for back in 1 ..= count {
            target[count - back] = values[from.end - back];
        }
    }
};

pub const fill := fn(target: Slice(*mut $T), value: T) {
    for slot in target {
        *slot = value;
    }
};

pub const is_zero := fn(bytes: Slice(*u8)) -> b8 {
    for byte in bytes {
        if *byte != 0 {
            return false;
        }
    }
    return true;
};

/// How many ceilings one report ranks.
pub const CEILINGS_MAX: u64 = 256;

/// A number with a capacity as it was when it was read. Every open object of the program with such a number is one,
/// `std/live`, whichever module made it.
pub const Ceiling := struct {
    object: live.Object = .{};
    /// Of the object's kind, `arena`, and of the number, `used`.
    kind: String = "";
    number: String = "";
    name: allocation.Name = .{};
    bound: live.Bound = .refuses;
    reading: live.Reading = .{};
};

/// Writes the fullest ceilings into `out` and returns them, fullest first. The ones full by design come after every one
/// that refuses, rings last, and equals stay in the order of the list.
pub const rank := fn(out: Slice(*mut Ceiling)) -> Slice(*mut Ceiling) {
    return ranked(
        out,
        fn(ceiling) true,
        fn(left, right) {
            let left_rank := bound_rank(left.bound);
            let right_rank := bound_rank(right.bound);
            if left_rank != right_rank {
                return left_rank < right_rank;
            }
            let left_capacity := left.reading.capacity;
            let right_capacity := right.reading.capacity;
            return is_fuller(left.reading.value, left_capacity, right.reading.value, right_capacity);
        },
    );
};

/// Logs the ceilings whose peak reached `share` of their capacity, the fullest first, 0.75 naming the ones worth
/// raising, and returns how many were full, where the next one in was refused. The ones full by design are left out.
pub const report := fn(share: f64) -> u64 {
    assert share >= 0 and share <= 1;
    let mut rows: Ceiling[CEILINGS_MAX] = .{};
    let reached := ranked(
        rows[..],
        fn[share](ceiling) ceiling.bound == .refuses and ceiling.reading.use() >= share,
        peak_before,
    );
    let mut full_count: u64 = 0;
    for row in reached {
        let is_full := row.reading.peak >= row.reading.capacity;
        if is_full {
            full_count += 1;
        }
        log.info(
            "ceiling",
            .{
                kind = row.kind,
                name = row.name.view(),
                number = row.number,
                peak = row.reading.peak,
                capacity = row.reading.capacity,
                is_full,
            },
        );
    }
    return full_count;
};

/// Fails with the fullest ceiling whose peak reached its capacity and whose name `expected` does not hold: what a
/// benchmark or a simulation ends on. The ones full by design are left out.
pub const verify := fn(expected: Slice(*String)) -> Result(void, union { reached_capacity: Ceiling; }) {
    let mut first: Ceiling[1] = .{};
    let full := ranked(
        first[..],
        fn[expected](ceiling) ceiling.bound == .refuses
            and ceiling.reading.peak >= ceiling.reading.capacity
            and not name_is_in(ceiling.name.view(), expected),
        peak_before,
    );
    if full.count > 0 {
        return .error(.reached_capacity(full[0]));
    }
};

/// How close a ceiling is to refusing now, from 0 to 1, and 0 where full is by design.
pub const Ceiling.pressure := fn(ceiling: *Ceiling) -> f64 {
    let reading := &ceiling.reading;
    if ceiling.bound != .refuses or reading.capacity == 0 {
        return 0;
    }
    return convert.round_nearest(f64, reading.value) / convert.round_nearest(f64, reading.capacity);
};

const ranked := fn(
    out: Slice(*mut Ceiling),
    $is_meant: fn(ceiling: *Ceiling) -> b8,
    $before: fn(left: *Ceiling, right: *Ceiling) -> b8,
) -> Slice(*mut Ceiling) {
    let mut written: u64 = 0;
    for resource in context.live.walk() {
        for index in 0 .. resource.kind.numbers.count {
            let reading := resource.readings[index];
            if reading.capacity == 0 or not reading.is_known {
                continue;
            }
            let number := &resource.kind.numbers[index];
            let ceiling: Ceiling = .{
                object = resource.object,
                kind = resource.kind.name,
                number = number.name,
                name = allocation.Name.of(resource.name()),
                bound = number.bound,
                reading,
            };
            if is_meant(&ceiling) {
                written = ranked_insert(out, written, ceiling, before);
            }
        }
    }
    return out[0 .. written];
};

/// Puts `row` behind every row it does not come before and drops the last one where `rows` is full, so the first
/// `written` rows stay the first in order. Returns how many there are.
pub const ranked_insert := fn(
    rows: Slice(*mut $T),
    written: u64,
    row: T,
    $before: fn(left: *T, right: *T) -> b8,
) -> u64 {
    let mut slot := written;
    while slot > 0 and before(&row, &rows[slot - 1]) limit iterations rows.count {
        slot -= 1;
    }
    if slot >= rows.count {
        return written;
    }
    let count := if written < rows.count { written + 1 } else { written };
    move(rows, slot .. count - 1, slot + 1);
    rows[slot] = row;
    return count;
};

const peak_before := fn(left: *Ceiling, right: *Ceiling) -> b8 {
    let left_capacity := left.reading.capacity;
    return is_fuller(left.reading.peak, left_capacity, right.reading.peak, right.reading.capacity);
};

const bound_rank := fn(bound: live.Bound) -> u8 {
    return switch bound {
        case .refuses: { 0 };
        case .evicts: { 1 };
        case .overwrites: { 2 };
    };
};

/// Compares two shares by cross multiplying, so no rounding decides an equal pair.
const is_fuller := fn(left: u64, left_capacity: u64, right: u64, right_capacity: u64) -> b8 {
    return u128.(left) * u128.(right_capacity) > u128.(right) * u128.(left_capacity);
};

const name_is_in := fn(name: String, names: Slice(*String)) -> b8 {
    for candidate in names {
        if *candidate == name {
            return true;
        }
    }
    return false;
};
