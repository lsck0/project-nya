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
        ("let point: Point = .{ x = 1, x = 2 };", &["N0027"]),
        ("let point: Point = .{ x = 1 };", &["N0028"]),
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
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0027".to_owned(), 5)]), "{members}");
    }
}

#[test]
fn a_place_is_written_and_pointed_to_through_mut_alone() {
    let (point, sample) = ("let mut point: Point = .{ x = 1, y = 2 };", "let fixed: Point = .{ x = 1, y = 2 };");
    for (statement, codes) in [
        (format!("{point} point = .{{ x = 3, y = point.x }};"), &[][..]),
        (format!("{point} let pointer := &mut point; (*pointer).x = 3; pointer.y = 4;"), &[]),
        (format!("{point} let pointer := &mut point; let inner := &mut pointer.x; *inner = 5;"), &[]),
        (format!("{point} let pointer := &mut point; let copy: Point = pointer; let read: *Point = pointer;"), &[]),
        (format!("{point} let pointer := &(point); let x := pointer.x + pointer.y;"), &[]),
        (format!("{sample} fixed = .{{ x = missing, y = 2 }};"), &["N0029", "N0008"]),
        (format!("{sample} let pointer := &fixed; pointer.x = 3;"), &["N0029"]),
        (format!("{sample} let pointer := &fixed; let writer := &mut pointer.x;"), &["N0029"]),
        (format!("{sample} let pointer: *mut Point = &fixed;"), &["N0009"]),
        (format!("{point} point = 4;"), &["N0009"]),
        (format!("{point} point.z = 4;"), &["N0020"]),
        ("missing = 4;".to_owned(), &["N0008"]),
        ("3 = 4;".to_owned(), &["N0029"]),
        ("let pointer := &3;".to_owned(), &["N0029"]),
        ("Point.{ x = 1, y = 2 }.x = 3;".to_owned(), &["N0029"]),
        ("let number: u32 = 3; let read := *number;".to_owned(), &["N0015"]),
        ("let number: u32 = 3; let outer := &number; let twice := &outer; let read := **twice;".to_owned(), &["N0029"]),
        ("let number: u32 = 3; let outer: **u32 = &number;".to_owned(), &["N0009"]),
        (
            "let number: u32 = 3; let inner := &number; let outer: **u32 = &inner; let read: u32 = *(*outer);"
                .to_owned(),
            &[],
        ),
        ("let number: u32 = 3; let read: u32 = *&number;".to_owned(), &[]),
        ("let number: u32 = 3; let twice := &&number;".to_owned(), &["N0029"]),
        ("let mut number: u32 = 3; let value := (number = 4);".to_owned(), &["N0003"]),
        ("let mut number: u32 = 3; number = number = 4;".to_owned(), &["N0003"]),
    ] {
        let expected: Vec<(String, u64)> = codes.iter().map(|code| ((*code).to_owned(), 15)).collect();
        assert_eq!(statement_codes(&statement), expected, "{statement}");
    }
}

#[test]
fn an_operand_and_a_conversion_read_a_pointer() {
    for (statement, codes) in [
        ("let sum := pointer + 1;", &[][..]),
        ("let sum := 1 + pointer;", &[]),
        ("let sum := pointer + pointer;", &[]),
        ("let sum := *pointer + number;", &[]),
        ("let sum := number + *pointer;", &[]),
        ("let wide := u64.(pointer);", &[]),
        ("let wide := u64.(*pointer);", &[]),
        ("let sum := pointer + true_name;", &["N0008"]),
    ] {
        let source = format!("let number: u32 = 3; let pointer := &number; {statement}");
        let expected: Vec<(String, u64)> = codes.iter().map(|code| ((*code).to_owned(), 15)).collect();
        assert_eq!(statement_codes(&source), expected, "{statement}");
    }
}
