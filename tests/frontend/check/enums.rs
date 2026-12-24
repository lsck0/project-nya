//! Enums, R-037: their integers and backing types, what they compare and convert to, the `switch` over one, their zero
//! and their view as bytes.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};

const DIRECTION: &str = "const Direction := enum u8 { north; east = 4; south; };\n";

/// Checks each program alone: the code and line of its one error, or no error.
fn programs_check(programs: &[(&str, Option<(&str, u64)>)]) {
    let platform = platform_with_std(Seed(0));
    for (program, error) in programs {
        let source = format!("scope main;\n{DIRECTION}{program}");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(code, u8::from(error.is_some()), "{program}\n{diagnostics:?}");
        let expected: Vec<(String, u64)> = error.iter().map(|(code, line)| ((*code).to_owned(), *line)).collect();
        assert_eq!(codes_and_lines(&diagnostics), expected, "{program}\n{diagnostics:?}");
    }
}

#[test]
fn an_enum_reads_its_integers_and_their_type() {
    programs_check(&[
        ("const E := enum { a; b; c = 300; d; };\n", None),
        ("const E := enum s8 { low = -128; next; high = 127; };\n", None),
        ("const E := enum s8 { a = -0; b; };\n", None),
        ("const LAST: u8 = 7;\nconst E := enum u8 { a = LAST; b; };\n", None),
        ("const E := enum u8 {};\n", None),
        ("const E := enum open u8 { a; };\n", None),
        ("const E := enum open { a; };\n", Some(("N0003", 3))),
        ("const E := enum f32 { a; };\n", Some(("N0009", 3))),
        ("const E := enum u8 {\n    a = 255;\n    b;\n};\n", Some(("N0010", 5))),
        ("const E := enum u8 {\n    a = 256;\n    b;\n};\n", Some(("N0010", 4))),
        ("const E := enum {\n    a = -1;\n};\n", Some(("N0010", 4))),
        ("const E := enum {\n    a;\n    b = 1.5;\n};\n", Some(("N0009", 5))),
        ("const E := enum u8 {\n    a = 1;\n    b = 1;\n};\n", Some(("N0030", 5))),
    ]);
}

#[test]
fn an_error_in_an_enum_is_not_repeated_at_its_uses() {
    programs_check(&[(
        "const E := enum u8 {\n    a = 256;\n};\nconst f := fn(value: E) -> b8 {\n    return value == .a;\n};\n",
        Some(("N0010", 4)),
    )]);
}

#[test]
fn a_value_is_named_after_its_enum_or_where_one_is_wanted() {
    let body = |body: &str| format!("const f := fn(way: Direction) -> Direction {{\n{body}}};\n");
    let checked = |text: &str, error: Option<(&str, u64)>| programs_check(&[(&body(text), error)]);
    checked("    return Direction.south;\n", None);
    checked("    return .south;\n", None);
    checked("    let found: Direction = if way == .north { .east } else { way };\n    return found;\n", None);
    checked("    return .west;\n", Some(("N0020", 4)));
    checked("    return Direction.west;\n", Some(("N0008", 4)));
    checked("    return .south(1);\n", Some(("N0012", 4)));
    checked("    return 4;\n", Some(("N0009", 4)));
}

#[test]
fn a_constant_attached_to_an_enum_is_a_second_name() {
    programs_check(&[
        ("const Direction.UP: Direction = .north;\nconst AGAIN: Direction = .UP;\n", None),
        ("const UP := Direction.north;\nconst AGAIN: Direction = UP;\n", None),
        ("const Direction.UP := Direction.north;\nconst AGAIN := Direction.UP;\n", None),
    ]);
}

#[test]
fn enums_compare_by_equality_and_order_only_by_their_compare() {
    let compares = |operator: &str| {
        format!("const f := fn(left: Direction, right: Direction) -> b8 {{\n    return left {operator} right;\n}};\n")
    };
    programs_check(&[
        (&compares("=="), None),
        (&compares("!="), None),
        (&compares("<"), Some(("N0015", 4))),
        ("const f := fn(way: *Direction) -> b8 {\n    return way == .north;\n};\n", None),
        ("const f := fn(way: Direction) -> b8 {\n    return .north != way;\n};\n", None),
        ("const f := fn(way: Direction) -> b8 {\n    return way == 1;\n};\n", Some(("N0015", 4))),
    ]);
}

