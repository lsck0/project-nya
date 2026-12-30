//! What one item more of a program adds to the allocator calls of `nya check`, R-378, held to a row that only falls.
//! `calls_added` checks a program of n, 2n, n and 2n items on the calling thread, the first pair paying what a process
//! pays once, and gives the second pair's growth per item. The counts are a debug build's, its asserts' among them.

use harness::sim::Seed;
use nya_native::meter::{MeterRun, Owner};

use super::super::check::{check_run, platform_with_std};

/// A program that grows by one kind of item. An item more may add at most `calls_max` allocator calls.
struct Item {
    name: &'static str,
    program_of: fn(count: u32) -> String,
    calls_max: u64,
}

const ITEMS: &[Item] = &[
    Item { name: "a local read", program_of: |count| statements("total = total;", count), calls_max: 4 },
    Item { name: "a field read", program_of: |count| statements("total = row.size;", count), calls_max: 7 },
    Item { name: "an operator", program_of: |count| statements("total = total + total;", count), calls_max: 10 },
    Item { name: "a literal operand", program_of: |count| statements("total = total + 1;", count), calls_max: 10 },
    Item { name: "a shift", program_of: |count| statements("total = total << 1;", count), calls_max: 33 },
    Item { name: "an enum value", program_of: enum_values, calls_max: 51 },
    Item { name: "a call by name", program_of: calls_by_name, calls_max: 13 },
    Item { name: "a call of an overload", program_of: calls_of_overload, calls_max: 18 },
    Item { name: "an overload of a called name", program_of: overloads, calls_max: 484 },
    Item { name: "a method call", program_of: calls_of_method, calls_max: 21 },
    Item { name: "a constant a shape states", program_of: reads_among::<1>, calls_max: 8 },
];

/// The items a row's smaller program holds.
const ITEM_COUNT: u32 = 50;

/// The allocator calls of checking `source`, which has no error.
fn check_calls(source: &str) -> u64 {
    let platform = platform_with_std(Seed(0));
    let run = MeterRun::begin();
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let counts = run.counts();
    drop(run);
    assert_eq!((code, diagnostics.len()), (0, 0), "the program checks clean: {diagnostics:?}");
    Owner::ALL.iter().map(|&owner| counts.owner_calls(owner)).sum()
}

/// The calls each of `count` more items adds to a program of `count` items, rounded up.
fn calls_added(program_of: fn(u32) -> String, count: u32) -> u64 {
    let (small, large) = (program_of(count), program_of(2 * count));
    for warming in [&small, &large] {
        check_calls(warming);
    }
    let (few, many) = (check_calls(&small), check_calls(&large));
    let added = many.checked_sub(few).expect("twice the items make no fewer calls");
    added.div_ceil(u64::from(count))
}

/// A function over a local `row` and a `total` that repeats one statement.
fn statements(statement: &str, count: u32) -> String {
    let mut source = "scope main;\n\nconst Row := struct {\n    size: u32;\n};\n\n\
                      const sum := fn(row: Row) -> u32 {\n    let mut total: u32 = 0;\n"
        .to_owned();
    for _ in 0..count {
        source.push_str(&format!("    {statement}\n"));
    }
    source.push_str("    return total;\n};\n");
    source
}

/// An enum whose every value a function names once.
fn enum_values(count: u32) -> String {
    let mut source = "scope main;\n\nconst Shade := enum {\n".to_owned();
    (0..count).for_each(|index| source.push_str(&format!("    shade_{index} = {index};\n")));
    source.push_str("};\n\nconst last := fn() -> Shade {\n    let mut shade := Shade.shade_0;\n");
    (0..count).for_each(|index| source.push_str(&format!("    shade = Shade.shade_{index};\n")));
    source.push_str("    return shade;\n};\n");
    source
}

/// Calls of one function by its name.
fn calls_by_name(count: u32) -> String {
    let mut source = "scope main;\n\nconst next := fn(value: u32) -> u32 {\n    return value;\n};\n\n\
                      const last := fn() -> u32 {\n    let mut total: u32 = 0;\n"
        .to_owned();
    (0..count).for_each(|_| source.push_str("    total = next(total);\n"));
    source.push_str("    return total;\n};\n");
    source
}

/// Calls of a name with three overloads.
fn calls_of_overload(count: u32) -> String {
    let mut source = "scope main;\n".to_owned();
    for given in ["u32", "u64", "u16"] {
        source.push_str(&format!("\nconst next := fn(value: {given}) -> {given} {{\n    return value;\n}};\n"));
    }
    source.push_str("\nconst last := fn() -> u32 {\n    let mut total: u32 = 0;\n");
    (0..count).for_each(|_| source.push_str("    total = next(total);\n"));
    source.push_str("    return total;\n};\n");
    source
}

