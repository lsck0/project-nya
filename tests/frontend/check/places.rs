//! Places and structs: literals of structs and unions, a field of a struct place, and the one implicit conversion between
//! pointers.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};

#[test]
fn a_field_of_a_field_is_read_as_its_own_type() {
    let platform = platform_with_std(Seed(0));
    let types = "const Inner := struct {\n    narrow: u8;\n    wide: u64;\n};\n\nconst Outer := struct {\n    inner: Inner;\n};\n";
    let source =
        format!("scope main;\n\n{types}\nconst f := fn(outer: Outer) -> u64 {{\n    return outer.inner.wide;\n}};\n");
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let missing = source.replacen("inner.wide", "inner.none", 1);
    let (_, code, diagnostics) = check_run(&platform, missing.as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0020".to_owned(), 13)], "`Inner` has no field `none`");
}

#[test]
fn a_writing_pointer_passes_as_a_reading_one_and_never_back() {
    let platform = platform_with_std(Seed(0));
    let narrows = b"scope main;\n\nconst f := fn(pointer: *mut u8) -> *u8 {\n    return pointer;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, narrows);
    assert_eq!((code, diagnostics.len()), (0, 0), "`*mut T` narrows to `*T`, R-047: {diagnostics:?}");
    let widens = b"scope main;\n\nconst f := fn(pointer: *u8) -> *mut u8 {\n    return pointer;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, widens);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 4)], "a reading pointer writes nothing");
}

const DECLARATIONS: &str = "scope main;

const Point := struct {
    x: u32;
    y: u32;
};

const Sample := union {
    idle;
    counted: u32;
    located: Point;
};

const f := fn() {
";

/// The codes and lines of `statement` as the one statement of a function over `DECLARATIONS`, on line 15.
fn statement_codes(statement: &str) -> Vec<(String, u64)> {
    let source = format!("{DECLARATIONS}    {statement}\n}};\n");
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    codes_and_lines(&diagnostics)
}

#[test]
fn a_literal_gives_one_error_for_each_mistake() {
    for (statement, codes) in [
        ("let point: Point = .{ y = 2, x = 1 };", &[][..]),
        ("let sample: Sample = .located(.{ x = 1, y = 2 });", &[]),
        ("let point: Point = (.{ x = 1, y = 2 });", &[]),
        ("let point: Point = .{ x = 1, z = 2 };", &["N0020"]),
        ("let point: Point = .{ x = 1, x = 2 };", &["N0024"]),
        ("let point: Point = .{ x = 1 };", &["N0025"]),
        ("let point: Point = .{ x = missing, y = 2 };", &["N0008"]),
        ("let point: Point = .{ x = 1, y = 2, z = missing };", &["N0020", "N0008"]),
        ("let number: u32 = .{ x = 1 };", &["N0009"]),
        ("let sample: Sample = .{ counted = 1 };", &["N0009"]),
        ("let unknown: Missing = .{ x = 1 };", &["N0008"]),
        ("let sample: Sample = .absent;", &["N0020"]),
        ("let sample: Sample = .counted;", &["N0012"]),
        ("let sample: Sample = .counted(1, 2);", &["N0012"]),
        ("let sample: Sample = .idle();", &["N0012"]),
        ("let point: Point = .idle;", &["N0009"]),
        ("missing(.{ x = 1 }, .idle);", &["N0008"]),
    ] {
        let expected: Vec<(String, u64)> = codes.iter().map(|code| ((*code).to_owned(), 15)).collect();
        assert_eq!(statement_codes(statement), expected, "{statement}");
    }
}

#[test]
fn a_type_names_each_member_once() {
    for members in ["struct {\n    x: u32;\n    x: u8;\n}", "union {\n    x;\n    x: u8;\n}"] {
        let source = format!("scope main;\n\nconst Twice := {members};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0024".to_owned(), 5)]), "{members}");
    }
}