#[test]
fn a_switch_over_a_closed_enum_names_every_value() {
    let switch =
        |arms: &str| format!("const f := fn(way: Direction) -> u8 {{\n    return switch way {{\n{arms}    }};\n}};\n");
    let all = switch("        case .north { 1 }\n        case .east, .south { 2 }\n");
    programs_check(&[
        (&all, None),
        (&switch("        case Direction.north { 1 }\n        case _ { 2 }\n"), None),
        (&switch("        case .north { 1 }\n        case .south { 2 }\n"), Some(("N0035", 4))),
        (&switch("        case .north, .north { 1 }\n        case _ { 2 }\n"), None),
        (&switch("        case .north { 1 }\n        case .north { 1 }\n        case _ { 2 }\n"), Some(("N0036", 6))),
        (&switch("        case .west { 1 }\n        case _ { 2 }\n"), Some(("N0037", 5))),
        (&switch("        case .north(n) { 1 }\n        case _ { 2 }\n"), Some(("N0037", 5))),
    ]);
    let platform = platform_with_std(Seed(0));
    let missing = switch("        case .north { 1 }\n        case .south { 2 }\n");
    let (_, _, diagnostics) = check_run(&platform, format!("scope main;\n{DIRECTION}{missing}").as_bytes());
    assert_eq!(diagnostics[0]["message"], "no arm of this `switch` takes `.east`");
}

#[test]
fn a_switch_over_an_open_enum_ends_in_a_wildcard() {
    let switch = |arms: &str| {
        format!(
            "const Kind := enum open u8 {{ a; b; }};\nconst f := fn(kind: Kind) -> u8 {{\n    \
             return switch kind {{\n{arms}    }};\n}};\n"
        )
    };
    programs_check(&[
        (&switch("        case .a { 1 }\n        case .b { 2 }\n        case _ { 3 }\n"), None),
        (&switch("        case .a { 1 }\n        case .b { 2 }\n"), Some(("N0035", 5))),
    ]);
}

#[test]
fn an_enum_converts_from_an_integer_to_an_option_and_to_its_integer() {
    let head = "const meta := scope \"std/meta\";\n";
    let body = |result: &str, body: &str| {
        format!("{head}const f := fn(way: Direction, number: u8) -> {result} {{\n    return {body};\n}};\n")
    };
    programs_check(&[
        (&body("?Direction", "Direction.from_value(number)"), None),
        (&body("Direction", "Direction.from_value(number)"), Some(("N0009", 5))),
        (&body("?Direction", "Direction.from_value()"), Some(("N0012", 5))),
        (&body("u8", "meta.enum_value(way)"), None),
        (&body("u8", "meta.enum_value(&way)"), None),
        (&body("u8", "meta.enum_value(number)"), Some(("N0009", 5))),
        (&body("u64", "meta.values(Direction).count"), None),
        (&body("u64", "meta.values(u8).count"), Some(("N0009", 5))),
    ]);
}

#[test]
fn a_compare_attached_to_an_enum_orders_it() {
    let program = |body: &str| {
        format!(
            "const Order := enum {{ less; equal; greater; }};\n\
             const Direction.compare := fn(left: *Direction, right: *Direction) -> Order {{\n    \
             return if left == right {{ .equal }} else {{ .less }};\n}};\n\
             const f := fn(left: Direction, right: *mut Direction) -> b8 {{\n    return {body};\n}};\n"
        )
    };
    for operator in ["<", "<=", ">", ">="] {
        programs_check(&[(&program(&format!("left {operator} right")), None)]);
    }
    programs_check(&[(&program("left < 1"), Some(("N0015", 8)))]);
}

#[test]
fn an_enum_has_a_zero_where_it_names_one_and_bytes_where_it_is_open() {
    let program = |declared: &str, body: &str| {
        format!(
            "const meta := scope \"std/meta\";\nconst E := {declared};\n\
             const f := fn(value: E) {{\n    let found := {body};\n}};\n"
        )
    };
    let zero = "meta.zero(E)";
    let bytes = "meta.bytes(&value)";
    programs_check(&[
        (&program("enum u8 { a; }", zero), None),
        (&program("enum open u8 { a = 1; }", zero), None),
        (&program("enum u8 { a = 1; }", zero), Some(("N0009", 6))),
        (&program("enum open u8 { a; }", bytes), None),
        (&program("enum u8 { a; }", bytes), Some(("N0009", 6))),
    ]);
}
