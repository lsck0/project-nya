//! Number literals, constants and operands: the type each takes, what widens and what waits for the operand join.

use harness::sim::Seed;
use serde_json::Value;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

/// A boolean type holds `true` and `false` alone, R-115, so a number is refused wherever one gives it a value, `0` and
/// `1` too, whose bits a `b1` would hold.
#[test]
fn a_number_is_no_boolean_wherever_a_boolean_goes() {
    let platform = platform_with_std(Seed(0));
    let body = |statements: &str| format!("const main := fn() {{ {statements} }};");
    let mismatch = |scalar: &str, noun: &str| format!("N0009: expected `{scalar}`, found {noun} literal");
    for scalar in ["b1", "b8"] {
        let refused = |source: &str, expected: &str| {
            let source = format!("scope main;\n\n{source}\n");
            let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
            let said = |told: &Value| {
                format!("{}: {}", told["code"].as_str().expect("a code"), told["message"].as_str().expect("a message"))
            };
            let is_told = diagnostics.iter().any(|told| said(told).starts_with(expected));
            assert_eq!(code, 1, "`{source}`: {diagnostics:?}");
            assert!(is_told, "`{source}`: {diagnostics:?}");
        };
        for (literal, noun) in
            [("0", "an integer"), ("1", "an integer"), ("-0", "an integer"), ("-1", "an integer"), ("2", "an integer")]
                .into_iter()
                .chain([("0x0", "an integer"), ("1 - 1", "an integer"), ("0.0", "a float"), ("1.5", "a float")])
        {
            let expected = mismatch(scalar, noun);
            refused(&body(&format!("let a: {scalar} = {literal};")), &expected);
            refused(&format!("const HELD: {scalar} = {literal};"), &expected);
        }
        let expected = mismatch(scalar, "an integer");
        for source in [
            format!("const ZERO := 0;\n{}", body(&format!("let a: {scalar} = ZERO;"))),
            format!("const f := fn(a: {scalar}) {{}};\n{}", body("f(0);")),
            format!("const f := fn() -> {scalar} {{ return 0; }};"),
            body(&format!("let a: {scalar} = true; let b := switch a {{ case 0: 1; case _: 2; }};")),
            body(&format!("let a := {scalar}.(1);")),
            body(&format!("let mut a: {scalar} = true; a = 0;")),
            body(&format!("let a: {scalar}[2] = .{{ 0, 1 }};")),
            body(&format!("let a: {scalar} = if true {{ 0 }} else {{ 1 }};")),
        ] {
            refused(&source, &expected);
        }
        // A field of type `b1` waits for a later phase.
        if scalar == "b8" {
            refused(&format!("const S := struct {{ a: b8; }};\n{}", body("let s := S.{ a = 1 };")), &expected);
            refused(&format!("const S := struct {{ a: b8 = 0; }};\n{}", body("let s := S.{};")), &expected);
        }
        for operator in ["==", "+"] {
            let expected = format!("N0015: no operator `{operator}` takes `{scalar}` and `s32`");
            refused(&body(&format!("let a: {scalar} = true; let b := a {operator} 1;")), &expected);
        }
        let backed = format!("N0009: an enum is backed by an integer type, not by `{scalar}`");
        refused(&format!("const E := enum {scalar} {{ a = 0; b = 1; }};"), &backed);
    }
}

#[test]
fn untyped_integer_constant_takes_its_places_type() {
    let platform = platform_with_std(Seed(0));
    let places = b"scope main;\n\nconst N := 5;\n\nconst f := fn() -> u8 {\n    return N;\n};\n\nconst g := fn(value: u16) -> u16 {\n    return value + N;\n};\n\nconst h := fn(value: u64) -> u64 {\n    return N * value;\n};\n\nconst k := fn() -> u8 {\n    return u8.(N);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, places);
    assert_eq!((code, diagnostics.len()), (0, 0), "N is untyped, R-261: {diagnostics:?}");
    let overloads = b"scope main;\n\nconst N := 300;\n\nconst f := fn(value: u8) -> u8 {\n    return value;\n};\n\nconst f := fn(value: u16) -> u16 {\n    return value;\n};\n\nconst main := fn() {\n    let chosen: u16 = f(N);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, overloads);
    assert_eq!((code, diagnostics.len()), (0, 0), "300 fits u16 alone, R-310: {diagnostics:?}");
    let range = b"scope main;\n\nconst N := 300;\n\nconst f := fn() -> u8 {\n    return N;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, range);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0010".to_owned(), 6)], "300 is out of u8's range at its use");
    let typed = b"scope main;\n\nconst N: s32 = 5;\n\nconst f := fn() -> u8 {\n    return N;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, typed);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 6)], "a typed constant keeps its type");
}

