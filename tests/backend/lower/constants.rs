//! Constants in read-only data, R-070, R-113, natively: each read, indexed and pointed to, what they point into, and
//! one copy of equal data.

use std::path::Path;

use super::source_run;
use crate::PROGRAM_DIRECTORY;
use crate::codegen_llvm::elf_symbols;
use harness::sim::Platform;

const READS: &str = r#"scope main;

const io := scope "std/io";

const Point := struct {
    x: u32;
    y: u32 = 2;
};

const Entry := struct {
    name: String;
    point: *Point;
    others: Slice(*Point) = .{};
    scale: f64 = 0.5;
};

const ORIGIN := Point.{ x = 1 };
const FAR: Point = point_make(40);
const NEAR: *Point = &FAR;
const ENTRIES: Entry[2] = .{ .{ name = "first", point = &ORIGIN }, .{ name = "second", point = NEAR } };
const PRIMES: u32[4] = .{ 2, 3, 5, 7 };
const LANES: f32x4 = .{ 1, 2, 3, 4 };
const SUM := PRIMES[0] + PRIMES[3];
const EMPTY: Empty = .{};
const MAYBE: ?u32 = .some(9);

const Empty := struct {};

const point_make := fn(x: u32) -> Point {
    return .{ x = x };
};

const KILO := 512 * 2;
const HOURS: u64 = 24;
const WINDOW_SECONDS: u64 = HOURS * (60 * 60);
const THIRD := 1.0 / 3.0;
const TABLE: u8[KILO * 2] = .{};

const LIST: Slice(*u32) = .{ 10, 20, 30 };
const Flag := struct {
    aliases: Slice(*String) = .{ "all", "every" };
};
const FLAG := Flag.{};

const count_of := fn(values: Slice(*u32)) -> u64 {
    return values.count;
};

const first_of := fn(values: Slice(*u32)) -> u32 {
    return *values.start;
};

const pair_of := fn(value: $T) -> Slice(*T) {
    return .{ 1, 2 };
};

const show := fn(holds: b8, name: String) {
    if not holds { io.println("WRONG"); }
    io.println(name);
};

const x_of := fn(point: *Point) -> u32 {
    return point.x;
};

const main := fn() {
    const LOCAL := Point.{ x = 8, y = 9 };
    show(ORIGIN.x == 1 and ORIGIN.y == 2 and FAR.x == 40 and LOCAL.y == 9, "fields");
    let mut total: u32 = 0;
    let mut index: u64 = 0;
    loop {
        if index == 4 { break; }
        total += PRIMES[index];
        index += 1;
    }
    show(total == 17 and SUM == 9, "elements");
    show(x_of(&LOCAL) == 8 and x_of(NEAR) == 40 and NEAR.y == 2, "pointers");
    show(ENTRIES[index - 3].point.x == 40 and ENTRIES[index - 4].point.y == 2, "graph");
    io.println(ENTRIES[1].name);
    show(ENTRIES[0].others.count == 0 and ENTRIES[1].scale == 0.5, "defaults");
    let mut copy := ORIGIN;
    copy.x = 5;
    show(copy.x == 5 and ORIGIN.x == 1, "a copy");
    show(LANES.z == 3 and (LANES + LANES).w == 8, "lanes");
    let mut sum: u32 = 0;
    for listed in 0..LIST.count {
        sum = sum + LIST[listed];
    }
    show(sum == 60, "a list");
    show(count_of(.{ 5, KILO }) == 2 and first_of(.{ 5, 6 }) == 5, "a list in a call");
    show(FLAG.aliases.count == 2 and FLAG.aliases[1].count == 5, "a list in a default");
    show(pair_of(u32.(4)).count == 2, "a list in an instance");
    let nothing := EMPTY;
    show(WINDOW_SECONDS == 86400 and WINDOW_SECONDS / HOURS == 60 * 60, "operators");
    show(THIRD * 3 == 1 and 0.1 + 0.2 == 0.3, "exact");
    let table := TABLE;
    show(table[KILO * 2 - 1] == 0, "counted");
    show(switch MAYBE { case .some(value) { value == 9 } case .none { false } }, "optional");
};
"#;

#[test]
fn constants_are_read_from_read_only_data() {
    let run = source_run("constants_read", READS.as_bytes());
    let expected = "fields\nelements\npointers\ngraph\nsecond\ndefaults\na copy\nlanes\na list\na list in a call\n\
                    a list in a default\na list in an instance\noperators\nexact\ncounted\noptional\n";
    assert_eq!((run.code, run.stdout.as_str()), (0, expected), "{}", run.stderr);
}

#[test]
fn equal_data_is_one_global() {
    let source = "scope main;\n\nconst A: u32[4] = .{ 9, 8, 7, 6 };\nconst B: u32[4] = .{ 9, 8, 7, 6 };\n\
                  const C: u32[4] = .{ 9, 8, 7, 5 };\n\n\
                  const take := fn(first: *u32[4], second: *u32[4], third: *u32[4]) {\n};\n\n\
                  const main := fn() {\n    take(&A, &B, &C);\n    take(&B, &A, &C);\n};\n";
    let run = source_run("constants_shared", source.as_bytes());
    assert_eq!(run.code, 0, "{}", run.stderr);
    let executable = Path::new(PROGRAM_DIRECTORY).join("constants_shared/out/bin/main");
    let bytes = Platform::real().files.read(&executable).expect("the executable reads");
    let is_data = |name: &str| name.starts_with("__nya_data_");
    let globals: Vec<String> =
        elf_symbols(&bytes).into_iter().map(|(name, ..)| name).filter(|name| is_data(name)).collect();
    assert_eq!(globals.len(), 2, "{globals:#?}");
}

const OUTSIDE: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const LIST: u32[2] = .{ 1, 2 };
const PAST: *u32 = meta.element(&LIST[0], 5);
const FAR: *u32 = meta.element(&LIST[0], 8589934592);
const BEFORE: *u32 = meta.element(&LIST[0], 18446744073709551615);

const main := fn() {
    let far_back: u64 = 18446744065119617024;
    let past_back: u64 = 18446744073709551611;
    if *meta.element(PAST, past_back) == 1 { io.println("past"); }
    if *meta.element(FAR, far_back) == 1 { io.println("far"); }
    if *meta.element(BEFORE, 2) == 2 { io.println("before"); }
};
"#;

/// A pointer may lie outside its storage, R-327, in a constant as anywhere, and leads back into it.
#[test]
fn a_constant_holds_a_pointer_outside_its_storage() {
    let run = source_run("constants_outside", OUTSIDE.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "past\nfar\nbefore\n"), "{}", run.stderr);
}
