//! Enums, R-037: their integers and backing types, what they compare and convert to, the `switch` over one, their zero
//! and their view as bytes.

use harness::sim::Seed;

use super::super::check::{
    algebraic_checks_clean, algebraic_one_error, algebraic_reports, check_run, check_text, codes_and_lines,
    edits_apply, platform_with_std,
};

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
    let all = switch("        case .north: { 1 };\n        case .east, .south: { 2 };\n");
    programs_check(&[
        (&all, None),
        (&switch("        case Direction.north: { 1 };\n        case _: { 2 };\n"), None),
        (&switch("        case .north: { 1 };\n        case .south: { 2 };\n"), Some(("N0035", 4))),
        (&switch("        case .north, .north: { 1 };\n        case _: { 2 };\n"), None),
        (
            &switch("        case .north: { 1 };\n        case .north: { 1 };\n        case _: { 2 };\n"),
            Some(("N0036", 6)),
        ),
        (&switch("        case .west: { 1 };\n        case _: { 2 };\n"), Some(("N0037", 5))),
        (&switch("        case .north(n): { 1 };\n        case _: { 2 };\n"), Some(("N0037", 5))),
    ]);
    let platform = platform_with_std(Seed(0));
    let missing = switch("        case .north: { 1 };\n        case .south: { 2 };\n");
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
        (&switch("        case .a: { 1 };\n        case .b: { 2 };\n        case _: { 3 };\n"), None),
        (&switch("        case .a: { 1 };\n        case .b: { 2 };\n"), Some(("N0035", 5))),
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

#[test]
fn a_stated_integer_is_a_constant_of_any_integer_type() {
    let head = "const three := fn() -> u8 { return 3; };\nconst COMPUTED := three();\nconst WIDE: s64 = 300;\n";
    let declared = |values: &str| format!("{head}const E := enum {values};\n");
    programs_check(&[
        (&declared("u8 { a = COMPUTED; b = COMPUTED + 1; }"), None),
        (&declared("{ a = COMPUTED; b; }"), None),
        (&declared("s16 { a = WIDE; b; }"), None),
        (&declared("u8 { a = WIDE; }"), Some(("N0010", 6))),
        (&declared("u8 { a = 3; b = COMPUTED; }"), Some(("N0030", 6))),
    ]);
}

#[test]
fn a_count_ends_at_the_largest_integer_of_128_bits() {
    let largest = u128::MAX;
    programs_check(&[
        (&format!("const E := enum {{ a = {largest}; b = 0; c; }};\n"), None),
        (&format!("const E := enum {{\n    a = {largest};\n    b;\n    c;\n}};\n"), Some(("N0010", 5))),
        (&format!("const E := enum u128 {{\n    a = {largest};\n    b;\n}};\n"), Some(("N0010", 5))),
        ("const E := enum s128 { a = -170141183460469231731687303715884105728; b; };\n", None),
    ]);
}

/// Each use of a name that an enum in error has is no error of its own, and neither is a pattern of its constant.
#[test]
fn a_name_of_an_enum_in_error_is_silent() {
    let broken = "const E := enum u8 {\n    a = 256;\n};\n";
    programs_check(&[
        (&format!("{broken}const X := E.a;\nconst f := fn() -> E {{ return E.b; }};\n"), Some(("N0010", 4))),
        (
            &format!(
                "{broken}const X: E = .a;\nconst f := fn(value: E) -> u8 {{\n    \
                 return switch value {{ case X: {{ 1 }}; case _: {{ 2 }}; }};\n}};\n"
            ),
            Some(("N0010", 4)),
        ),
    ]);
}

#[test]
fn an_attachment_takes_no_name_an_enum_has() {
    programs_check(&[
        ("const Direction.north: Direction = .south;\n", Some(("N0030", 3))),
        ("const Direction.north := fn(way: Direction) {};\n", Some(("N0030", 3))),
        ("const Direction.from_value := fn(number: u8) -> Direction { return .north; };\n", Some(("N0030", 3))),
        ("const Direction.values := fn() -> u8 { return 3; };\n", None),
    ]);
}

