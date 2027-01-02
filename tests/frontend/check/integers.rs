//! Number literals, constants and operands: the type each takes, what widens and what waits for the operand join.

use harness::sim::{Platform, Seed};
use serde_json::Value;

use super::super::check::{
    MAIN, assert_project_clean, assert_project_one_error, check_error_text, check_one_error, check_run,
    codes_and_lines, no_diagnostic, one_error_at, platform_with_std, primary_positions, r116_probe,
};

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

#[test]
fn r030_integer_scalars_and_b8_without_arithmetic_order_or_bitwise() {
    let platform = platform_with_std(Seed(0));
    let scalars = br"scope main;

const unsigned := fn(a: u8, b: u16, c: u32, d: u64) -> b8 {
    return a == a;
};

const signed := fn(f: s8, g: s16, h: s32, i: s64) -> b8 {
    return f == f;
};

const same := fn(left: b8, right: b8) -> b8 {
    return left == right;
};

const differ := fn(left: b8, right: b8) -> b8 {
    return left != right;
};

const main := fn() {
    let flag: b8 = true;
    let other: b8 = false;
    let equal := same(flag, other);
};
";
    let (_, code, diagnostics) = check_run(&platform, scalars);
    assert_eq!((code, diagnostics.len()), (0, 0), "every integer scalar and b8's `==` and `!=` check: {diagnostics:?}");
    for (operator, why) in
        [("+", "b8 has no arithmetic"), ("<", "b8 has no order"), ("&", "b8 has no bitwise operator")]
    {
        let source = format!(
            "scope main;

const combined := fn(left: b8, right: b8) -> b8 {{
    return left {operator} right;
}};
"
        );
        check_one_error(&platform, source.as_bytes(), "return left", why);
    }
    let literal = b"scope main;\n\nconst main := fn() {\n    let flag: b8 = 1;\n};\n";
    check_one_error(&platform, literal, "let flag", "no integer converts to b8 implicitly");
    let integer = b"scope main;\n\nconst truth := fn(count: u8) -> b8 {\n    return count;\n};\n";
    check_one_error(&platform, integer, "return count;", "a u8 is no b8");
    let int = b"scope main;\n\nconst main := fn() {\n    let count: int = 3;\n};\n";
    check_one_error(&platform, int, "let count: int", "there is no int");
}

/// One `const` of type `type_name` holding `literal` on line 3, and the 1-based byte column of the literal.
fn constant_source(type_name: &str, literal: &str) -> (Vec<u8>, u64) {
    let declaration = format!("const value: {type_name} = ");
    let column = declaration.len() as u64 + 1;
    (format!("scope main;\n\n{declaration}{literal};\n").into_bytes(), column)
}

#[test]
fn r262_number_literals_take_their_exact_values() {
    let platform = platform_with_std(Seed(0));
    let exact = b"scope main;\n\nconst decimal: u8 = 255;\nconst hexadecimal: u8 = 0xFF;\nconst octal: u8 = 0o377;\n\
const binary: u8 = 0b1111_1111;\nconst separated: u32 = 1_000_000;\nconst grouped: u16 = 0xFF_FF;\n\
const widest: u64 = 18_446_744_073_709_551_615;\nconst exponent: u64 = 1e9;\nconst scaled: u8 = 2.5e1;\n\
const hexadecimal_float: u8 = 0x1.8p3;\nconst zero: u8 = 0;\n";
    let (_, code, diagnostics) = check_run(&platform, exact);
    assert_eq!((code, diagnostics.len()), (0, 0), "every literal its type holds exactly checks: {diagnostics:?}");
    let inexact: &[(&str, &str)] = &[
        ("u8", "256"),
        ("u8", "0x100"),
        ("u8", "0o400"),
        ("u8", "0b1_0000_0000"),
        ("u64", "18_446_744_073_709_551_616"),
        ("u8", "2.5"),
        ("u8", "0x1p-1"),
        ("u64", "1e-9"),
    ];
    for (type_name, literal) in inexact {
        let (source, column) = constant_source(type_name, literal);
        let (_, code, diagnostics) = check_run(&platform, &source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} into {type_name} is one error: {diagnostics:?}");
        assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at {literal}");
    }
    let named: &[(&str, &str, &[&str])] = &[("u8", "12.75", &["12", "13"]), ("u8", "1e3", &["255"])];
    for (type_name, literal, nearest) in named {
        let (source, column) = constant_source(type_name, literal);
        let (_, code, diagnostics) = check_run(&platform, &source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} into {type_name} is one error: {diagnostics:?}");
        assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at {literal}");
        let message = diagnostics[0]["message"].as_str().expect("a message");
        for value in *nearest {
            assert!(message.contains(value), "{literal} into {type_name} names the nearest value {value}: {message}");
        }
    }
}