/// Overloads of one name, the first of them called 100 times.
fn overloads(count: u32) -> String {
    let mut source = "scope main;\n\nconst main := fn() {};\n".to_owned();
    for index in 0..count {
        source.push_str(&format!("\nconst Row{index} := struct {{\n    size: u32;\n}};\n\nconst sized := fn(row: Row{index}) -> u32 {{\n    return row.size;\n}};\n"));
    }
    source.push_str("\nconst last := fn(row: Row0) -> u32 {\n    let mut total: u32 = 0;\n");
    (0..100).for_each(|_| source.push_str("    total = sized(row);\n"));
    source.push_str("    return total;\n};\n");
    source
}

/// Calls of a function attached to a type.
fn calls_of_method(count: u32) -> String {
    let mut source = "scope main;\n\nconst Row := struct {\n    size: u32;\n};\n\n\
                      const Row.sized := fn(self: Row, more: u32) -> u32 {\n    return self.size;\n};\n\n\
                      const last := fn(row: Row) -> u32 {\n    let mut total: u32 = 0;\n"
        .to_owned();
    (0..count).for_each(|_| source.push_str("    total = row.sized(total);\n"));
    source.push_str("    return total;\n};\n");
    source
}

/// A function that reads each of `reads`, untyped constants of its type parameter, whose shape states `constants` of them.
fn shape_reads<Reads>(constants: u32, reads: Reads) -> String
where
    Reads: Iterator<Item = u32>,
{
    let mut source =
        "scope main;\n\nconst Byte := struct {\n    value: u8;\n};\n\nconst Measured := struct {};\n\n".to_owned();
    for index in 0..constants {
        source.push_str(&format!("const Measured.bits_{index}: u32;\nconst Byte.bits_{index} := {index};\n"));
    }
    source.push_str("\nconst sum := fn(T: type) -> u32\n    requires T: Measured\n{\n    let mut total: u32 = 0;\n");
    reads.for_each(|index| source.push_str(&format!("    total = T.bits_{index};\n")));
    source.push_str("    return total;\n};\n\nconst last := fn() -> u32 {\n    return sum(Byte);\n};\n");
    source
}

/// Reads of the last of `CONSTANTS` constants of a shape.
fn reads_among<const CONSTANTS: u32>(count: u32) -> String {
    shape_reads(CONSTANTS, (0..count).map(|_| CONSTANTS - 1))
}

/// One read of each constant of a shape.
fn reads_of_each(count: u32) -> String {
    shape_reads(count, 0..count)
}

#[test]
fn an_item_more_adds_no_more_calls_than_its_row() {
    let mut over = Vec::new();
    for item in ITEMS {
        let calls = calls_added(item.program_of, ITEM_COUNT);
        if calls > item.calls_max {
            over.push(format!("{} adds {calls} calls, over {}", item.name, item.calls_max));
        }
    }
    assert!(over.is_empty(), "{over:#?}");
}

/// Types that each declare a member of one name, which a function of their own reads.
fn shared_members(count: u32) -> String {
    let mut source = "scope main;\n".to_owned();
    for index in 0..count {
        source.push_str(&format!(
            "\nconst Row{index} := struct {{\n    size: u32;\n}};\n\n\
             const Row{index}.make := fn(size: u32) -> Row{index} {{\n    return .{{ size = size }};\n}};\n\n\
             const made_{index} := fn() -> Row{index} {{\n    return Row{index}.make({index});\n}};\n"
        ));
    }
    source
}

/// A program's types often share a member's name, `make` or `next`: one type more costs the same however many there are.
#[test]
fn a_type_more_costs_the_same_among_twice_the_types_with_its_members_name() {
    let once = calls_added(shared_members, ITEM_COUNT);
    let twice = calls_added(shared_members, 2 * ITEM_COUNT);
    assert!(
        twice <= once + once / 50,
        "a type more adds {once} calls to {ITEM_COUNT} types and {twice} to twice as many"
    );
}

/// A read of a shape's constant costs the same however many the shape states, the first read of each one too.
#[test]
fn a_read_of_a_shape_s_constant_costs_the_same_among_many_more_of_the_shape() {
    let (among_one, among_many) =
        (calls_added(reads_among::<1>, ITEM_COUNT), calls_added(reads_among::<64>, ITEM_COUNT));
    assert_eq!(among_one, among_many, "a read of the only constant and of the last of 64");
    let once = calls_added(reads_of_each, ITEM_COUNT);
    let twice = calls_added(reads_of_each, 2 * ITEM_COUNT);
    assert!(
        twice <= once + once / 50,
        "a constant more and its read add {once} calls to {ITEM_COUNT} of them and {twice} to twice as many"
    );
}
