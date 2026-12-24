//! The instances of generics: how deep they nest and how often a body's error is reported.

use frontend::diagnostic::Code;
use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};
use super::indexing::body_check;

/// A function calling itself over ever larger arguments ends in R-311's phase, never in a hang.
#[test]
fn endless_instances_stop_at_their_depth() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst deep := fn(value: *$T) { deep(&value); };\n\
                  const f := fn(value: *u8) { deep(value); };\n";
    let (code, errors) = check_error_text(&platform, source.as_bytes());
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"));
}

/// A generic type that holds itself by value has no size whatever its argument, R-198.
#[test]
fn a_type_held_by_value_over_ever_larger_arguments_needs_itself() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst Nest := struct(T: type) { inner: Nest(*T); };\n\
                  const f := fn(value: Nest(u8)) { };\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec!["N0041".to_owned()]), "{diagnostics:?}");
}

/// An error in a generic body is one, at the body, however many instances the program reaches.
#[test]
fn a_generic_body_s_error_is_reported_once() {
    let platform = platform_with_std(Seed(0));
    let declarations = "const add := fn(value: $T) -> T { return value + missing; };\n";
    let body = "    let one: u8 = 1;\n    let two: s32 = 2;\n    let a := add(one);\n    let b := add(two);\n";
    let (code, diagnostics) = body_check(&platform, declarations, body);
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec!["N0008".to_owned()]), "{diagnostics:?}");
}

/// A mistake in a signature hides only what depends on it: a call is held to the parameters whose types are known, and
/// to their number, R-142.
#[test]
fn a_mistaken_signature_hides_no_independent_error_of_its_calls() {
    let source = "scope main;

const twice := fn(count: u64, other: Lost) -> Absent {
    return count;
};

const main := fn() {
    twice(true, 1);
    twice(1, true);
    twice(1);
};
";
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let places = codes_and_lines(&diagnostics);
    let expected =
        [(Code::NameUnknown, 3), (Code::NameUnknown, 3), (Code::TypeMismatch, 8), (Code::ArgumentsInvalid, 10)];
    assert_eq!((code, places), (1, expected.map(|(code, line)| (code.to_string(), line)).to_vec()), "{diagnostics:?}");
}

/// A `T: type` is known at compile time and no local, R-051: a constant of the body that names it waits, also where its
/// type or its value stands further in.
#[test]
fn a_constant_of_a_body_that_names_a_type_parameter_waits() {
    for constant in
        ["const C := other(T);", "const C: T = 1;", "const C := struct { x: T; };", "const C := fn(x: T) { };"]
    {
        let source = format!(
            "scope main;\n\nconst other := fn(T: type) -> u64 {{\n    return 3;\n}};\n\n\
             const f := fn(T: type) {{\n    {constant}\n}};\n\nconst main := fn() {{\n    f(u8);\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"), "{constant}");
    }
}

/// A type a call gives waits where only a later phase tells which one it is: a compile time parameter around the
/// constant that holds the call, R-210, or a function that computes a type, whose own phase comes first. A number stays
/// no type.
#[test]
fn a_type_argument_known_only_later_waits() {
    const CALLED: &str = "const other := fn(T: type) -> u64 {\n    return 3;\n};\n\n";
    const KIND: &str = "const kind := fn(T: type) -> type {\n    return u8;\n};\n\n";
    for (kind, declared, phase) in [
        ("", "const f := fn(value: $T) {\n    const C := other(T);\n};", "P5"),
        (KIND, "const E := kind(u8);\nconst f := fn(value: $T) {\n    const C := other(E);\n};", "P3"),
        (KIND, "const f := fn(value: $T) {\n    const E := kind(T);\n    const C := other(E);\n};", "P3"),
    ] {
        let source = format!(
            "scope main;\n\n{CALLED}{kind}{declared}\n\n\
             const main := fn() {{\n    let value: u8 = 1;\n    f(value);\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "{declared}");
    }
    let source = format!("scope main;\n\n{CALLED}const E := 3;\nconst f := fn() {{\n    other(E);\n}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0017".to_owned(), 9)]), "{diagnostics:?}");
}