#[test]
fn typed_integer_constant_has_its_declared_type_and_range() {
    let platform = platform_with_std(Seed(0));
    let own = b"scope main;\n\nconst N: u8 = 5;\n\nconst f := fn() -> u8 {\n    return N;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, own);
    assert_eq!((code, diagnostics.len()), (0, 0), "N is a u8: {diagnostics:?}");
    let other = b"scope main;\n\nconst N: u16 = 5;\n\nconst f := fn() -> u8 {\n    return N;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, other);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 6)], "a u16 is no u8");
    let range = b"scope main;\n\nconst N: u8 = 300;\n";
    let (_, code, diagnostics) = check_run(&platform, range);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0010".to_owned(), 3)], "300 is out of u8's range, R-310");
    let kind = b"scope main;\n\nconst N: String = 5;\n";
    let (_, code, diagnostics) = check_run(&platform, kind);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 3)], "an integer is no String");
}

#[test]
fn integer_operands_join_into_the_type_the_other_widens_to() {
    let platform = platform_with_std(Seed(0));
    let widening = b"scope main;\n\nconst f := fn(a: u8, b: u16) -> u16 {\n    return a + b * a;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, widening);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-031: {diagnostics:?}");
    let result = b"scope main;\n\nconst f := fn(a: u8, b: u16) -> u8 {\n    return a + b;\n};\n";
    let (_, _, diagnostics) = check_run(&platform, result);
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 4)], "the sum is a `u16`");
    let unrelated = b"scope main;\n\nconst f := fn(a: u8, b: s8) -> s8 {\n    return a + b;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unrelated);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0015".to_owned(), 4)], "neither of u8 and s8 widens to the other");
    assert_eq!(diagnostics[0]["message"], "no operator `+` takes `u8` and `s8`");
}

/// An operator over untyped operands folds exactly, R-261, into the type its place wants, and errs only where the
/// result does not fit.
#[test]
fn operators_over_untyped_operands_alone_fold_into_the_type_wanted() {
    let platform = platform_with_std(Seed(0));
    for (statement, codes) in [
        ("let x: u8 = 2 + 3;", &[][..]),
        ("let x: u64 = (2 + 3) * 4;", &[]),
        ("let x := 2147483647 + 1;", &["N0010"]),
        ("let x: u8 = N + 1;", &[]),
        ("let x := 2 + 3 + value;", &[]),
        ("let x := value + (2 + 3);", &[]),
        ("g(2 + 3);", &[]),
        ("let x: u64 = 1 + 2 + 5000000000;", &[]),
        ("let x: u64 = (1 + 2) * 5000000000;", &[]),
        ("let x: u64 = 5000000000 * (1 + 2);", &[]),
        ("let x: u64 = 1 + 2 + LARGE;", &[]),
        ("let x := u64.(1 + 2); let y := x + 5000000000;", &[]),
        ("let x: u64 = 400000000000000000000000000000000000000 / 400000000000000000000000000000000000000;", &[]),
        ("let x: u64 = 1 + 2 + 400000000000000000000000000000000000000;", &["N0010"]),
        ("let x: f64 = 400000000000000000000000000000000000000 + 1.5;", &[]),
        ("let x: f64 = 1.5 + 2.5;", &[]),
        ("let x: f64 = 7 / (-2.0);", &[]),
    ] {
        let source = format!(
            "scope main;\n\nconst N := 5;\nconst LARGE := 5000000000;\n\nconst g := fn(value: u8) {{}};\n\n\
             const f := fn(value: u8) {{\n    {statement}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let found: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!(
            (code, found),
            (u8::from(!codes.is_empty()), codes.iter().map(|&code| code.to_owned()).collect()),
            "{statement}"
        );
    }
    for (parameter, value) in [("s32", "1 + 2"), ("f64", "1.5 + 2.5")] {
        let source = format!(
            "scope main;\n\n@c_import const exit: fn(code: {parameter}) -> noreturn;\n\n\
             const f := fn() -> s32 {{\n    exit({value});\n}};\n"
        );
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (0, ""), "`exit` ends the path whatever it is given");
    }
    let mixed = b"scope main;\n\n@c_import const exit: fn(code: s32) -> noreturn;\n\
                  const e := fn(a: s32, b: u8) -> noreturn {\n    exit(a);\n};\n\
                  const e := fn(a: s32, b: u16) -> s32 {\n    return a;\n};\n\
                  const f := fn(b: u8) -> s32 {\n    e(1 + 2, b);\n};\n";
    let (code, errors) = check_error_text(&platform, mixed);
    assert_eq!((code, errors.as_str()), (0, ""), "the overload chosen by `b` is `noreturn`'s");
}

