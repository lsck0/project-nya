//! `meta.zero`, `meta.default` and `meta.bytes`, R-117, R-331: what has each, and what each refusal names as its cause.

use frontend::diagnostic::Code;
use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std, position};
use super::depth::{checked, program, relayed};

const TYPES: &str = "scope main;

const meta := scope \"std/meta\";

const Plain := struct {
    left: u32;
    right: u16[2];
};

const Padded := struct {
    small: u8;
    large: u32;
};

const Named := struct {
    name: String;
    count: u32;
};

const Shape := union {
    dot;
    circle: f32;
};

const Flagged := struct {
    flag: b8;
};
";

/// The code, exit code and diagnostics of a function holding `statement` over the types above.
fn statement_run(statement: &str) -> (u8, Vec<serde_json::Value>) {
    let source = format!(
        "{TYPES}\nconst f := fn(plain: Plain, padded: Padded, flagged: Flagged, shape: Shape) {{\n    \
         let mut kept := plain;\n    {statement}\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

#[test]
fn zeros_defaults_and_bytes_of_the_types_that_have_them() {
    for statement in [
        "let zero := meta.zero(Plain[4]);",
        "let zero := meta.zero(f64x4x4);",
        "let zero: b8 = meta.zero(b8);",
        "let zero := meta.zero(Padded);",
        "let empty: String = meta.default(String);",
        "let absent: ?Named = meta.default(?Named);",
        "let present: ?u32 = .{};",
        "let bytes: Slice(*u8) = meta.default(Slice(*u8));",
        "let bytes: Slice(*u8)[2] = .{};",
        "let bytes: ?Slice(*mut u8) = .{};",
        "let names: String[3] = .{};",
        "let bytes: Slice(*u8) = meta.bytes(&plain);",
        "let bytes: Slice(*mut u8) = meta.bytes_mut(&mut kept);",
        "let bytes: Slice(*u8) = meta.bytes(&mut kept);",
        "let size: u64 = meta.size_of(Padded) + meta.align_of(Shape);",
    ] {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
    }
}

#[test]
fn a_type_without_a_zero_a_default_or_bytes_is_one_error_that_names_the_cause() {
    for (statement, what) in [
        ("let zero := meta.zero(*u32);", "`*u32` has no zero: it is never null"),
        ("let zero := meta.zero(Named[2]);", "has no zero: `*u8` in it is never null"),
        ("let zero := meta.zero(Shape);", "`Shape` has no zero: it is a union"),
        ("let value := meta.default(Named);", "`Named` has neither a declared default nor a zero"),
        ("let value: ?Shape = .{};", "`Shape` has neither a declared default nor a zero"),
        ("let bytes := meta.bytes(&padded);", "it has 3 bytes of padding"),
        ("let bytes := meta.bytes(&flagged);", "`b8` in it takes only the patterns of `false` and `true`"),
        (
            "let flags := meta.zero(b8x4); let bytes := meta.bytes(&flags);",
            "it takes only the patterns of `false` and `true`",
        ),
        ("let bytes := meta.bytes(&shape);", "it is a union, whose tag"),
        ("let bytes := meta.bytes_mut(&kept);", "expected a `*mut` pointer, found `*Plain`"),
    ] {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (1, 1), "{statement}: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert_eq!(diagnostics[0]["code"], "N0009", "{statement}: {message}");
        assert!(message.contains(what), "{statement}: {message}");
    }
}

/// A type that holds itself has the one error of its declaration, whatever a body asks of it.
#[test]
fn a_type_that_holds_itself_is_the_one_error() {
    for (field, statement) in [
        ("held: Loop;", "let zero := meta.zero(Loop);"),
        ("held: Loop;", "let value := meta.default(Loop[2]);"),
        ("held: Loop = .{};", "let value: Loop = .{};"),
        ("held: Loop;", "let bytes := meta.bytes(given);"),
        ("held: Loop;", "let size := meta.size_of(Loop);"),
    ] {
        let source = format!(
            "{TYPES}\nconst Loop := struct {{\n    {field}\n}};\n\nconst f := fn(given: *Loop) {{\n    {statement}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{field} {statement}: {diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], Code::NeedsItself.to_string(), "{field} {statement}: {diagnostics:?}");
    }
}

/// A type past the largest size is one error wherever a value or a view of one is asked for, R-330.
#[test]
fn a_type_past_the_largest_size_is_one_error() {
    for statement in [
        "let zero := meta.zero(u8[2305843009213693952]);",
        "let value := meta.default(u8[2305843009213693952]);",
        "let bytes := meta.bytes(large);",
        "let size := meta.size_of(u8[2305843009213693952]);",
        "let align := meta.align_of(u8[2305843009213693952]);",
    ] {
        let source = format!("{TYPES}\nconst f := fn(large: *u8[2305843009213693952]) {{\n    {statement}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{statement}: {diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], Code::TypeTooLarge.to_string(), "{statement}: {diagnostics:?}");
    }
}

/// A pointer to a type past the largest size is no error until something reaches a part of what it points to, steps over
/// it or gives it to a generic function, whose own body then has none, R-330.
#[test]
fn a_part_of_a_type_past_the_largest_size_is_one_error_behind_a_pointer() {
    let declarations = "const Large := struct(T: type) {\n    items: T[18446744073709551615];\n    last: u8;\n};\n\n\
                        const Either := union(T: type) {\n    items: T[18446744073709551615];\n    none;\n};\n";
    let generics = "const last_read := fn(large: $P) -> u8 {\n    return large.last;\n};\n\n\
                    const passed := fn(large: $P) -> u8 {\n    return last_read(large);\n};\n\n\
                    const own_read := fn(large: *Large($T)) -> u8 {\n    return large.last;\n};\n";
    for (statement, errors) in [
        ("let kept := large;", 0),
        ("let item := plain[1];", 1),
        ("let last := large.last;", 1),
        ("large.last = 3;", 1),
        ("let last := &large.last;", 1),
        ("let item := large.items[1];", 1),
        ("let next := meta.element(large, 1);", 1),
        ("let taken := many[1..];", 1),
        ("let last := passed(large);", 1),
        ("let last := own_read(large);", 1),
        ("switch either { case .items: { }; case .none: { }; }", 1),
    ] {
        let source = format!(
            "{TYPES}\n{declarations}\n{generics}\nconst f := fn(large: *mut Large(u8), many: Slice(*Large(u8)), \
             either: *Either(u8), plain: *u8[18446744073709551615]) {{\n    {statement}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (u8::from(errors > 0), errors), "{statement}: {diagnostics:?}");
        let codes = diagnostics.iter().all(|diagnostic| diagnostic["code"] == Code::TypeTooLarge.to_string());
        assert!(codes, "{statement}: {diagnostics:?}");
    }
    let big = "const Big := struct(T: type) { a: T[1048576]; last: u8; };\n\
               const Box := struct(T: type) { value: ?*T; last: u8; };\n\
               const Pair := struct(T: type) { left: T; right: ?*Pair(T); };\n\
               const Use := struct(T: type) { inner: ?*Pair(Box(T)); left: T; };\n\
               const List := struct(T: type) { items: Slice(*mut T); };\n\
               const Entry := struct(K: type, V: type) { key: K; value: V; };\n\
               const Map := struct(K: type, V: type) { entries: List(Entry(K, V)); count: u64; };\n\
               const Turn := struct(X: type, Y: type, Z: type) { next: ?*Turn(Y, Z, X); item: X; };\n\
               const First := struct(T: type) { next: ?*Second(Box(T)); item: T; };\n\
               const Second := struct(T: type) { next: ?*Third(Box(T)); item: T; };\n\
               const Third := struct(T: type) { item: T; };\n\
               const Tag := struct(T: type) { last: u8; };";
    for ([taken, given, read], errors) in [
        (["$P", "?*D", "if let .some(held) := deep { return held.last; }"], 1),
        (["?*Big($T)", "?*D", "if let .some(held) := deep { return held.last; }"], 1),
        (["**Big($T)", "**D", "let held := *deep; if held.last > 0 { return 1; }"], 1),
        (["$P", "(*D, u8)", "let (held, _) := deep; if held.last > 0 { return 1; }"], 1),
        (["Slice(*Big($T))", "Slice(*D)", "if deep[0].last > 0 { return 1; }"], 1),
        (["(*Big($T))[2]", "(*D)[2]", "if deep[0].last > 0 { return 1; }"], 1),
        (["$P", "Pair(*D)", "if deep.left.last > 0 { return 1; }"], 1),
        (["$P", "Use(*D)", "if deep.left.last > 0 { return 1; }"], 1),
        (["$P", "*Map(u64, *D)", "if deep.entries.items[0].value.last > 0 { return 1; }"], 1),
        (
            [
                "$P",
                "*Map(u8, *Map(u8, *Map(u8, *D)))",
                "if deep.entries.items[0].value.entries.items[0].value.entries.items[0].value.last > 0 { return 1; }",
            ],
            1,
        ),
        (
            [
                "$P",
                "*Map(u64, *Map(u8, *Map(u64, *D)))",
                "if deep.entries.items[0].value.entries.items[0].value.entries.items[0].value.last > 0 { return 1; }",
            ],
            1,
        ),
        (
            [
                "$P",
                "*Turn(u8, Box(u8), *D)",
                "if let .some(b) := deep.next { if let .some(c) := b.next { return c.item.last; } }",
            ],
            1,
        ),
        (["$P", "*First(*D)", "if let .some(b) := deep.next { if let .some(c) := b.next { return c.item.last; } }"], 1),
        (["fn() -> *Big($T)", "fn() -> *D", "if deep().last > 0 { return 1; }"], 1),
        (["$P", "Tag(D)", "if deep.last > 0 { return 1; }"], 0),
    ] {
        let program =
            program(&format!("{big}\n{}", relayed(taken, &given.replace('D', "Big(Big(Big(Big(u8))))"), read)), "");
        let checked = checked(&program);
        let expected = vec![(Code::TypeTooLarge.to_string(), "outer".to_owned()); errors];
        assert_eq!(checked.errors, expected, "{taken} {given}: {:?}", checked.messages);
    }
}

/// A call through a function value or a literal with captures names no instance, so the body that takes the value has the
/// error, R-330.
#[test]
fn a_part_of_a_type_past_the_largest_size_is_one_error_behind_a_function_value() {
    let declarations = "const Large := struct(T: type) {\n    items: T[18446744073709551615];\n    last: u8;\n};\n\n\
                        const Held := struct {\n    large: *Large(u8);\n};\n\n\
                        const own_read := fn(large: *Large($T)) -> u8 {\n    return large.last;\n};\n";
    let bodies = ["let chosen := step;\n    return chosen(held.large);", "return step(held.large);"];
    let steps = ["own_read", "fn[more](large: *Large(u8)) -> u8 { return large.last + more; }"];
    for body in bodies {
        for step in steps {
            let source = format!(
                "{TYPES}\n{declarations}\nconst run := fn(held: *Held, $step: fn(large: *Large(u8)) -> u8) -> u8 {{\n    \
                 {body}\n}};\n\nconst outer := fn(held: *Held, more: u8) -> u8 {{\n    return run(held, {step});\n}};\n"
            );
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{body} {step}: {diagnostics:?}");
            assert_eq!(diagnostics[0]["code"], Code::TypeTooLarge.to_string(), "{body} {step}: {diagnostics:?}");
        }
    }
}

/// A literal brings what it captures to each function it is passed to, so the function that writes it has the one error.
#[test]
fn a_part_of_a_type_past_the_largest_size_is_one_error_behind_a_capture() {
    let declarations = "const Large := struct(T: type) {\n    items: T[18446744073709551615];\n    last: u8;\n};\n\n\
                        const run := fn($step: fn(more: u8) -> u8) -> u8 {\n    return step(1);\n};\n\n\
                        const relay := fn($step: fn(more: u8) -> u8) -> u8 {\n    return run(step);\n};\n";
    for called in ["run", "relay"] {
        let source = format!(
            "{TYPES}\n{declarations}\nconst outer := fn(large: *Large(u8)) -> u8 {{\n    \
             return {called}(fn[large](more: u8) -> u8 {{ return large.last + more; }});\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{called}: {diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], Code::TypeTooLarge.to_string(), "{called}: {diagnostics:?}");
    }
}

/// A default's own mistake stands beside the cycle it is part of, R-142.
#[test]
fn a_default_of_a_cycle_keeps_its_other_error() {
    let source = format!(
        "{TYPES}\nconst Alone := struct {{\n    size: u32 = Alone.{{}}.size + missing;\n}};\n\nconst f := fn() {{}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let mut codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    codes.sort();
    assert_eq!((code, codes), (1, vec!["N0008".to_owned(), "N0041".to_owned()]), "{diagnostics:?}");
}

/// So does a generic struct's, which only the literal that takes it reports.
#[test]
fn a_generic_default_of_a_cycle_keeps_its_other_error() {
    let source = format!(
        "{TYPES}\nconst Over := struct(T: type) {{\n    size: u32 = Over(u16).{{}}.size + missing;\n    held: ?T = .none;\n}};\n\n\
         const f := fn() {{\n    let value: Over(u32) = .{{}};\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let mut codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    codes.sort();
    assert_eq!((code, codes), (1, vec!["N0008".to_owned(), "N0041".to_owned()]), "{diagnostics:?}");
}

/// Defaults that build each other are one error, at the field with the smallest key among the structs that are not
/// generic, and naming each step, R-198; a cycle of generic structs alone is one where a literal takes the default.
#[test]
fn defaults_that_build_each_other_are_one_error() {
    let (first, second) = ("First.{}.left", "Second.{}.right");
    let pair = format!(
        "const Second := struct {{\n    right: u32 = {first};\n}};\n\n\
         const First := struct {{\n    left: u32 = {second};\n}};\n"
    );
    let pair_needs = "`First.left` needs `Second.right`, `Second.right` needs `First.left`";
    let generic = "const Over := struct(T: type) {\n    right: u32 = Whole.{}.left;\n    held: ?T = .none;\n};\n\n\
                   const Whole := struct {\n    left: u32 = Over(u8).{}.right;\n};\n";
    let generic_needs = "`Whole.left` needs `Over.right`, `Over.right` needs `Whole.left`";
    let alone = "const Over := struct(T: type) {\n    right: u32 = Over(u16).{}.right;\n    held: ?T = .none;\n};\n";
    for (declared, body, primary, needs) in [
        (pair.as_str(), "", second, pair_needs),
        (pair.as_str(), "let value: First = .{};", second, pair_needs),
        (pair.as_str(), "let value := meta.default(Second[2]);", second, pair_needs),
        (
            "const Alone := struct {\n    size: u32 = Alone.{}.size;\n};\n",
            "",
            "Alone.{}.size",
            "`Alone.size` needs `Alone.size`",
        ),
        (generic, "", "Over(u8).{}", generic_needs),
        (generic, "let value: Over(u32) = .{};", "Over(u8).{}", generic_needs),
        (alone, "let value: Over(u32) = .{};", ".{};\n}", "`Over.right` needs `Over.right`"),
    ] {
        let source = format!("{TYPES}\n{declared}\nconst f := fn() {{\n    {body}\n}};\n");
        for seed in 0..4 {
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(seed)), source.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{declared} {body}: {diagnostics:?}");
            assert_eq!(diagnostics[0]["code"], Code::NeedsItself.to_string(), "{declared} {body}: {diagnostics:?}");
            let message = diagnostics[0]["message"].as_str().unwrap_or_default();
            assert!(message.contains(needs), "{declared} {body}: {message}");
            let (line, _) = position(source.as_bytes(), primary);
            assert_eq!(codes_and_lines(&diagnostics)[0].1, line, "{declared} {body}: {diagnostics:?}");
        }
    }
}
