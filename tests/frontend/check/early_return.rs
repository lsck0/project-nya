//! The early return of a postfix `!` or `?`, R-036, and the success at a function's end, R-035.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};
use super::union_conversions::{checks, refuses};

#[test]
fn a_postfix_operator_goes_on_with_the_value_or_returns_its_residual() {
    for source in [
        "const f := fn() -> Result(u32, union { full: u8; other; empty; }) { return both(3)! + 1; };",
        "const f := fn() -> Result(u32, Failure) { return failing(3)!; };",
        "const f := fn() -> ?u32 { return failing(3)?; };",
        "const f := fn() -> ?u32 { return half(half(8)?)? + 1; };",
        "const f := fn() -> u32 { return always(3)! * 2; };",
        "const f := fn() { let x := always(3)!; };",
        "const f := fn() -> Result(void, Failure) { if true { failing(3)!; } };",
        "const Own := struct { count: u32; };\n\
         const Own.(_!) := fn(own: Own) -> Branch(u32, String) { return .stop(\"no\"); };\n\
         const Own.from_residual := fn(reason: String) -> Own { return .{ count = 0 }; };\n\
         const f := fn(own: Own) -> Own { let n := own!; return .{ count = n }; };",
    ] {
        checks(source);
    }
}

#[test]
fn a_postfix_operator_its_function_cannot_return_from_is_one_error() {
    for (source, code, part) in [
        ("const f := fn(x: u32) -> ?u32 { return x!; };", "N0015", "`u32` has no postfix operator `(_!)`"),
        ("const f := fn() -> Result(u32, u8) { return small(3)! * 2; };", "N0012", "which `u8` does not meet"),
        ("const f := fn() -> ?u32 { return failing(3)!; };", "N0016", "`Option(u32)` does not accept"),
        ("const f := fn() { let x := failing(3)!; };", "N0016", "`void` does not accept"),
        ("const f := fn() -> Result(u32, union { empty; }) { return both(3)!; };", "N0016", "does not list: `full`"),
        ("const f := fn() -> Result(u32, Failure) { return half(3)?; };", "N0016", "with `void`"),
        ("const f := fn() -> Result(void, Failure) { defer { failing(1)!; } };", "N0038", "deferred statement"),
    ] {
        refuses(source, code, part);
    }
}

/// `Propagating` as `std/error` writes it, but for the call's site.
#[test]
fn a_function_ends_in_success_only_where_its_value_is_void() {
    checks("const f := fn() -> Result(void, Failure) {};");
    refuses("const f := fn() -> Result(u32, Failure) {};", "N0016", "ends without `return`");
}

#[test]
fn an_infix_bang_between_types_is_one_error_that_names_result() {
    refuses("const f := fn() -> u8 ! u8 { return 3; };", "N0015", "infix operator `!`");
}

#[test]
fn a_failure_in_a_fields_default_is_one_error_since_no_function_returns_it() {
    refuses("const S := struct { a: u32 = failing(3)!; };", "N0016", "a field's default stands in none");
}

#[test]
fn two_successes_at_a_functions_end_are_one_error_where_its_body_ends() {
    let source = "scope main;\n\nconst A := union { @implicit a: void; @implicit b: void; };\n\n\
                  const f := fn() -> A {\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0018".to_owned(), 6)]), "{diagnostics:?}");
}
