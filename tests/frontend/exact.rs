//! `crates/frontend/src/exact.rs` through `nya check`, R-262: at each end of each integer type's range the literal is
//! taken in every form, and one past it is an error naming the range.

use frontend::lang::Scalar;
use harness::sim::Seed;

use super::check::{check_error_text, check_run, codes_and_lines, edits_apply, platform_with_std};

const INTEGERS: &[Scalar] =
    &[Scalar::U8, Scalar::U16, Scalar::U32, Scalar::U64, Scalar::S8, Scalar::S16, Scalar::S32, Scalar::S64];

/// A magnitude in decimal, hexadecimal, as a decimal float and as a hexadecimal float.
fn forms(magnitude: u128) -> [String; 4] {
    [format!("{magnitude}"), format!("0x{magnitude:X}"), format!("{magnitude}.0"), format!("0x{magnitude:X}p0")]
}

#[test]
fn each_form_reaches_both_ends_of_every_integer_type_and_not_one_past_them() {
    let platform = platform_with_std(Seed(0));
    let mut held = "scope main;\n\n".to_owned();
    let mut past = held.clone();
    let mut names = Vec::new();
    for &scalar in INTEGERS {
        let (minimum, maximum) = scalar.range();
        for (end, value) in [("LOW", minimum), ("HIGH", maximum)] {
            let sign = if value.negative || end == "LOW" { "-" } else { "" };
            for (index, form) in forms(value.magnitude).iter().enumerate() {
                held.push_str(&format!("const {end}_{scalar}_{index}: {scalar} = {sign}{form};\n"));
            }
            for (index, form) in forms(value.magnitude + 1).iter().enumerate() {
                past.push_str(&format!("const {end}_{scalar}_{index}: {scalar} = {sign}{form};\n"));
                names.push(format!("is out of the range of `{scalar}`, {minimum} to {maximum}"));
            }
        }
    }
    let (_, code, diagnostics) = check_run(&platform, held.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (0, vec![]));
    let (_, code, diagnostics) = check_run(&platform, past.as_bytes());
    let lines: Vec<(String, u64)> = (0..names.len()).map(|index| ("N0010".to_owned(), 3 + index as u64)).collect();
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, lines));
    for (diagnostic, name) in diagnostics.iter().zip(&names) {
        let message = diagnostic["message"].as_str().expect("a message");
        assert!(message.ends_with(name.as_str()), "{message}: {name}");
    }
}

/// R-262: the error on a literal that is none starts at its first wrong byte and names it, and its fix, where it has
/// one, writes a literal or a conversion of one. The two readings of `0755` are the parser's own test.
#[test]
fn a_malformed_literal_is_named_at_its_first_wrong_byte_with_its_fix() {
    let platform = platform_with_std(Seed(0));
    for (literal, offset, named, fixed) in [
        ("12km", 2, "`k`", "km.(12)"),
        ("-12km", 3, "`k`", "-km.(12)"),
        ("1.5f32", 3, "`f`", "f32.(1.5)"),
        ("0xFFu32", 4, "`u`", "u32.(0xFF)"),
        ("0b102", 4, "`2`", "0b102"),
        ("0xFG", 3, "`G`", "0xFG"),
        ("1e5.5", 3, "`.`", "1e5.5"),
        ("1__0", 1, "`_`", "1__0"),
        ("0899", 0, "`0o`", "899"),
        ("0x1.8", 0, "`p`", "0x1.8p0"),
        ("0x", 0, "no digits after its prefix", "0x"),
        ("1e+", 0, "a digit must follow", "1e+"),
    ] {
        for declaration in ["const X: u64 = @;", "const f := fn() { let x: u64 = @; };"] {
            let source = format!("scope main;\n\n{}\n", declaration.replace('@', literal));
            let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{literal}: {diagnostics:?}");
            let span = &diagnostics[0]["spans"][0];
            let start = declaration.find('@').expect("the literal's place") + 1;
            assert_eq!(span["column"].as_u64(), Some((start + offset) as u64), "{literal}: {span}");
            let message = diagnostics[0]["message"].as_str().expect("a message");
            assert!(message.contains(named), "{literal}: {message}");
            let edited = edits_apply(source.as_bytes(), &diagnostics[0]);
            let expected = source.replace(literal, fixed);
            assert_eq!(String::from_utf8_lossy(&edited), expected, "{literal}");
        }
    }
}

/// R-261: an operator over untyped literals folds and is never an `s32` operation.
#[test]
fn an_operator_over_two_untyped_literals_folds() {
    let platform = platform_with_std(Seed(0));
    for value in ["1 + 2", "7 / 2", "2147483647 + 1 - 1", "1 == 1", "N + 1", "1 + 2 + n"] {
        let source = format!("scope main;\n\nconst N := 5;\n\nconst f := fn(n: u64) {{\n    let x := {value};\n}};\n");
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (0, ""), "{value}");
    }
    // An error before it is reported in its place.
    let wrong = b"scope main;\n\nconst f := fn() {\n    let x := missing;\n    let y := 1 + 2;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, wrong);
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    let typed = b"scope main;\n\nconst f := fn(n: u64) {\n    let x := n + 1 + 2;\n    let y := 1 + n;\n};\n";
    assert_eq!(check_error_text(&platform, typed), (0, String::new()));
}

/// R-261: an operator over untyped operands folds exactly, whatever float, vector or conversion takes it.
#[test]
fn an_untyped_operator_folds_beside_floats_and_vectors() {
    let platform = platform_with_std(Seed(0));
    for statement in [
        "let sum: f64 = 0.1 + 0.2;",
        "let sum := 0.1 + 0.2;",
        "let third: f32 = 1.0 / 3.0;",
        "let half: f64 = 7 / 2.0;",
        "let large: s64 = 100000 * 100000;",
        "let scaled := k * (1 + 2);",
        "let scaled := v * (1 + 2);",
        "let built: f32x2 = .{ 1 + 1, 2 };",
        "let negative: f32 = -(-1.5);",
        "let converted := s64.(1 + 2);",
        "let lane := v[1 + 1];",
        "let sum := 1 + 2 * 3;",
    ] {
        let source = format!("scope main;\n\nconst f := fn(v: f32x4, k: f32) {{\n    {statement}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
    }
    let never = b"scope main;\n\nconst fail := fn() -> noreturn {\n    loop {}\n};\n\n\
        const f := fn(v: f32x4) {\n    let never := v + fail();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, never);
    assert_eq!((code, diagnostics.len()), (0, 0), "an operand of `noreturn` decides nothing: {diagnostics:?}");
}

/// R-115: a constant of `true` or `false` is a `b8`, and a type that is no boolean takes neither.
#[test]
fn a_boolean_constant_checks_and_is_used_by_name() {
    let platform = platform_with_std(Seed(0));
    let used = b"scope main;\n\nconst ON: b8 = true;\nconst OFF := false;\n\n\
        const f := fn() -> b8 {\n    let off: b8 = OFF;\n    return ON;\n};\n";
    assert_eq!(check_error_text(&platform, used), (0, String::new()));
    let (_, code, diagnostics) = check_run(&platform, b"scope main;\n\nconst ON: u8 = true;\n");
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0009".to_owned(), 3)]), "{diagnostics:?}");
}