/// A value that waits for a later phase never hides an error of the program, R-380, in its body or in another file.
#[test]
fn a_value_that_waits_for_its_phase_hides_no_error_of_the_program() {
    let platform = platform_with_std(Seed(0));
    let overloads = "const o := fn(a: u8, b: u8) -> u8 { return a; };\nconst o := fn(a: u16, b: u16) -> u16 { return a; };\n\
                     const h := fn(a: Missing) {};\nconst Shade := union { light; dark; };\n\
                     const exit := fn() -> noreturn { loop {} };\n";
    for (statement, found) in [
        ("missing(1 + 2);", &["N0008"][..]),
        ("missing((1 + 2) * 3, 1.5, 1.5 + 2.5);", &["N0008"]),
        ("missing(1 + 0x);", &["N0008", "N0010"]),
        ("let x := 1 + 0x;", &["N0010"]),
        ("let x := 0x + 1.5;", &["N0010"]),
        ("missing(1 == 2 == 3);", &["N0008", "N0022"]),
        ("missing(\"a\" + 1);", &["N0008", "N0015"]),
        ("let x := (\"a\") + 1;", &["N0015"]),
        ("f(1 + 2);", &["N0012"]),
        ("let x: Missing = 1 + 2;", &["N0008"]),
        ("let x: Missing = 1.5;", &["N0008"]),
        ("let x := Missing.(1 + 2);", &["N0008"]),
        ("let x := missing() + (1 + 2);", &["N0008"]),
        ("let x := missing() + 1.5;", &["N0008"]),
        ("let x := missing() + 5000000000;", &["N0008"]),
        ("let x := missing() + 400000000000000000000000000000000000000;", &["N0008"]),
        ("let x := 1 == 2 == 400000000000000000000000000000000000000;", &["N0022"]),
        ("missing(400000000000000000000000000000000000000);", &["N0008"]),
        ("o(missing(), 400000000000000000000000000000000000000);", &["N0008"]),
        ("let x: u64 = 400000000000000000000000000000000000000;", &["N0010"]),
        ("let x: u64 = 1 + 2 + 5000000000; missing();", &["N0008"]),
        ("let x := 1 + 2 + missing();", &["N0008"]),
        ("o(missing(), 1 + 2);", &["N0008"]),
        ("o(1.5, missing());", &["N0008"]),
        ("let x: b8 = 1 == (1 == 2 == 3) == 3;", &["N0022", "N0022"]),
        ("let x := 1 + 2; missing();", &["N0008"]),
        ("let x: s32[2] = .{ missing, 1, 2 };", &["N0008", "N0012"]),
        ("let x := shade == .dark; missing();", &["N0008"]),
        ("let x := .dark == shade; missing();", &["N0008"]),
        ("let x := missing() == .dark;", &["N0008"]),
        ("let x := -lanes; missing();", &["N0008"]),
        ("missing(); let x := lanes + exit();", &["N0008"]),
        ("let x: s32[4] = .{ lanes.xyz, 1 }; missing();", &["N0008"]),
    ] {
        let source = format!("scope main;\n\nconst f := fn() {{\n    {statement}\n}};\n\n{overloads}");
        let given = "shade: Shade, lanes: s32x4";
        let source = if statement.contains("shade") || statement.contains("lanes") {
            source.replacen("fn()", &format!("fn({given})"), 1)
        } else {
            source
        };
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let mut codes = codes_and_lines(&diagnostics);
        codes.retain(|(_, line)| *line == 4);
        codes.sort();
        let expected: Vec<(String, u64)> = found.iter().map(|code| ((*code).to_owned(), 4)).collect();
        assert_eq!((code, codes), (1, expected), "{statement}");
    }
    for (call, found) in [("exit(missing());", "N0008"), ("exit();", "N0012"), ("exit(1 + 2); missing();", "N0008")] {
        let source = format!(
            "scope main;\n\n@c_import const exit: fn(code: s32) -> noreturn;\nconst f := fn() -> s32 {{\n    {call}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(found.to_owned(), 5)]), "{call}");
    }
    let elsewhere =
        b"scope main;\n\nconst f := fn() {\n    let x := 1 + 2;\n};\n\nconst h := fn() {\n    missing();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, elsewhere);
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0008".to_owned(), 8)]), "another function's error");
}

#[test]
fn a_number_widens_into_the_place_that_wants_a_wider_one() {
    let platform = platform_with_std(Seed(0));
    let places = [
        "const f := fn(value: u32) -> u64 {\n    return value;\n};\n",
        "const f := fn(value: u32) {\n    let wide: s64 = value;\n};\n",
        "const f := fn(value: s16) -> f32 {\n    return value;\n};\n",
        "const f := fn(value: f32) {\n    let wide: f64 = value;\n};\n",
        "const g := fn(value: u64) {};\n\nconst f := fn(value: u32) {\n    g(value);\n};\n",
    ];
    for place in places {
        let source = format!("scope main;\n\n{place}");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "R-031: {place}: {diagnostics:?}");
    }
    for (from, to) in [("u64", "f64"), ("u32", "f32"), ("f64", "f32"), ("f32", "u64"), ("s32", "u64"), ("b8", "f32")] {
        let source = format!("scope main;\n\nconst f := fn(value: {from}) -> {to} {{\n    return value;\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(code, 1, "{from} into {to}: {diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 4)], "{from} into {to} loses values");
    }
    let chosen = b"scope main;\n\nconst g := fn(value: u64) {};\n\nconst g := fn(value: b8) {};\n\nconst f := fn(value: u32) {\n    g(value);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, chosen);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-282, where no overload fits exactly: {diagnostics:?}");
}