/// The code of the one error `literal` into `type_name` gives, which stands at the literal.
fn literal_error_code(platform: &Platform, type_name: &str, literal: &str) -> String {
    let (source, column) = constant_source(type_name, literal);
    let (_, code, diagnostics) = check_run(platform, &source);
    let shown = &literal[..literal.len().min(16)];
    assert_eq!((code, diagnostics.len()), (1, 1), "{shown} into {type_name} is one error: {diagnostics:?}");
    assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at {shown}");
    diagnostics[0]["code"].as_str().expect("a code").to_owned()
}

#[test]
fn r262_literals_within_and_past_the_value_bounds_are_one_error_at_the_literal() {
    let platform = platform_with_std(Seed(0));
    let integer_range = literal_error_code(&platform, "u8", "0x100");
    let float_range = literal_error_code(&platform, "u8", "1e3");
    let inexact = literal_error_code(&platform, "u64", "1e-9");
    let widest = format!("0x8{}", "0".repeat(16_383));
    assert_eq!(literal_error_code(&platform, "u64", &widest), integer_range, "2^65535, 65,536 bits, is a value");
    assert_eq!(literal_error_code(&platform, "u64", "1e30000"), float_range, "10^30000 is a value");
    assert_eq!(literal_error_code(&platform, "u64", "1e-30000"), inexact, "10^-30000 is a value");
    let past_widest = format!("0x1{}", "0".repeat(16_384));
    for literal in [past_widest.as_str(), "1e40000", "1e-40000"] {
        literal_error_code(&platform, "u64", literal);
    }
    // A tiny decimal rounds to zero in an `f64`, so only the bound refuses one there.
    let (within, _) = constant_source("f64", "1e-30000");
    let (_, code, diagnostics) = check_run(&platform, &within);
    assert_eq!((code, diagnostics.len()), (0, 0), "10^-30000 rounds into f64: {diagnostics:?}");
    literal_error_code(&platform, "f64", "1e-40000");
}

#[test]
fn r262_decimal_floats_round_into_float_types_and_the_rest_are_exact_or_name_the_nearest() {
    let platform = platform_with_std(Seed(0));
    let held = b"scope main;\n\nconst tenth: f32 = 0.1;\nconst odd: f32 = 16777217.0;\nconst tiny: f32 = 1e-50;\n\
const largest: f32 = 3.4028235e38;\nconst even: f32 = 16777216;\nconst hexadecimal: f32 = 0x1.FFFFFEp127;\n\
const smallest: f32 = 0x1p-126;\nconst wide: f64 = 0.1;\nconst odd_wide: f64 = 16777217;\nconst NS: u64 = 1e9;\n";
    let (_, code, diagnostics) = check_run(&platform, held);
    assert_eq!((code, diagnostics.len()), (0, 0), "rounded decimals and exact literals check: {diagnostics:?}");
    for (type_name, literal) in [("f32", "1e39"), ("f32", "0x1.FFFFFFp0"), ("f32", "0x1p128"), ("f64", "1e309")] {
        literal_error_code(&platform, type_name, literal);
    }
    let (source, column) = constant_source("f32", "16777217");
    let (_, code, diagnostics) = check_run(&platform, &source);
    assert_eq!((code, diagnostics.len()), (1, 1), "16777217 into f32 is one error: {diagnostics:?}");
    assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at 16777217");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    for value in ["16777216", "16777218"] {
        assert!(message.contains(value), "16777217 into f32 names the nearest value {value}: {message}");
    }
}

