//! The instances of generics: how deep they nest and how often a body's error is reported.

use frontend::diagnostic::Code;
use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};
use super::indexing::body_check;

/// A type held over ever larger arguments and a function calling itself so end in R-311's phase, never in a hang.
#[test]
fn endless_instances_stop_at_their_depth() {
    let platform = platform_with_std(Seed(0));
    for endless in [
        "const Nest := struct(T: type) { inner: Nest(*T); };\nconst f := fn(value: Nest(u8)) { };\n",
        "const deep := fn(value: *$T) { deep(&value); };\nconst f := fn(value: *u8) { deep(value); };\n",
    ] {
        let source = format!("scope main;\n\n{endless}");
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"), "{endless}");
    }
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
