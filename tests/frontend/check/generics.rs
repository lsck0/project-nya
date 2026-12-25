//! The instances of generics: which types they take and how often a body's error is reported.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::Code;
use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{SOURCE_PATH, check_error_text, check_run, codes_and_lines, platform_with_std};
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

/// A form of a later phase is refused with its text and its place, whatever holds it, COMPILER_SPEC, Failure modes: a
/// type, a value that the rest of the body is checked without, a declaration, an instance of a generic function.
#[test]
fn a_form_of_a_later_phase_is_refused_with_its_text_and_its_place() {
    for (source, form, place) in [
        ("const f := fn(values: u8[]) {};\n", "`u8[]`", "3:23"),
        ("const Kind := union u8 { first; };\n", "`union u8 { first; }`", "3:15"),
        ("const f := fn(a: u8, b: s32) {\n    let sum := a + 1;\n    let c := a == b;\n};\n", "`a == b`", "5:14"),
        (
            "const same := fn(left: $T, right: T) -> b8 {\n    return left == right;\n};\n\
             const P := struct { x: u8; };\nconst f := fn(p: P) {\n    same(p, p);\n};\n",
            "`left == right`",
            "4:12",
        ),
    ] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
        platform.files.write(Path::new(SOURCE_PATH), format!("scope main;\n\n{source}").as_bytes()).expect("written");
        let code = cli::run(&["check", SOURCE_PATH].map(str::to_owned), &platform);
        let errors = String::from_utf8_lossy(&console.error()).into_owned();
        let named = format!(", {form} at {SOURCE_PATH}:{place}\n");
        assert!(code == 2 && errors.ends_with(&named), "{code} {errors}{source}");
    }
}
