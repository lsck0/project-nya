//! Integer literals, constants and operands: the type each takes, and what waits for widening.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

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
fn integer_operands_one_widening_into_the_other_wait_for_the_join() {
    let platform = platform_with_std(Seed(0));
    let widening = b"scope main;\n\nconst f := fn(a: u8, b: u16) -> u16 {\n    return a + b;\n};\n";
    let (code, errors) = check_error_text(&platform, widening);
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "R-031's join is P2's");
    let unrelated = b"scope main;\n\nconst f := fn(a: u8, b: s8) -> s8 {\n    return a + b;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unrelated);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0015".to_owned(), 4)], "neither of u8 and s8 widens to the other");
}

#[test]
fn operators_over_untyped_operands_alone_wait_for_their_folding() {
    let platform = platform_with_std(Seed(0));
    for (statement, phase) in [
        ("let x: u8 = 2 + 3;", "P2"),
        ("let x: u64 = (2 + 3) * 4;", "P2"),
        ("let x := 2147483647 + 1;", "P2"),
        ("let x: u8 = N + 1;", "P2"),
        ("let x := 2 + 3 + value;", "P2"),
        ("let x := value + (2 + 3);", "P2"),
        ("g(2 + 3);", "P2"),
        ("let x: f64 = 1.5 + 2.5;", "P3"),
        ("let x: f64 = 7 / (-2.0);", "P3"),
    ] {
        let source = format!(
            "scope main;\n\nconst N := 5;\n\nconst g := fn(value: u8) {{}};\n\n\
             const f := fn(value: u8) {{\n    {statement}\n}};\n"
        );
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "R-261: {statement}");
    }
}

#[test]
fn a_value_widening_into_its_place_waits_for_the_widening() {
    let platform = platform_with_std(Seed(0));
    let places = [
        "const f := fn(value: u32) -> u64 {\n    return value;\n};\n",
        "const f := fn(value: u32) {\n    let wide: u64 = value;\n};\n",
        "const g := fn(value: u64) {};\n\nconst f := fn(value: u32) {\n    g(value);\n};\n",
        "const g := fn(value: u64) {};\n\nconst g := fn(value: b8) {};\n\nconst f := fn(value: u32) {\n    g(value);\n};\n",
    ];
    for place in places {
        let source = format!("scope main;\n\n{place}");
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "R-031 and R-282: {place}");
    }
}

#[test]
fn a_literal_past_128_bits_names_its_place_s_range() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn() -> u8 {\n    return 400000000000000000000000000000000000000;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0010".to_owned(), 4)], "one error at the literal");
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains("out of the range of `u8`, 0 to 255"), "{message}");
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
    let (code, errors) = check_error_text(&platform, joined);
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "R-031 joins what is read");
    let none = b"scope main;\n\nconst f := fn(p: *u32, q: *s32) -> u32 {\n    return p + q;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, none);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0015".to_owned(), 4)], "no operator takes what they point to");
}
