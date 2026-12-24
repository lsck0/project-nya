//! `crates/frontend/src/check/slices.rs`: a list where a slice is wanted, R-280, its elements a constant.

use super::constants::rest_run;
use crate::check::codes_and_lines;

/// A list where a slice is wanted is a constant without a name, R-280, wherever the list stands.
#[test]
fn a_list_for_a_slice_is_a_constant() {
    for rest in [
        "const WORDS: Slice(*u32) = .{ 1, 2 };\nconst COUNT := WORDS.count;",
        "const LONGEST: u32 = 7;\nconst f := fn() -> Slice(*u32) {\n    return .{ LONGEST, 2 + 3 };\n};",
        "const Flag := struct { aliases: Slice(*String) = .{ \"all\", \"every\" }; };\nconst FLAG := Flag.{};\n\
         const f := fn() -> Flag {\n    return .{};\n};",
        "const TREE: Slice(*Slice(*u32)) = .{ .{ 1 }, .{ 2, 3 }, .{} };",
        "const f := fn(start: *u32, count: u64) -> Slice(*u32) {\n    return .{ start, count };\n};",
        "const POINTS: Slice(*Point) = .{ .{ x = 1 }, point_make(2) };",
        "const f := fn(value: $T) -> Slice(*T) {\n    return .{ 1 };\n};",
    ] {
        let (code, diagnostics) = rest_run(rest);
        assert_eq!((code, diagnostics.len()), (0, 0), "{rest}: {diagnostics:?}");
    }
    for (body, line, message, help) in [
        ("let s: Slice(*u32) = .{ x, y };", 20, "holds a value of run time", "let values: u32[2]"),
        ("let s: Slice(*u32) = .{ x };", 20, "holds a value of run time", "`slice.of_one(&x)`"),
        ("let s: Slice(*mut u32) = .{ 1, 2 };", 20, "which nothing writes", "let mut values: u32[2]"),
        ("let s: Slice(*u32) = .{ 1, true };", 20, "expected `u32`, found", ""),
        ("let s: Slice(*Slice(*u32)) = .{ .{ x } };", 20, "holds a value of run time", "`slice.of_one(&x)`"),
        ("let s: Slice(*u32) = .{ run(fn[x]() -> u32 { return x; }), 2 };", 20, "holds a value of run time", ""),
    ] {
        let run = "const run := fn(step: fn() -> u32) -> u32 {\n    return step();\n};";
        let (code, diagnostics) = rest_run(&format!("const f := fn(x: u32, y: u32) {{\n    {body}\n}};\n{run}"));
        assert_eq!((code, diagnostics.len()), (1, 1), "{body}: {diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics)[0].1, line, "{body}");
        let text = diagnostics[0].to_string();
        assert!(text.contains(message) && text.contains(help), "{body}: {text}");
    }
}

/// A list's constant without a value is reported once, at the list, though no declaration names it.
#[test]
fn a_list_constant_without_a_value_is_reported() {
    let (code, diagnostics) = rest_run(
        "const fails := fn(x: u32) -> u32 {\n    return 1 / x;\n};\nconst f := fn() -> Slice(*u32) {\n    \
         return .{ 1, fails(0) };\n};",
    );
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
}