#[test]
fn a_literal_past_128_bits_names_its_place_s_range() {
    let platform = platform_with_std(Seed(0));
    // A `-` is the literal's, so the error stands on it too, R-143.
    for literal in ["400000000000000000000000000000000000000", "-400000000000000000000000000000000000000"] {
        let source = format!("scope main;\n\nconst f := fn() -> u8 {{\n    return {literal};\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(code, 1, "{diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0010".to_owned(), 4)], "one error at the literal");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(&format!("`{literal}` is out of the range of `u8`, 0 to 255")), "{message}");
        assert_eq!(diagnostics[0]["spans"][0]["text"], literal, "{diagnostics:?}");
    }
}

#[test]
fn a_pointer_operand_is_read() {
    let platform = platform_with_std(Seed(0));
    let read = [
        "p: *u32) -> u32 {\n    return p + 1;",
        "p: *mut u32) -> u32 {\n    return 3000000000 + p;",
        "p: *u32, q: *mut u32) -> u32 {\n    return p + q;",
        "p: *u32) -> u64 {\n    return u64.(p);",
    ];
    for function in read {
        let source = format!("scope main;\n\nconst f := fn({function}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "R-283: {function}: {diagnostics:?}");
    }
    let joined = b"scope main;\n\nconst f := fn(p: *u32, q: u64) -> u64 {\n    return p + q;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, joined);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-031 joins what is read: {diagnostics:?}");
    let none = b"scope main;\n\nconst f := fn(p: *u32, q: *s32) -> u32 {\n    return p + q;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, none);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0015".to_owned(), 4)], "no operator takes what they point to");
}

#[test]
fn floats_convert_from_the_numbers_that_widen_into_them() {
    let platform = platform_with_std(Seed(0));
    for (from, to) in [("u16", "f32"), ("s8", "f32"), ("u32", "f64"), ("s32", "f64"), ("f32", "f64")] {
        let source = format!("scope main;\n\nconst f := fn(value: {from}) -> {to} {{\n    return {to}.(value);\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "`{to}.(_)` takes {from}: {diagnostics:?}");
    }
    for (from, to) in [("u32", "f32"), ("s64", "f64"), ("f64", "f32"), ("f32", "s32")] {
        let source = format!("scope main;\n\nconst f := fn(value: {from}) -> {to} {{\n    return {to}.(value);\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{from} into {to}: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains("std/convert"), "a lossy conversion names its rounding, R-031: {message}");
    }
}
