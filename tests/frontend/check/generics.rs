//! The instances of generics: which types they take and how often a body's error is reported.

use frontend::diagnostic::Code;
use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};
use super::depth::errors_marked;
use super::indexing::body_check;

/// A generic type that holds itself by value over an ever larger argument has no two instances that are one, so it is
/// no cycle of R-198: it instantiates itself without end, R-311.
#[test]
fn a_type_held_by_value_over_ever_larger_arguments_is_endless() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst Nest := struct(T: type) { inner: Nest(*T); };\n\
                  const f := fn(value: Nest(u8)) { };\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec!["N0050".to_owned()]), "{diagnostics:?}");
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

/// What stands where a type goes and is none is an error and no form of a later phase: a value given for a type
/// parameter, `$T` outside a signature, and a parameter of the result alone that the call's place does not bind, R-084.
#[test]
fn a_mistaken_type_of_a_generic_is_an_error_at_its_place() {
    let stack = "const Stack := struct(T: type, capacity: u64) { items: T[capacity] = .{}; };";
    let empty = format!("{stack}\nconst empty := fn() -> Stack($T, 8) {{ return .{{}}; }};");
    let keep = "const keep := fn(value: $T) -> T { let kept: $T = value; return kept; };";
    for (declarations, statements, mistakes) in [
        (stack, "let scores: Stack(\"four\", 8) = .{};", vec![("N0017", "\"four\"")]),
        (stack, "let scores: 4 = 4;", vec![("N0017", "4")]),
        (&empty, "let scores := empty();", vec![("N0042", "empty")]),
        (&empty, "let scores: Stack(u8, 8) = empty();", vec![]),
        (keep, "keep(true);", vec![("N0017", "$T")]),
        ("const Held := struct { value: $T; };", "", vec![("N0017", "$T")]),
    ] {
        let found = errors_marked(declarations, statements);
        let found: Vec<(&str, &str)> = found.iter().map(|(code, text)| (code.as_str(), text.as_str())).collect();
        assert_eq!(found, mistakes, "{declarations} {statements}");
    }
}

/// The arguments of a type constructor in another order than it declares them are told which order that is.
#[test]
fn a_value_for_a_type_parameter_names_the_parameter() {
    let source = "scope main;\n\nconst Stack := struct(T: type, capacity: u64) { items: T[capacity] = .{}; };\n\n\
                  const main := fn() {\n    let scores: Stack(4, u32) = .{};\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["message"], "`Stack` takes a type for `T`, found `4`");
    let help = "`Stack` is declared over `(T: type, capacity: u64)`, in this order";
    assert!(diagnostics[0].to_string().contains(help), "{diagnostics:?}");
}
