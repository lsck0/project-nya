//! Places: a field of a struct place, and the one implicit conversion between pointers.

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
