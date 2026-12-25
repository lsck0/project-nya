//! Literals of declared types: the values a list fills, and what one says that nothing gives a type or names no field.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};
use super::indexing::assert_refused;

const TYPES: &str = "scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\n\
    const Shade := union {\n    dark;\n    light: u32;\n};\n\n";

/// The one diagnostic of `TYPES` and a function holding `statement`, on its line.
fn statement_error(statement: &str) -> serde_json::Value {
    let source = format!("{TYPES}const f := fn(first: u32) {{\n    {statement}\n}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{statement}: {diagnostics:?}");
    let found = codes_and_lines(&diagnostics);
    assert_eq!(found.iter().map(|(_, line)| *line).collect::<Vec<_>>(), [14], "{statement}: {diagnostics:?}");
    diagnostics[0].clone()
}

#[test]
fn a_list_fills_an_array_with_as_many_values_of_its_element() {
    let source = format!(
        "{TYPES}const f := fn(first: u32) {{\n    let bare: u32[2] = .{{ first, first }};\n    \
         let grid: u32[2][2] = .{{ .{{ 1, 2 }}, .{{ 3, first }} }};\n    \
         let points: Point[1] = .{{ .{{ x = first, y = 2 }} }};\n    let typed := f32[2].{{ 1.0, -0.5 }};\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "R-118, R-280: {diagnostics:?}");
    for (statement, what) in [
        ("let wrong: u32[3] = .{ 1, 2 };", "`Array(u32, 3)` holds 3 values, given 2"),
        ("let wrong: u32[1] = .{ 1, 2 };", "`Array(u32, 1)` holds 1 values, given 2"),
        ("let wrong: u8[2] = .{ 1, 300 };", "out of the range of `u8`"),
        ("let wrong: u32[2] = .{ 1, true };", "expected `u32`, found `b8`"),
    ] {
        let message = statement_error(statement)["message"].as_str().unwrap_or_default().to_owned();
        assert!(message.contains(what), "{statement}: {message}");
    }
}

#[test]
fn a_literal_nothing_gives_a_type_offers_the_type_that_fits_it() {
    for (statement, edit) in [
        ("let value := .{ x = 1, y = first };", Some("Point")),
        ("let value := .dark;", Some("Shade")),
        ("let value := .light(3);", Some("Shade")),
        ("let value := .{ 1, first };", Some("(1, first)")),
        ("let value := .{ z = 1 };", None),
        ("let value := .missing;", None),
        ("let value := .{};", None),
    ] {
        let error = statement_error(statement);
        let edits: Vec<&str> =
            error["edits"].as_array().into_iter().flatten().filter_map(|edit| edit["text"].as_str()).collect();
        assert_eq!(edits, edit.into_iter().collect::<Vec<_>>(), "{statement}: {error}");
    }
}

#[test]
fn a_struct_takes_no_positional_value() {
    let error = statement_error("let wrong: Point = .{ 1, 2 };");
    assert!(error["message"].as_str().unwrap_or_default().contains("names its fields"), "R-118: {error}");
}

/// `..` alone is a pattern's rest, R-212, wherever it stands among a value's items; in a list it is the full range.
#[test]
fn a_value_literal_takes_no_rest_of_a_pattern() {
    for statement in [
        "let wrong: Point = .{ x = 3, .. };",
        "let wrong := Point.{ .., x = 3 };",
        "let wrong: Point = .{ .. };",
        "let wrong: u32[2] = .{ x = 3, .. };",
        "let wrong: f32x2 = .{ 1, .. };",
    ] {
        let error = statement_error(statement);
        let message = error["message"].as_str().unwrap_or_default();
        assert!(message.starts_with("`..` stands for the fields a pattern leaves out"), "{statement}: {error}");
    }
}

/// A storage's literal gives every element, no more and no fewer, R-280.
#[test]
fn a_storage_literal_of_another_count_is_one_error() {
    for items in ["1, 2", "1, 2, 3, 4, 5"] {
        let storage = format!("meta.storage_literal(meta.storage(s32, 4), .{{ {items} }})");
        let statement = format!("    let values: s32[4] = meta.storage_literal(s32[4], .{{ items = {storage} }});");
        assert_refused("", &[("N0012", &statement)]);
    }
}

/// A variant written through its type is a value, R-118, which P3 builds: until then, in a body, it reports the phase
/// and is never an error of the program, nor is a path that goes on after it. A name that is no variant and nothing
/// attached stays one.
#[test]
fn a_variant_through_its_type_waits_for_its_phase() {
    const ATTACHED: &str = "const Shade.depth := fn(shade: Shade) -> u32 {\n    return 1;\n};\n\n";
    for statement in [
        "let shade := Shade.dark;",
        "let shade := Shade.light(3);",
        "let shade := Shade.light(first);",
        "let make: fn(payload: u32) -> Shade = Shade.light;",
        "let depth := Shade.dark.depth();",
    ] {
        let source = format!("{TYPES}{ATTACHED}const f := fn(first: u32) {{\n    {statement}\n}};\n");
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{statement}");
    }
    for statement in ["let shade := T.dark;", "let shade := T.light(3);", "let make: fn(payload: u32) -> T = T.light;"]
    {
        let source = format!(
            "{TYPES}const g := fn(value: $T) {{\n    {statement}\n}};\nconst f := fn(shade: Shade) {{\n    \
             g(shade);\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{statement}");
    }
    for (statement, message) in [
        ("let depth := Shade.pale.depth();", "no scope or value named `pale`"),
        ("let shade := Shade.pale;", "no value named `pale`"),
        ("let shade := Shade.pale(3);", "nothing named `pale` is attached to `Shade`"),
        ("let shade := Point.x;", "no value named `x`"),
    ] {
        let error = statement_error(statement);
        assert_eq!((&error["code"], &error["message"]), (&"N0008".into(), &message.into()), "{statement}: {error}");
    }
}

/// A literal builds its fields and binds none, R-212: `field as name` is one error in every place a literal has.
#[test]
fn r212_a_rename_in_a_value_literal_is_one_error() {
    let types = "scope main;\nconst S := struct { a: s64; b: s64; };\nconst take := fn(s: S) { };\n\
        const Shade := union { v: S; };\n";
    for value in [
        "let q := S.{ a = 1, i as c };",
        "let q := S.{ a = 1, b as c };",
        "let q: S = .{ a as c, b = 1 };",
        "take(.{ a as c, b = 1 });",
        "take(S.{ a as c, b = 1 });",
        "take({ let q: S = .{ a as c, b = 1 }; q });",
        "let q: Shade = .v(.{ a as c, b = 1 });",
        "let q := Shade.v(.{ a as c, b = 1 });",
        "let q: s64[2] = .{ i as k, 1 };",
        "let q: s64[2] = .{ 1, i as k };",
        "if .{ a as c } { }",
        "const q := S.{ a = 1, b as d };",
    ] {
        let source = format!("{types}const main := fn() {{ let i: s64 = 3; {value} }};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<&str> = diagnostics.iter().filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
        assert_eq!((code, codes), (1, vec!["N0032"]), "{value}: {diagnostics:?}");
    }
}
