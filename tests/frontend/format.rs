//! `nya format` through `cli::run`, R-004: the one fixed style, what it keeps as written, `+check`, files whose imports
//! do not check, no options, the spelling of numbers, R-262, and every infix operator spaced on both sides, R-257, the
//! prefix, postfix and nullary `..` kept touching what spacing gave them.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::check::{check_run, function_source, platform_with_std};

const SOURCE_PATH: &str = "/project/main.nl";
const EXIT_DIFFERENCE: u8 = 1;
const EXIT_USAGE: u8 = 2;

/// `nya format`, with `+check` when `check` holds, over `source` at `SOURCE_PATH`: the exit code and the file after.
fn format_run(platform: &Platform, source: &[u8], check: bool) -> (u8, Vec<u8>) {
    let platform = Platform { console: Arc::new(SimulatedConsole::new()), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let mut arguments = vec!["format".to_owned(), SOURCE_PATH.to_owned()];
    if check {
        arguments.push("+check".to_owned());
    }
    let code = cli::run(&arguments, &platform);
    (code, platform.files.read(Path::new(SOURCE_PATH)).expect("the file reads"))
}

/// Asserts that `nya format` writes `expected` for `source`, which is then a fixed point that `+check` accepts.
fn formats_to_assert(platform: &Platform, source: &str, expected: &str) {
    let (code, formatted) = format_run(platform, source.as_bytes(), false);
    assert_eq!(code, 0, "nya format exits 0");
    assert_eq!(String::from_utf8_lossy(&formatted), expected);
    let (code, again) = format_run(platform, &formatted, false);
    assert_eq!((code, String::from_utf8_lossy(&again)), (0, expected.into()), "formatting is idempotent");
    let (code, checked) = format_run(platform, &formatted, true);
    assert_eq!((code, checked), (0, formatted), "+check accepts the formatted file and writes nothing");
}

#[test]
fn r004_format_writes_the_one_fixed_style() {
    let platform = platform_with_std(Seed(0));
    let source = r#"scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const total := fn(count: u64) -> u64 {
  let doubled := (count*2);
      return (doubled+1);
};

const report := fn() {
    let written := write(1, "a message long enough that this call does not fit in one hundred and twenty columns\n", 84);
    let printed := write(1, "a message short enough that this call fits in one hundred and twenty columns, just\n", 83);
};

const counted := fn(count: u64) -> u64 {
    let mut index: u64 = 0;
    loop   limit iterations   count{
        switch index == count {
            case true {
                break;
            }
            case false {}
        }
        index = index+1;
    }
    return index;
};
"#;
    let expected = r#"scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const total := fn(count: u64) -> u64 {
    let doubled := (count * 2);
    return (doubled + 1);
};

const report := fn() {
    let written := write(
        1,
        "a message long enough that this call does not fit in one hundred and twenty columns\n",
        84,
    );
    let printed := write(1, "a message short enough that this call fits in one hundred and twenty columns, just\n", 83);
};

const counted := fn(count: u64) -> u64 {
    let mut index: u64 = 0;
    loop limit iterations count {
        switch index == count {
            case true {
                break;
            }
            case false {}
        }
        index = index + 1;
    }
    return index;
};
"#;
    formats_to_assert(&platform, source, expected);
}

#[test]
fn r004_format_keeps_comments_and_blank_lines_as_written() {
    let platform = platform_with_std(Seed(0));
    let source = "//! The tally.\nscope main;\n\n\n/// The count.\nconst count: u32 = 1; // one\n// Between.\n\n\
const total := fn() -> u32 {\n    // Before the return.\n\n    return (count+1); // the sum\n};\n";
    let expected = "//! The tally.\nscope main;\n\n\n/// The count.\nconst count: u32 = 1; // one\n// Between.\n\n\
const total := fn() -> u32 {\n    // Before the return.\n\n    return (count + 1); // the sum\n};\n";
    formats_to_assert(&platform, source, expected);
}