#[test]
fn a_constant_of_an_enum_is_matched_by_its_value() {
    let head = "const EAST := Direction.east;\nconst turn := fn(way: Direction) -> Direction {\n    \
                return if way == .east { .south } else { .north };\n};\nconst TURNED := turn(EAST);\n\
                const Other := enum u8 { north; };\nconst OTHER := Other.north;\n";
    let switch = |parameter: &str, arms: &str| {
        format!("{head}const f := fn(way: {parameter}) -> u8 {{\n    return switch way {{\n{arms}    }};\n}};\n")
    };
    let all = "        case EAST: { 1 };\n        case TURNED: { 2 };\n        case .north: { 3 };\n";
    let nested = "        case .some(EAST), .some(TURNED): { 1 };\n        case .some(.north), .none: { 3 };\n";
    let missing = "        case EAST: { 1 };\n        case .north: { 3 };\n";
    let twice = "        case EAST: { 1 };\n        case .east: { 2 };\n        case _: { 3 };\n";
    let other = "        case OTHER: { 1 };\n        case _: { 3 };\n";
    programs_check(&[
        (&switch("Direction", all), None),
        (&switch("*Direction", all), None),
        (&switch("?Direction", nested), None),
        (&switch("Direction", missing), Some(("N0035", 11))),
        (&switch("Direction", twice), Some(("N0036", 13))),
        (&switch("Direction", other), Some(("N0009", 12))),
        (&switch("u8", other), Some(("N0009", 12))),
    ]);
}

/// A constant that needs the function whose pattern it is has one error, the cycle's.
#[test]
fn a_constant_that_needs_its_own_pattern_is_one_error() {
    let source = format!(
        "scope main;\n{DIRECTION}const FIRST := f(.north);\nconst f := fn(way: Direction) -> Direction {{\n    \
         return switch way {{ case FIRST: {{ .east }}; case _: {{ .north }}; }};\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
}

/// A value has one name in a `case`, its own, R-304, which the error's edit writes for the second.
#[test]
fn a_second_name_in_a_case_is_an_error_that_writes_the_first() {
    let source = |pattern: &str| {
        format!(
            "scope main;\n{DIRECTION}const Direction.UP: Direction = .north;\n\
             const f := fn(way: Direction) -> u8 {{\n    return switch way {{\n        case {pattern}: {{ 1 }};\n        \
             case _: {{ 2 }};\n    }};\n}};\n"
        )
    };
    let platform = platform_with_std(Seed(0));
    for second_name in [".UP", "Direction.UP"] {
        let written = source(second_name);
        let (_, _, diagnostics) = check_run(&platform, written.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [("N0037".to_owned(), 6)], "{second_name}: {diagnostics:?}");
        let fixed = edits_apply(written.as_bytes(), &diagnostics[0]);
        assert_eq!(String::from_utf8(fixed).expect("the edits write text"), source(".north"));
    }
}

/// The first value no arm takes is written with an enum's name wherever the enum stands in the scrutinee.
#[test]
fn a_missing_value_names_the_enum_inside_it() {
    let missing = |parameter: &str, arms: &str| {
        let source = format!(
            "scope main;\nconst Side := enum {{ left; right; }};\nconst Kind := enum open u8 {{ a; b; }};\n\
             const f := fn(value: {parameter}) -> u8 {{\n    return switch value {{ {arms} }};\n}};\n"
        );
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [("N0035".to_owned(), 5)], "{arms}: {diagnostics:?}");
        diagnostics[0]["message"].as_str().expect("a message").to_owned()
    };
    let pair = "case .none: { 0 }; case .some((.left, _)): { 1 }; case .some((_, .left)): { 2 };";
    assert_eq!(missing("?(Side, Side)", pair), "no arm of this `switch` takes `.some((.right, .right))`");
    let kinds = "case .some(.a), .some(.b), .none: { 0 };";
    assert_eq!(missing("?Kind", kinds), "no arm of this `switch` takes `.some(_)`");
}

/// A generic function reads the values and the enum of an integer of the enum it is called with, and of nothing else.
#[test]
fn a_generic_function_takes_an_enum_type() {
    let head = "const meta := scope \"std/meta\";\n\
                const count_of := fn(T: type) -> u64 { return meta.values(T).count; };\n\
                const same := fn(left: $T, right: T) -> b8 { return left == right; };\n";
    programs_check(&[
        (&format!("{head}const f := fn() -> u64 {{ return count_of(Direction); }};\n"), None),
        (&format!("{head}const f := fn(way: Direction) -> b8 {{ return same(way, .east); }};\n"), None),
    ]);
}

