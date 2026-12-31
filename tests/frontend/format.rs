//! `nya format` through `cli::run`, R-004: the one fixed style, what it keeps as written, `+check`, files whose imports
//! do not check, no options, the spelling of numbers, R-262, and every infix operator spaced on both sides, R-257, the
//! prefix, postfix and nullary `..` kept touching what spacing gave them; through its public entry, the spec's examples
//! format to a fixed point with their trees and comments unchanged, and a statement with syntax errors is left as
//! written and the rest formatted around it.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::FileId;
use frontend::format::{WIDTH_MAX, format, lines};
use frontend::syntax::parse;
use harness::sim::{Platform, Seed, SimulatedConsole};

use super::check::{check_run, function_source, platform_with_std};
use super::syntax::{CORPUS, stem_stated};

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
            case true: {
                break;
            };
            case false: {};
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
            case true: {
                break;
            };
            case false: {};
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
fn r004_format_keeps_the_padding_of_a_name() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst main := fn() {\n    let position_x := 1;\n    let size\\   _x   := 2;\n    \
assert(size_x+position\\ _x == 3);\n};\n";
    let expected = "scope main;\n\nconst main := fn() {\n    let position_x := 1;\n    let size\\   _x := 2;\n    \
assert(size_x + position\\ _x == 3);\n};\n";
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
const main := fn() {\n    io.print_missing(1+2);\n    thing.run(io.println(42));\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert!(code == 1 && !diagnostics.is_empty(), "the file does not check: {diagnostics:?}");
    let expected = "scope main;\n\nconst io := scope \"std/io\";\nconst thing := scope \"nowhere/thing\";\n\n\
const main := fn() {\n    io.print_missing(1 + 2);\n    thing.run(io.println(42));\n};\n";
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
fn r102_format_moves_a_declared_type_before_its_literal_unless_it_cannot_stand_there() {
    let rewritten = [
        ("let a: Pair = .{ x = 1 };", "let a := Pair.{ x = 1 };"),
        ("let mut a: std.List(u32) = .{};", "let mut a := std.List(u32).{};"),
        ("const a: u32[2] = .{ 1, 2 };", "const a := u32[2].{ 1, 2 };"),
        ("let a: ?Pair = ?Pair.{ x = 1 };", "let a: ?Pair = ?Pair.{ x = 1 };"),
        ("let a: Pair = .{ inner = .{ b = b } };", "let a := Pair.{ inner = .{ b } };"),
        ("let a: (?Pair)[2] = .{};", "let a := (?Pair)[2].{};"),
        ("let a: (u32, u32)[1] = .{ (1, 2) };", "let a := (u32, u32)[1].{ (1, 2) };"),
        ("let a: (*Pair)[] = .{};", "let a := (*Pair)[].{};"),
        ("let a: (Pair) = .{ x = 1 };", "let a := (Pair).{ x = 1 };"),
        ("let a: struct { x: u32; }[1] = .{ .{ x = 1 } };", "let a := struct { x: u32; }[1].{ .{ x = 1 } };"),
    ];
    let kept = [
        "let a: ?Pair = .{ x = 1 };",
        "let a: *Pair = .{ x = 1 };",
        "let a: ?Pair[2] = .{};",
        "let a: Pair = Other.{ x = 1 };",
        "let a: Pair = .{ x = 1 }.turned();",
        "let a: Pair = // why\n        .{ x = 1 };",
        "let a: Pair = make();",
    ];
    literals_format_assert(&[&rewritten[..], &kept.map(|written| (written, written))].concat());
}

#[test]
fn r102_format_shortens_a_repeated_name_only_where_it_builds() {
    literals_format_assert(&[
        ("go(.{ x = x, y = z });", "go(.{ x, y = z });"),
        ("go(.{ known = known });", "go(.{ known = known });"),
        ("let a := Pair.{ known = known };", "let a := Pair.{ known };"),
        (
            "let a := Pair.{\n        x = // why\n        x,\n    };",
            "let a := Pair.{\n        x = // why\n            x,\n    };",
        ),
        ("if a is .some(.{ known = known }) { go(); }", "if a is .some(.{ known = known }) { go(); }"),
        ("switch a { case .{ known = known, .. }: go(); };", "switch a { case .{ known = known, .. }: go(); };"),
    ]);
}

/// Formats each statement, beside a constant `known`, to the second of its pair, which then stays.
fn literals_format_assert(cases: &[(&str, &str)]) {
    let source_of =
        |statement: &str| format!("scope main;\n\nconst known := 1;\n\nconst f := fn() {{\n    {statement}\n}};\n");
    let mut wrong = Vec::new();
    for (written, expected) in cases {
        let formatted = format(source_of(written).as_bytes(), FileId(0), "main").map_err(|refusal| refusal.to_string());
        let formatted = formatted.map(|text| String::from_utf8_lossy(&text).into_owned());
        if formatted.as_ref() != Ok(&source_of(expected)) {
            wrong.push(format!("{written} gives {formatted:?}"));
        }
        let again = format(source_of(expected).as_bytes(), FileId(0), "main");
        if again.as_deref().ok() != Some(source_of(expected).as_bytes()) {
            wrong.push(format!("{expected} does not stay"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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

#[test]
fn format_spec_corpus_to_a_fixed_point() {
    for (index, snippet) in CORPUS.iter().enumerate() {
        let stem = stem_stated(snippet);
        let output = match format(snippet.as_bytes(), FileId(0), stem) {
            Ok(output) => output,
            Err(refusal) => panic!("snippet {index} is refused: {refusal}"),
        };
        assert_eq!(format(&output, FileId(0), stem).as_ref(), Ok(&output), "snippet {index} formats again");
        assert!(lines(&output).all(|line| line.text.len() <= 120 || !line.text.contains(&b',')));
        assert!(!output.windows(2).any(|pair| pair == b" \n"), "snippet {index} has trailing whitespace");
        assert_eq!(output.last(), Some(&b'\n'));
    }
}

#[test]
fn format_keeps_a_formatted_file_as_it_is() {
    let source = "//! hello\nscope main;\n\nconst io := scope \"std/io\";\n\n// The entry.\nconst main := fn() {\n    \
                  if not *ready {\n        return;\n    }\n    io.println(\"hello, world\"); // greet\n};\n";
    assert_eq!(format(source.as_bytes(), FileId(0), "main").as_deref(), Ok(source.as_bytes()));
}

#[test]
fn format_lays_out_the_core_forms() {
    let source = "scope main;\nconst Stack:=struct(T:type,capacity:u64){items:T[capacity] =.{};count:u64=0;}requires \
                  capacity>0;\nconst Stack.push:=fn(stack: *mut Stack($T,$capacity),item:T)requires stack.count<capacity{\n\
                  stack.items[stack.count]=item;\nstack.count+=1;\n};\n";
    let expected = "scope main;\nconst Stack := struct(T: type, capacity: u64) { items: T[capacity] = .{}; count: u64 = 0; } \
                    requires capacity > 0;\nconst Stack.push := fn(stack: *mut Stack($T, $capacity), item: T)\nrequires \
                    stack.count < capacity\n{\n    stack.items[stack.count] = item;\n    stack.count += 1;\n};\n";
    match format(source.as_bytes(), FileId(0), "main") {
        Ok(output) => assert_eq!(String::from_utf8_lossy(&output), expected),
        Err(refusal) => panic!("refused: {refusal}"),
    }
}

#[test]
fn format_keeps_a_statement_with_syntax_errors_as_written() {
    let source = b"scope main;\nconst a:=1;\nconst x := f(;\n";
    assert!(parse(source, FileId(0), "main").has_errors());
    let expected: &[u8] = b"scope main;\nconst a := 1;\nconst x := f(;\n";
    assert_eq!(format(source, FileId(0), "main").as_deref(), Ok(expected));
    assert_eq!(format(expected, FileId(0), "main").as_deref(), Ok(expected));
}

#[test]
fn format_keeps_the_blank_lines_a_file_starts_and_ends_with() {
    let source = b"\n\nscope t;\nconst x:=1;\n\n\n";
    let expected: &[u8] = b"\n\nscope t;\nconst x := 1;\n\n\n";
    assert_eq!(format(source, FileId(0), "t").as_deref(), Ok(expected));
}

#[test]
fn format_never_refuses_a_file_that_does_not_parse() {
    for source in
        [&b"scope main;\nconst f := fn() limit depth 8 requires x {};\n"[..], b"scope main;\nf a'c';\n", b"}}}((("]
    {
        let output = format(source, FileId(0), "main").map_err(|refusal| refusal.to_string());
        let again =
            output.as_deref().map(|output| format(output, FileId(0), "main").map_err(|refusal| refusal.to_string()));
        assert!(matches!(&again, Ok(Ok(_))), "{:?} formats: {again:?}", String::from_utf8_lossy(source));
        assert_eq!(again.ok().and_then(Result::ok), output.ok(), "formatting again keeps it");
    }
}

#[test]
fn format_writes_numbers_in_their_canonical_spelling() {
    let source = b"scope main;\nconst x := 0XffP3 + 1E9 + 0B1 + 12km;\n";
    let expected: &[u8] = b"scope main;\nconst x := 0xFFp3 + 1e9 + 0b1 + 12km;\n";
    assert_eq!(format(source, FileId(0), "main").as_deref(), Ok(expected));
}

#[test]
fn format_breaks_a_signature_at_its_parameters_before_its_result() {
    for result in ["f64[N]", "Slice(*u8)", "*Box(math.Vector(f64, 4)[N])"] {
        // One column too long up to the body's `{`.
        let name = "p".repeat(WIDTH_MAX + 1 - "const f := fn(: *f64) ->  {".len() - result.len());
        let source = format!("scope main;\nconst f := fn({name}: *f64) -> {result} {{\n    go();\n}};\n");
        let expected = format!("scope main;\nconst f := fn(\n    {name}: *f64,\n) -> {result} {{\n    go();\n}};\n");
        let output =
            format(source.as_bytes(), FileId(0), "main").unwrap_or_else(|refusal| panic!("refused: {refusal}"));
        assert_eq!(String::from_utf8_lossy(&output), expected);
        assert_eq!(format(expected.as_bytes(), FileId(0), "main").as_deref(), Ok(expected.as_bytes()));
    }
}

#[test]
fn format_breaks_a_list_whose_last_item_holds_a_block() {
    let source = b"scope main;\nconst x := run(a, fn() {\n    go();\n});\n";
    let expected: &[u8] = b"scope main;\nconst x := run(\n    a,\n    fn() {\n        go();\n    },\n);\n";
    assert_eq!(format(source, FileId(0), "main").as_deref(), Ok(expected));
    assert_eq!(format(expected, FileId(0), "main").as_deref(), Ok(expected));
}

#[test]
fn format_keeps_what_would_lex_otherwise_apart() {
    let cases: [(&[u8], &[u8]); 3] = [
        (b"scope main;\nconst a := 888. 731;\n", b"scope main;\nconst a := 888. 731;\n"),
        (b"scope main;\nconst a := pair.1.2;\n", b"scope main;\nconst a := pair.1.2;\n"),
        (b"scope main;\nconst a := x;// note\n", b"scope main;\nconst a := x; // note\n"),
    ];
    for (source, expected) in cases {
        assert_eq!(format(source, FileId(0), "main").as_deref(), Ok(expected), "{:?}", String::from_utf8_lossy(source));
    }
}

#[test]
fn format_drops_a_blank_line_after_a_pipe_and_joins_what_fits() {
    let source = b"scope main;\nconst x := a |>\n\nb;\n";
    let expected: &[u8] = b"scope main;\nconst x := a |> b;\n";
    assert_eq!(format(source, FileId(0), "main").as_deref(), Ok(expected));
}

/// Asserts that `source` parses clean and formats to `expected`, which formats to itself.
fn formatted_assert(source: &str, expected: &str) {
    assert!(!parse(source.as_bytes(), FileId(0), "main").has_errors(), "{source:?} parses");
    for input in [source, expected] {
        match format(input.as_bytes(), FileId(0), "main") {
            Ok(output) => assert_eq!(String::from_utf8_lossy(&output), expected, "from {input:?}"),
            Err(refusal) => panic!("{input:?} is refused: {refusal}"),
        }
    }
}

/// R-240, R-270: after a returned function type the clauses are the outer function's, at its line's level.
#[test]
fn format_lays_the_clauses_after_a_returned_function_type_out_as_the_outer_function_s() {
    let source = "scope main;\nconst f := fn(n: u32) -> fn(x: u32) -> u32\n    requires n > 0\n{ return g; };\n\
                  const h := fn(n: u32) -> fn(x: u32) requires n > 0 limit depth 8 {\nreturn g;\n};\n\
                  const k := fn(n: u32) -> ?fn(x: u32) -> u32 requires n > 0 { return g; };\n";
    let expected = "scope main;\nconst f := fn(n: u32) -> fn(x: u32) -> u32\nrequires n > 0\n{ return g; };\n\
                    const h := fn(n: u32) -> fn(x: u32)\nrequires n > 0\nlimit depth 8\n{\n    return g;\n};\n\
                    const k := fn(n: u32) -> ?fn(x: u32) -> u32\nrequires n > 0\n{ return g; };\n";
    formatted_assert(source, expected);
}

/// R-004, R-257: a word operator keeps the space to its operand, whatever starts it, and a prefix symbol touches it.
#[test]
fn format_spaces_not_from_every_operand_and_touches_prefix_symbols() {
    let operands = [
        "(a and b)",
        "!b",
        "-next",
        "..3",
        ".a",
        ".{}",
        "&x",
        "a",
        "\"s\"",
        "'c'",
        "1",
        "f(a)",
        "$T",
        "not b",
        "not -b",
        "not (b)",
        "fn() {}",
    ];
    for operand in operands {
        for (source, expected) in [
            (format!("not   {operand}"), format!("not {operand}")),
            (format!("a and not  {operand}"), format!("a and not {operand}")),
        ] {
            let file = |value: &str| format!("scope main;\nconst x := {value};\n");
            formatted_assert(&file(&source), &file(&expected));
        }
    }
    formatted_assert("scope main;\nconst x := not(a);\n", "scope main;\nconst x := not (a);\n");
    formatted_assert("scope main;\nconst x := if not (a) { };\n", "scope main;\nconst x := if not (a) {};\n");
    formatted_assert("scope main;\nconst x := -(a) + !(b);\n", "scope main;\nconst x := -(a) + !(b);\n");
}

/// R-004: a comment touching a symbol gets the one space every trailing comment gets, before and after a broken list
/// gains its comma.
#[test]
fn format_spaces_a_comment_touching_a_symbol_once() {
    formatted_assert(
        "scope main;\nconst v := values[1..// the rest\n];\n",
        "scope main;\nconst v := values[\n    1.. // the rest\n];\n",
    );
    formatted_assert(
        "scope main;\nconst o := OneOf(...//c\n);\n",
        "scope main;\nconst o := OneOf(\n    ..., //c\n);\n",
    );
    formatted_assert(
        "scope main;\nconst a:// the count\n u32 = 1;\n",
        "scope main;\nconst a: // the count\n    u32 = 1;\n",
    );
    formatted_assert("scope main;\nconst a := b +// c\n d;\n", "scope main;\nconst a := b + // c\n    d;\n");
}

/// R-262: a field after a member `.` and a space is one decimal integer, so joining them keeps the fields.
#[test]
fn format_joins_a_member_digit_to_its_dot() {
    formatted_assert("scope main;\nconst p := pair. 1.2;\n", "scope main;\nconst p := pair.1.2;\n");
}

/// The one form of an arm, R-046: one space after its `:`, none before it or before its `;`, and the body on the
/// `case`'s line; `name @ pattern` has a space on each side of its `@`, R-212.
#[test]
fn r046_format_writes_an_arm_in_one_form() {
    let body = |statements: &str| format!("scope main;\nconst f := fn() {{\n{statements}\n}};\n");
    formatted_assert(
        &body("switch x {\ncase   0 :1 ;\ncase 1:\nreturn;\ncase 2:{a();b();} ;\ncase _ if c  :{ };\n}"),
        &body(
            "    switch x {\n        case 0: 1;\n        case 1: return;\n        case 2: { a(); b(); };\n        case _ if c: {};\n    }",
        ),
    );
    formatted_assert(
        &body("switch x {\ncase whole@.ok(inner  @(a,b)):use(whole);\ncase _: {};\n}"),
        &body("    switch x {\n        case whole @ .ok(inner @ (a, b)): use(whole);\n        case _: {};\n    }"),
    );
    formatted_assert(&body("let whole@.{x,y}:=point;"), &body("    let whole @ .{ x, y } := point;"));
}

/// Neither form of a guard is written as the other, R-275.
#[test]
fn r275_format_keeps_a_short_if_and_one_with_braces() {
    let body = |statements: &str| format!("scope main;\nconst f := fn() {{\n{statements}\n}};\n");
    formatted_assert(
        &body("if   a==0 :return   1 ;\nif let .some(x):=y  and b:\n return x;\nif a{return 1;}"),
        &body("    if a == 0: return 1;\n    if let .some(x) := y and b: return x;\n    if a { return 1; }"),
    );
}
