//! Constants in read-only data, R-070, R-113, natively: each read, indexed and pointed to, what they point into, and
//! one copy of equal data.

use std::path::Path;

use super::source_run;
use crate::codegen_llvm::elf_symbols;
use crate::{PROGRAM_DIRECTORY, ProgramRun, source_run_with};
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
    show(switch MAYBE { case .some(value): { value == 9 }; case .none: { false }; }, "optional");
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
    let globals = data_symbols("constants_shared");
    assert_eq!(globals.len(), 2, "{globals:#?}");
}

/// The data symbols of a program built under `name`.
fn data_symbols(name: &str) -> Vec<String> {
    let executable = Path::new(PROGRAM_DIRECTORY).join(name).join("out/bin/main");
    let bytes = Platform::real().files.read(&executable).expect("the executable reads");
    let names = elf_symbols(&bytes).into_iter().map(|(name, ..)| name);
    names.filter(|name| name.starts_with("__nya_data_")).collect()
}

/// Runs a program of `main.nl` and `other.nl` in one build mode.
fn two_files_run(name: &str, main: &str, other: &str, mode: &str) -> ProgramRun {
    let path = Path::new(PROGRAM_DIRECTORY).join(name).join("other.nl");
    Platform::real().files.write(&path, other.as_bytes()).expect("the second file writes");
    source_run_with(name, main.as_bytes(), &[mode])
}

/// `release` copies the small functions of the other file, whose blocks of data, one behind another, have indices that
/// the blocks of this file have too.
#[test]
fn a_function_of_another_file_reads_its_own_blocks() {
    let mut main = "scope main;\n\nconst io := scope \"std/io\";\nconst other := scope \"other\";\n".to_owned();
    let mut checks = String::new();
    for index in 0..24 {
        main.push_str(&format!("\nconst T{index}: u32[2] = .{{ {index}, 100 }};\n"));
        checks.push_str(&format!("    if first(&T{index}) != {index} {{ io.println(\"own {index}\"); }}\n"));
    }
    main.push_str("\nconst first := fn(table: *u32[2]) -> u32 {\n    return (*table)[0];\n};\n");
    main.push_str(&format!("\nconst main := fn() {{\n{checks}"));
    main.push_str("    if first(other.plain()) != 700 { io.println(\"copied\"); }\n");
    main.push_str("    if first(other.nested().table) != 800 { io.println(\"nested\"); }\n");
    main.push_str("    io.println(\"read\");\n};\n");
    let other = "scope other;\n\npub const Holder := struct {\n    table: *u32[2];\n};\n\n\
                 const PLAIN: u32[2] = .{ 700, 701 };\nconst INNER: u32[2] = .{ 800, 801 };\n\
                 const HOLDER := Holder.{ table = &INNER };\n\n\
                 pub const plain := fn() -> *u32[2] {\n    return &PLAIN;\n};\n\n\
                 pub const nested := fn() -> *Holder {\n    return &HOLDER;\n};\n";
    for mode in ["debug", "release"] {
        let run = two_files_run(&format!("constants_copied_{mode}"), &main, other, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "read\n"), "{mode}: {}", run.stderr);
    }
}