#[test]
fn r004_format_check_exits_1_on_a_difference_and_writes_nothing() {
    let platform = platform_with_std(Seed(0));
    let unformatted = b"scope main;\n\nconst total := fn(count: u64) -> u64 {\n  return (count+1);\n};\n";
    let (code, after) = format_run(&platform, unformatted, true);
    assert_eq!((code, after.as_slice()), (EXIT_DIFFERENCE, &unformatted[..]), "+check fails and leaves the file");
    let formatted = b"scope main;\n\nconst total := fn(count: u64) -> u64 {\n    return (count + 1);\n};\n";
    let (code, after) = format_run(&platform, formatted, true);
    assert_eq!((code, after.as_slice()), (0, &formatted[..]), "+check passes a formatted file");
}

#[test]
fn r004_format_runs_on_a_file_whose_imports_do_not_check() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst io := scope \"std/io\";\nconst thing := scope \"nowhere/thing\";\n\n\
const main := fn() {\n    io.print_missing(1+2);\n    thing.run(io.print_line(42));\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert!(code == 1 && !diagnostics.is_empty(), "the file does not check: {diagnostics:?}");
    let expected = "scope main;\n\nconst io := scope \"std/io\";\nconst thing := scope \"nowhere/thing\";\n\n\
const main := fn() {\n    io.print_missing(1 + 2);\n    thing.run(io.print_line(42));\n};\n";
    formats_to_assert(&platform, source, expected);
}

#[test]
fn r004_format_breaks_a_pipeline_that_does_not_fit_before_each_pipe() {
    let platform = platform_with_std(Seed(0));
    let source = r#"scope main;

const bits := scope "std/bits";
const iter := scope "std/iter";

const Slice.wounded_health := fn(entities: Slice(*Entity), threshold: u32) -> u32 {
    return entities |> iter.filter(fn[threshold](entity) entity.health < threshold) |> iter.map(fn(entity) entity.health) |> iter.sum();
};

const wall_count := fn(walls: u64) -> u64 {
    return bits.ones(walls)  |>   iter.count();
};
"#;
    let expected = r#"scope main;

const bits := scope "std/bits";
const iter := scope "std/iter";

const Slice.wounded_health := fn(entities: Slice(*Entity), threshold: u32) -> u32 {
    return entities
        |> iter.filter(fn[threshold](entity) entity.health < threshold)
        |> iter.map(fn(entity) entity.health)
        |> iter.sum();
};

const wall_count := fn(walls: u64) -> u64 {
    return bits.ones(walls) |> iter.count();
};
"#;
    formats_to_assert(&platform, source, expected);
}

#[test]
fn r004_format_puts_a_function_s_clauses_on_their_own_lines_and_every_other_clause_after_what_it_constrains() {
    let platform = platform_with_std(Seed(0));
    let source = r#"scope main;

const SCORE_MAX: u8 = 10;
const HEALTH_MAX: u32 = 100;
const TREE_DEPTH_MAX: u64 = 64;

const Score := distinct u8
requires value <= SCORE_MAX;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity] = .{};
    count: u64 = 0;
}
    requires capacity > 0 and count <= capacity;

const Stack.push := fn(stack: *mut Stack($T, $capacity), item: T) requires stack.count < capacity limit calls 1 {
    stack.items[stack.count] = item;
    stack.count += 1;
};

const Expr.evaluate := fn(expr: *Expr) -> u64 limit depth TREE_DEPTH_MAX {
    return expr.value;
};

const clamp := fn(value: s32, low: s32, high: s32) -> clamped: s32
    requires low <= high and low <= clamped and clamped <= high
    {
    return math.max(low, math.min(value, high));
};

const damage := fn() {
    let mut health: u32 = HEALTH_MAX
        requires health <= HEALTH_MAX;
    health -= 30;
};
"#;
    let expected = r#"scope main;

const SCORE_MAX: u8 = 10;
const HEALTH_MAX: u32 = 100;
const TREE_DEPTH_MAX: u64 = 64;

const Score := distinct u8 requires value <= SCORE_MAX;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity] = .{};
    count: u64 = 0;
} requires capacity > 0 and count <= capacity;