const R116_OPERATORS: &str = r"scope main;

const mix := fn(count: u32, signed: s32) -> u32 {
    let mut total: u32 = count +% 250;
    total = total -% 3;
    total = total *% 7;
    let third := count / 3;
    total += count;
    total -= third;
    total *= 2;
    total /= 3;
    total %= 5;
    total &= 255;
    total |= 1;
    total ^= 2;
    let negative := -signed;
    let flipped := ~count;
    return total + third / 2;
};
";

#[test]
fn r116_integer_operators_check_by_their_rules() {
    assert_project_clean(
        &[(MAIN, R116_OPERATORS)],
        "wrapping, unsigned division and every compound assignment but the shifts check",
    );
    let division = r116_probe("    let quotient := signed / other;");
    let files = [(MAIN, division.as_str())];
    let error = assert_project_one_error(&files, MAIN, "signed / other", "`/` on signed integers");
    assert_message_names(&error, &DIVISIONS);
    let remainder = r116_probe("    let remainder := signed % other;");
    let files = [(MAIN, remainder.as_str())];
    let error = assert_project_one_error(&files, MAIN, "signed % other", "`%` on signed integers");
    assert_message_names(&error, &REMAINDERS);
    let typed: [(&str, &str, &[&str; 3], &str); 4] = [
        (
            "scope main;\n\nconst OFFSET: s32 = -7;\nconst HALF: s32 = OFFSET / 2;\n",
            "OFFSET / 2",
            &DIVISIONS,
            "`/` on a typed signed constant",
        ),
        (
            "scope main;\n\nconst OFFSET: s32 = -7;\nconst REST: s32 = OFFSET % 2;\n",
            "OFFSET % 2",
            &REMAINDERS,
            "`%` on a typed signed constant",
        ),
        (
            "scope main;\n\nconst halve := fn($count: s32) -> s32 {\n    return count / 2;\n};\n\nconst HALF: s32 = halve(-7);\n",
            "count / 2",
            &DIVISIONS,
            "`/` on a `$` parameter of a signed type",
        ),
        (
            "scope main;\n\nconst rest := fn($count: s32) -> s32 {\n    return count % 2;\n};\n\nconst REST: s32 = rest(-7);\n",
            "count % 2",
            &REMAINDERS,
            "`%` on a `$` parameter of a signed type",
        ),
    ];
    for (source, needle, names, why) in typed {
        let files = [(MAIN, source)];
        let error = assert_project_one_error(&files, MAIN, needle, why);
        assert_message_names(&error, names);
    }
    let cases: &[(&str, &str, &str)] = &[
        ("    let negative := -count;", "-count", "prefix `-` on an unsigned integer"),
        ("    let masked := signed & other;", "signed & other", "`&` on a signed integer"),
        ("    let flipped := ~signed;", "~signed", "`~` on a signed integer"),
        ("    let mut total: u32 = count;\n    total +%= 1;", "total +%= 1", "`+%=` is no compound assignment"),
    ];
    for &(body, needle, why) in cases {
        let source = r116_probe(body);
        assert_project_one_error(&[(MAIN, source.as_str())], MAIN, needle, why);
    }
}

/// The functions R-116's error on a signed `/` names, and those it names on a signed `%`.
const DIVISIONS: [&str; 3] = ["math.div_truncate", "math.div_floor", "math.div_euclid"];
const REMAINDERS: [&str; 3] = ["math.rem_truncate", "math.rem_floor", "math.rem_euclid"];

/// Asserts the message of `diagnostic` names each of `names`.
fn assert_message_names(diagnostic: &serde_json::Value, names: &[&str]) {
    let message = diagnostic["message"].as_str().unwrap_or_default();
    for name in names {
        assert!(message.contains(name), "the error names `{name}`: {message}");
    }
}