#[test]
fn equal_data_of_two_files_is_one_global() {
    let main = "scope main;\n\nconst other := scope \"other\";\n\nconst TABLE: u32[4] = .{ 9, 8, 7, 6 };\n\n\
                const main := fn() {\n    other.take(&TABLE);\n    other.take_own();\n};\n";
    let other = "scope other;\n\nconst TABLE: u32[4] = .{ 9, 8, 7, 6 };\n\n\
                 pub const take := fn(table: *u32[4]) {\n};\n\npub const take_own := fn() {\n    take(&TABLE);\n};\n";
    let run = two_files_run("constants_two_files", main, other, "debug");
    assert_eq!(run.code, 0, "{}", run.stderr);
    let globals = data_symbols("constants_two_files");
    assert_eq!(globals.len(), 1, "{globals:#?}");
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

const FUNCTIONS: &str = r#"scope main;

const io := scope "std/io";

@c_import(.{ symbol = "labs" }) const magnitude: fn(value: s64) -> s64;

const Operations := struct {
    in_nya: fn(value: s64) -> s64;
    in_c: fn(value: s64) -> s64;
    unnamed: fn(value: s64) -> s64;
};

const tripled := fn(value: s64) -> s64 {
    return value * 3;
};

const doubled := fn(value: s64) -> s64 {
    return value * 2;
};

const OPERATIONS := Operations.{
    in_nya = tripled,
    in_c = magnitude,
    unnamed = fn(value: s64) -> s64 { return value + 1; },
};
const DOUBLED: fn(value: s64) -> s64 = doubled;

const main := fn() {
    let below: s64 = -7;
    if OPERATIONS.in_nya(14) == 42 { io.println("nya"); }
    if OPERATIONS.in_c(below) == 7 { io.println("c"); }
    if OPERATIONS.unnamed(8) == 9 { io.println("a literal"); }
    if DOUBLED(4) == 8 { io.println("by name"); }
};
"#;

/// The program names `tripled` and `magnitude` in a constant alone, R-263: both are called through its data, the C
/// function by its adapter, whose symbol has the function type as its argument.
#[test]
fn a_constant_holds_functions_that_nothing_else_names() {
    let run = source_run("constants_functions", FUNCTIONS.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "nya\nc\na literal\nby name\n"), "{}", run.stderr);

    let executable = Path::new(PROGRAM_DIRECTORY).join("constants_functions/out/bin/main");
    let bytes = Platform::real().files.read(&executable).expect("the executable reads");
    let defined: Vec<String> =
        elf_symbols(&bytes).into_iter().filter(|(_, is_defined, _)| *is_defined).map(|(name, ..)| name).collect();
    for function in ["tripled(", "magnitude["] {
        let count = defined.iter().filter(|name| name.contains(function)).count();
        assert_eq!(count, 1, "`{function}` among {defined:#?}");
    }
}

const WALKED: &str = r#"scope main;

const io := scope "std/io";

const numbers := fn() -> u32[8] { return .{ 1, 2, 3, 4, 5, 6, 7, 8 }; };

const literal := fn() -> u32 {
    let mut total: u32 = 0;
    for n in Array(u32, 8).{ 1, 2, 3, 4, 5, 6, 7, 8 } { total = total + n; }
    return total;
};

const called := fn() -> u32 {
    let mut total: u32 = 0;
    for n in numbers() { total = total * 2 + n; }
    return total;
};

const nested := fn() -> u32 {
    let mut total: u32 = 0;
    for left in numbers() {
        for right in numbers() {
            if right > left { break; }
            if right == 3 { continue; }
            total = total + left * right;
        }
    }
    return total;
};

const sliced := fn() -> u32 {
    let mut total: u32 = 0;
    for n in numbers()[2..5] { total = total * 10 + n; }
    return total;
};

const LITERAL := literal();
const CALLED := called();
const NESTED := nested();
const SLICED := sliced();

const show := fn(constant: u32, running: u32, expected: u32, name: String) {
    if constant != expected or running != expected { io.println("WRONG"); }
    io.println(name);
};

const main := fn() {
    show(LITERAL, literal(), 36, "literal");
    show(CALLED, called(), 502, "called");
    show(NESTED, nested(), 651, "nested");
    show(SLICED, sliced(), 345, "sliced");
};
"#;

/// What a `for` walks and no local holds lasts for the whole `for`, R-185, while compiling as at run time.
#[test]
fn a_for_walks_a_temporary_to_its_end() {
    let run = source_run("walked", WALKED.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "literal\ncalled\nnested\nsliced\n"), "{}", run.stderr);
}