/// A name attached to an enum that is no value of it in a `case`: a function or a type names none, a constant of
/// another type is of that type, and one in error is silent.
#[test]
fn an_attached_name_that_is_no_value_is_one_error_in_a_case() {
    let head = "const Other := enum { a; };\nconst S := struct { x: u8; };\nconst three := fn() -> u8 { return 3; };\n";
    let refused = |attached: &str, error: (&str, u64)| {
        for pattern in [".e", ".e(n)", ".north, .e"] {
            let program = format!(
                "{head}const Direction.e{attached};\nconst f := fn(way: Direction) -> u8 {{\n    \
                 return switch way {{ case {pattern}: {{ 1 }}; case _: {{ 2 }}; }};\n}};\n"
            );
            programs_check(&[(&program, Some(error))]);
        }
    };
    refused(" := fn(way: Direction) -> Direction { return way; }", ("N0037", 8));
    refused(" := u32", ("N0037", 8));
    refused(" := struct { x: u8; }", ("N0037", 8));
    refused(": u8 = 3", ("N0009", 8));
    refused(" := 3", ("N0009", 8));
    refused(" := 1.5", ("N0009", 8));
    refused(" := true", ("N0009", 8));
    refused(" := \"x\"", ("N0009", 8));
    refused(" := three()", ("N0009", 8));
    refused(": S = .{ x = 1 }", ("N0009", 8));
    refused(": Other = .a", ("N0009", 8));
    refused(" := broken", ("N0008", 6));
    refused(": Absent = 3", ("N0008", 6));
}

/// The answer of a `compare` is an enum itself: the operator has no pointer to read, so one that returns a pointer
/// orders nothing.
#[test]
fn a_compare_that_returns_a_pointer_orders_nothing() {
    for result in ["*Order", "*mut Order"] {
        let program = format!(
            "const Order := enum {{ less; equal; greater; }};\n\
             const Direction.compare := fn(left: *Direction, right: *Direction) -> {result} {{\n    \
             return Direction.compare(left, right);\n}};\n\
             const f := fn(left: Direction, right: Direction) -> b8 {{\n    return left < right;\n}};\n"
        );
        programs_check(&[(&program, Some(("N0015", 8)))]);
    }
}

#[test]
fn no_value_is_named_from_value() {
    programs_check(&[("const E := enum u8 {\n    a;\n    from_value;\n};\n", Some(("N0030", 5)))]);
}

#[test]
fn a_value_called_takes_no_payload() {
    programs_check(&[
        ("const f := fn() { let way := Direction.north(); };\n", Some(("N0012", 3))),
        ("const f := fn() { let way := Direction.north(3); };\n", Some(("N0012", 3))),
        ("const f := fn(T: type) { let way := T.north(); };\nconst g := fn() { f(Direction); };\n", Some(("N0012", 3))),
    ]);
}

/// `from_value` is no unknown name: a call of it checks, and a function value of it waits for its phase.
#[test]
fn from_value_without_a_call_waits_for_its_phase() {
    for (value, expected) in [("Direction.from_value(1)", 0), ("Direction.from_value", 2)] {
        let source = format!("scope main;\n{DIRECTION}const f := fn() {{ let back := {value}; }};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (expected, 0), "{value}: {diagnostics:?}");
    }
}

#[test]
fn r037_enum_values_number_from_zero_and_convert_both_ways() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Step := enum u8 {
    first;
    jump = 5;
    after;
};

const Offset := enum s8 {
    below = -1;
    level;
};

const Code := enum open u16 {
    ok;
    missing = 404;
};

const DIRECTION_COUNT := meta.values(Direction).count;

const code_text := fn(code: Code) -> String {
    return switch code {
        case .ok: { "ok" };
        case .missing: { "missing" };
        case _: { "other" };
    };
};

const keyed := fn(key: $K) -> b8
requires K: Hashable and K: Equatable
{
    return key == key;
};

const main := fn() {
    report(meta.enum_value(Step.first) == 0, "the first value is 0");
    report(meta.enum_value(Step.jump) == 5, "= n states a value");
    report(meta.enum_value(Step.after) == 6, "a value without = n is the previous plus one");
    report(meta.enum_value(Offset.below) == -1 and meta.enum_value(Offset.level) == 0, "a signed backing type holds negatives");
    report(Direction.from_value(2) is .some(.south), "from_value finds a named value");
    report(Direction.from_value(9) is .none, "a closed enum holds only the values it lists");
    report(code_text(Code.missing) == "missing", "an open enum names its values");
    if let .some(code) := Code.from_value(500) {
        report(meta.enum_value(code) == 500 and code_text(code) == "other", "an open enum holds a value it does not name");
    } else {
        report(false, "an open enum holds a value it does not name");
    }
    report(meta.size_of(u32[DIRECTION_COUNT]) == 16, "meta.values is known while compiling");
    report(meta.values(Direction)[0] == .north and meta.values(Direction)[3] == .west, "meta.values is in declaration order");
    report(Direction.east == meta.values(Direction)[1] and Direction.east != .west, "an enum is Equatable by value");
    report(keyed(Direction.west), "an enum is Hashable by value");
};
"#;
    algebraic_reports(
        "r037_enum_values",
        source,
        &[
            "the first value is 0",
            "= n states a value",
            "a value without = n is the previous plus one",
            "a signed backing type holds negatives",
            "from_value finds a named value",
            "a closed enum holds only the values it lists",
            "an open enum names its values",
            "an open enum holds a value it does not name",
            "meta.values is known while compiling",
            "meta.values is in declaration order",
            "an enum is Equatable by value",
            "an enum is Hashable by value",
        ],
    );
}