const R116_FLOATS: &str = r"scope main;

const ratio := fn(left: f64, right: f64, small: f32) -> f64 {
    let quotient := left / right;
    let negated := -left;
    let mut total := quotient * right + negated - left;
    total /= 2.0;
    if left < right and left <= right and right > left and right >= left and left != right {
        total = total + 1.0;
    }
    let halved: f32 = small / 2.0;
    return total;
};
";

#[test]
fn r116_float_operators_check_and_floats_take_no_remainder() {
    assert_project_clean(&[(MAIN, R116_FLOATS)], "`+ - * /`, prefix `-`, `/=` and the comparisons on floats");
    let remainder = "scope main;\n\nconst rest := fn(left: f64, right: f64) -> f64 {\n    return left % right;\n};\n";
    let files = [(MAIN, remainder)];
    assert_project_one_error(&files, MAIN, "left % right", "floats have no `%`");
}

const INTEGERS_128_VALID: &str = "scope main;

const ordered := fn(low: u64, high: u128, signed: s128, small: u32) -> b8 {
    let sum: u128 = high + low;
    let wide: s128 = low;
    let product := signed * small - wide;
    return sum >= high and product < wide;
};
";

const INTEGERS_128_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst mixed := fn(high: u128, signed: s128) -> b8 {\n    return high < signed;\n};\n",
        "return high < signed;",
    ),
    (
        "scope main;\n\nconst narrowed := fn(high: u128) -> u64 {\n    let narrow: u64 = high;\n    return narrow;\n};\n",
        "let narrow: u64 = high;",
    ),
    (
        "scope main;\n\nconst crossed := fn(signed: s128) -> u128 {\n    let unsigned: u128 = signed;\n    return unsigned;\n};\n",
        "let unsigned: u128 = signed;",
    ),
    (
        "scope main;\n\nconst counted := fn(high: u128) -> b8 {\n    let flag: b8 = high;\n    return flag;\n};\n",
        "let flag: b8 = high;",
    ),
];

const B8_VECTORS_VALID: &str = "scope main;

const math := scope \"std/math\";

const compared := fn(bytes: u8x64, others: u8x64, lanes: f32x4, more: f32x4, pair: u64x2) -> b8 {
    let narrow: b8x64 = math.lanes_less(bytes, others);
    let wide: b8x4 = math.lanes_less(lanes, more);
    let two: b8x2 = math.lanes_less(pair, pair);
    let same := narrow == math.lanes_less(others, bytes);
    let different := wide != math.lanes_less(more, lanes);
    return (math.all(narrow) and math.any(wide)) or (same and different and math.any(two));
};
";

/// Each source makes `masks` by a lane-wise comparison, then does one thing a `b8` vector does not have.
const B8_VECTORS_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst summed := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.all(masks + masks);\n};\n",
        "return math.all(masks + masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst ordered := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return masks < masks;\n};\n",
        "return masks < masks;",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst masked := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.any(masks & masks);\n};\n",
        "return math.any(masks & masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst joined := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return masks and masks;\n};\n",
        "return masks and masks;",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst negated := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.all(not masks);\n};\n",
        "return math.all(not masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst merged := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.any(masks | masks);\n};\n",
        "return math.any(masks | masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst written := fn() -> b8 {\n    let made: b8x4 = .{ true, false, true, true };\n    return math.all(made);\n};\n",
        "let made: b8x4 = .{ true, false, true, true };",
    ),
];

#[test]
fn r030_128_bit_integers_and_b8_vectors_check() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, INTEGERS_128_VALID, "u128 and s128 join and widen as the narrower integers do");
    for (source, marker) in INTEGERS_128_INVALID {
        one_error_at(&platform, source, marker);
    }
    no_diagnostic(&platform, B8_VECTORS_VALID, "b8x2 to b8x64 come from lane-wise comparisons, read by all and any");
    for (source, marker) in B8_VECTORS_INVALID {
        one_error_at(&platform, source, marker);
    }
}