const Stack.push := fn(stack: *mut Stack($T, $capacity), item: T)
requires stack.count < capacity
limit calls 1
{
    stack.items[stack.count] = item;
    stack.count += 1;
};

const Expr.evaluate := fn(expr: *Expr) -> u64
limit depth TREE_DEPTH_MAX
{
    return expr.value;
};

const clamp := fn(value: s32, low: s32, high: s32) -> clamped: s32
requires low <= high and low <= clamped and clamped <= high
{
    return math.max(low, math.min(value, high));
};

const damage := fn() {
    let mut health: u32 = HEALTH_MAX requires health <= HEALTH_MAX;
    health -= 30;
};
"#;
    formats_to_assert(&platform, source, expected);
}

#[test]
fn r004_format_takes_no_style_options() {
    let platform = platform_with_std(Seed(0));
    let unformatted = b"scope main;\n\nconst total := fn(count: u64) -> u64 {\n  return (count+1);\n};\n";
    let formatted = b"scope main;\n\nconst total := fn(count: u64) -> u64 {\n    return (count + 1);\n};\n";
    let (code, after) = format_run(&platform, unformatted, false);
    assert_eq!((code, after.as_slice()), (0, &formatted[..]), "nya format with no options formats the file");
    let options: &[&[&str]] = &[&["-indent", "2"], &["-width", "100"], &["+tabs"], &["-style", "compact"]];
    for option in options {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform.clone() };
        platform.files.write(Path::new(SOURCE_PATH), unformatted).expect("the simulated file system writes");
        let mut arguments = vec!["format".to_owned(), SOURCE_PATH.to_owned()];
        arguments.extend(option.iter().map(|word| (*word).to_owned()));
        let code = cli::run(&arguments, &platform);
        let shown = option.join(" ");
        assert_eq!(code, EXIT_USAGE, "nya format {shown} is a usage error");
        let after = platform.files.read(Path::new(SOURCE_PATH)).expect("the file reads");
        assert_eq!(after, unformatted, "nya format {shown} writes nothing");
        let error = String::from_utf8_lossy(&console.error()).into_owned();
        let name = option[0].trim_start_matches(['-', '+']);
        assert!(error.contains(name), "nya format {shown} names the flag it does not take: {error}");
    }
}

#[test]
fn r262_format_writes_hex_digits_uppercase_and_prefixes_and_exponents_lowercase() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst mask: u32 = 0Xff_ab;\nconst mixed: u32 = 0xaBcD;\nconst twelve: u8 = 0X1.8P3;\n\
const wide: u32 = 0xa.bP4;\nconst octal: u32 = 0O17;\nconst binary: u32 = 0B1010;\nconst big: u64 = 1E9;\n\
const small: u64 = 2.5E3;\n";
    let expected = "scope main;\n\nconst mask: u32 = 0xFF_AB;\nconst mixed: u32 = 0xABCD;\nconst twelve: u8 = 0x1.8p3;\n\
const wide: u32 = 0xA.Bp4;\nconst octal: u32 = 0o17;\nconst binary: u32 = 0b1010;\nconst big: u64 = 1e9;\n\
const small: u64 = 2.5e3;\n";
    formats_to_assert(&platform, source, expected);
}

#[test]
fn r257_format_spaces_every_infix_operator_on_both_sides() {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console, ..platform };
    let path = "/project/main.nl";
    let parameters = "values: u32[4], left: u32, right: u32, flag: b8";
    let source = function_source(
        parameters,
        "b8",
        "values[1..].count+values[..3].count==values[..].count and left+right*2==left and flag",
    );
    platform.files.write(Path::new(path), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["format", path].map(str::to_owned), &platform);
    assert_eq!(code, 0, "nya format exits 0");
    let formatted = platform.files.read(Path::new(path)).expect("the file reads");
    let expected = function_source(
        parameters,
        "b8",
        "values[1..].count + values[..3].count == values[..].count and left + right * 2 == left and flag",
    );
    assert_eq!(
        String::from_utf8_lossy(&formatted),
        expected,
        "infix runs spaced, the postfix `1..`, prefix `..3` and nullary `..` unchanged"
    );
}