#[test]
fn r037_enum_is_ordered_only_where_its_scope_attaches_compare() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Level := enum u8 {
    low;
    middle;
    high;
};

const Level.compare := fn(left: *Level, right: *Level) -> Order {
    let left_value := meta.enum_value(left);
    let right_value := meta.enum_value(right);
    return left_value.compare(&right_value);
};

const main := fn() {
    report(Level.low < Level.high and not (Level.high < Level.middle), "compare attached gives the order");
};
"#;
    algebraic_reports("r037_enum_order", source, &["compare attached gives the order"]);
    let unordered = "scope main;

const Direction := enum u8 {
    north;
    east;
};

const before := fn() -> b8 {
    return Direction.north < Direction.east;
};
";
    algebraic_one_error(unordered, Some("Direction.north < Direction.east"), &[], "an enum is not Ordered by itself");
    let required = "scope main;

const Direction := enum u8 {
    north;
    east;
};

const ordered := fn(first: $K, second: K) -> b8
requires K: Ordered
{
    return first < second;
};

const before := fn() -> b8 {
    return ordered(Direction.north, Direction.east);
};
";
    algebraic_one_error(
        required,
        Some("ordered(Direction.north"),
        &["Ordered"],
        "an enum without compare meets no Ordered",
    );
}

#[test]
fn r037_open_enum_states_its_type_and_values_are_non_negative_unless_signed() {
    let open = "scope main;

const Code := enum open {
    ok;
    missing = 404;
};
";
    algebraic_one_error(open, Some("enum open {"), &[], "an open enum states its backing type");
    let stated = "scope main;

const Code := enum open u16 {
    ok;
    missing = 404;
};
";
    algebraic_checks_clean(stated, "an open enum with its type");
    let negative = "scope main;

const Offset := enum u8 {
    below = -1;
    level;
};
";
    algebraic_one_error(negative, Some("below = -1"), &[], "a negative value over an unsigned backing type");
    let signed = "scope main;

const Offset := enum s8 {
    below = -1;
    level;
};
";
    algebraic_checks_clean(signed, "a negative value over a signed backing type");
}

/// A name that is no integer where an enum states a value is a mistake, whatever the constant holds; an untyped
/// character is its scalar value, R-100.
#[test]
fn a_name_of_no_integer_as_the_value_of_an_enum_is_one_error() {
    const CONSTANTS: &str = "scope main;\n\nconst C: char = 'a';\nconst D := 'a';\nconst T := \"a\";\n\
                             const F: f32 = 1.5;\nconst LESS := 1.0 < 2.0;\n";
    for name in ["C", "T", "F", "LESS"] {
        let source = format!("{CONSTANTS}const E := enum u8 {{ a = {name}; }};\n");
        let (_, found) = check_text(&source);
        assert_eq!(codes_and_lines(&found), [("N0009".to_owned(), 8)], "{name}: {found:?}");
        assert_eq!(found[0]["message"], "an enum's value is an integer", "{name}");
    }
    let source = format!("{CONSTANTS}const E := enum u8 {{ a = D; }};\n");
    assert!(check_text(&source).1.is_empty(), "an untyped character");
}
