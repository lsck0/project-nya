//! Calls: the choice among a name's overloads and the diagnostics of a call's arguments.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

#[test]
fn string_literal_chooses_the_string_or_byte_pointer_overload_alone() {
    let platform = platform_with_std(Seed(0));
    let overloads = b"scope main;\n\nconst f := fn(text: String) -> u8 {\n    return 1;\n};\n\nconst f := fn(words: *u32) -> u8 {\n    return 2;\n};\n\nconst main := fn() {\n    let chosen := f(\"x\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, overloads);
    assert_eq!((code, diagnostics.len()), (0, 0), "a literal takes String over *u32: {diagnostics:?}");
    let pointers = b"scope main;\n\n@c_import const f: fn(words: *s32) -> s32;\n\n@c_import(.{ symbol = \"g\" }) const f: fn(bytes: *u8) -> s32;\n\nconst main := fn() {\n    let chosen := f(\"hi\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, pointers);
    assert_eq!((code, diagnostics.len()), (0, 0), "a literal takes *u8 over *s32: {diagnostics:?}");
    let alone = b"scope main;\n\nconst f := fn(words: *u32) -> u8 {\n    return 2;\n};\n\nconst main := fn() {\n    let chosen := f(\"x\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, alone);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 8)], "a literal is no *u32");
}

#[test]
fn overload_choice_keeps_its_arguments_diagnostics() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst h := fn(value: u8) -> u8 {\n    return value;\n};\n\nconst g := fn(value: s8) -> s8 {\n    return value;\n};\n\nconst g := fn(value: b8) -> b8 {\n    return value;\n};\n\nconst main := fn(text: String) {\n    let wide := g(h(text));\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let found = codes_and_lines(&diagnostics);
    assert_eq!(
        found,
        [("N0012".to_owned(), 16), ("N0009".to_owned(), 16)],
        "the choice's error and the argument's, a `u8` widening into neither"
    );
}

#[test]
fn overloads_a_literal_alone_tells_apart_wait_for_the_parameter_choice() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    return value;\n};\n\nconst f := fn(value: s32) -> s32 {\n    return value;\n};\n\nconst main := fn() {\n    let chosen := f(5);\n};\n";
    let (code, errors) = check_error_text(&platform, source);
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "R-186's choice is P2's");
}

#[test]
fn an_overload_a_pointer_reaches_by_a_conversion_waits_for_the_parameter_choice() {
    let platform = platform_with_std(Seed(0));
    for (parameters, argument) in [("*u32 *u8", "*mut u32"), ("u32 b8", "*u32"), ("u64 b8", "*mut u32")] {
        let overloads: String = parameters
            .split(' ')
            .map(|parameter| format!("const read := fn(p: {parameter}) -> u8 {{\n    return 1;\n}};\n\n"))
            .collect();
        let source =
            format!("scope main;\n\n{overloads}const f := fn(p: {argument}) -> u8 {{\n    return read(p);\n}};\n");
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "{parameters} {argument}");
    }
}

/// Checks `source` and gives the code and line of each diagnostic.
fn checked(source: &str) -> Vec<(String, u64)> {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code == 0, diagnostics.is_empty(), "{diagnostics:?}");
    codes_and_lines(&diagnostics)
}

#[test]
fn a_body_function_is_seen_in_its_whole_block_and_the_blocks_inside_it() {
    let source = "scope main;\n\nconst f := fn(value: u32) -> u32 {\n    let first := later(value);\n    {\n        \
                  let second := later(first);\n    }\n    const later := fn(value: u32) -> u32 {\n        \
                  return other(value);\n    };\n    const other := fn(value: u32) -> u32 {\n        \
                  return later(value + LIMIT);\n    };\n    const LIMIT: u32 = 2;\n    return later(LIMIT);\n};\n";
    assert_eq!(checked(source), [], "order says nothing, R-198, and two functions of a body call each other");
}

#[test]
fn a_body_function_is_unknown_outside_its_block() {
    let source = "scope main;\n\nconst f := fn() -> u32 {\n    {\n        const inner := fn() -> u32 {\n            \
                  return 1;\n        };\n        let seen := inner();\n    }\n    return inner();\n};\n\n\
                  const g := fn() -> u32 {\n    return inner();\n};\n";
    let unknown = "N0008".to_owned();
    assert_eq!(checked(source), [(unknown.clone(), 10), (unknown, 14)], "past its block and in another function");
}

#[test]
fn blocks_of_one_body_each_have_their_own_function_of_a_name() {
    let source = "scope main;\n\nconst f := fn() {\n    {\n        const g := fn() -> u8 {\n            return 1;\n        \
                  };\n        let value: u8 = g();\n    }\n    {\n        const g := fn() -> u16 {\n            \
                  return 1;\n        };\n        let value: u16 = g();\n    }\n};\n";
    assert_eq!(checked(source), []);
    let inner = "scope main;\n\nconst g := fn() -> u8 {\n    return 1;\n};\n\nconst f := fn() -> u16 {\n    \
                 const h := fn() -> u16 {\n        const deep := fn() -> u16 {\n            return h();\n        };\n        \
                 return deep();\n    };\n    return h();\n};\n";
    assert_eq!(checked(inner), [], "a function inside a body's function sees the functions around it");
}

#[test]
fn an_error_in_a_body_function_stands_at_its_line_once() {
    let source = "scope main;\n\nconst f := fn(count: u32) -> u32 {\n    let hidden: u32 = 1;\n    \
                  const inner := fn() -> u32 {\n        const text := fn(value: Missing) -> u32 {\n            \
                  return count;\n        };\n        return hidden;\n    };\n    return inner() + hidden;\n};\n";
    let unknown = "N0008".to_owned();
    let expected = [(unknown.clone(), 6), (unknown.clone(), 7), (unknown, 9)];
    assert_eq!(checked(source), expected, "a type, and the locals of the functions around, R-210");
}

#[test]
fn a_type_of_a_body_is_a_type_of_its_functions() {
    let source = "scope main;\n\nconst f := fn() {\n    const Pair := struct {\n        left: u8;\n        right: u16;\n    \
                  };\n    const right := fn(pair: Pair) -> u16 {\n        return pair.right;\n    };\n    \
                  const wrong := fn(pair: Pair) -> u16 {\n        return pair.middle;\n    };\n};\n\n\
                  const g := fn(pair: Pair) {};\n";
    assert_eq!(checked(source), [("N0020".to_owned(), 12), ("N0008".to_owned(), 16)]);
}

#[test]
fn a_body_ending_in_a_value_is_one_error_at_it() {
    for (result, value) in [(" -> u8", "2"), (" -> u8", "value"), (" -> u8", "f(value)"), ("", "f(value)")] {
        let source =
            format!("scope main;\n\nconst f := fn(value: u8){result} {{\n    let one := value;\n    {value}\n}};\n");
        assert_eq!(checked(&source), [("N0040".to_owned(), 5)], "R-050: `{value}`");
    }
}

#[test]
fn only_a_function_is_called() {
    let cases = [
        ("value(1)", "a parameter"),
        ("(value)(1)", "a parameter in parentheses"),
        ("LIMIT(1)", "a constant"),
        ("Pair(1)", "a type"),
        ("5(1)", "a literal"),
        ("id(value)(1)", "a call's result"),
    ];
    for (call, what) in cases {
        let source = format!(
            "scope main;\n\nconst LIMIT: u8 = 1;\n\nconst Pair := struct {{ left: u8; }};\n\n\
             const id := fn(value: u8) -> u8 {{\n    return value;\n}};\n\n\
             const f := fn(value: u8, pair: Pair) {{\n    {call};\n}};\n"
        );
        assert_eq!(checked(&source), [("N0017".to_owned(), 12)], "{what} is no function");
    }
    let named = "scope main;\n\nconst f := fn(value: u8) -> u8 {\n    return (f)(value);\n};\n";
    assert_eq!(checked(named), [], "a function's name in parentheses is called");
}

#[test]
fn a_c_import_of_128_bits_waits_for_the_c_abi() {
    let source = b"scope main;\n\n@c_import const f: fn(value: u128) -> s32;\n";
    let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source);
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "R-303 classifies it");
}

#[test]
fn r063_a_mistake_in_a_default_is_the_declarations_alone() {
    let source = |default: &str| {
        format!(
            "scope main;\n\nconst f := fn(value: u32, other: u32 = {default}, last: u32 = 1) -> u32 {{\n    \
             return other;\n}};\n\nconst g := fn() -> u32 {{\n    return f(1) + f(2) + f(3, 4);\n}};\n"
        )
    };
    assert_eq!(checked(&source("value")), [], "a parameter before it");
    for (default, code) in [("missing", "N0008"), ("last", "N0008"), ("other", "N0008"), ("\"text\"", "N0009")] {
        assert_eq!(checked(&source(default)), [(code.to_owned(), 3)], "{default}: one error, and none at a call");
    }
}

#[test]
fn r063_a_call_gives_from_the_plain_parameters_to_every_one() {
    let source = |call: &str| {
        format!(
            "scope main;\n\nconst f := fn(value: u32, other: u32 = 1, last: u32 = 2) -> u32 {{\n    \
             return value;\n}};\n\nconst g := fn() -> u32 {{\n    return {call};\n}};\n"
        )
    };
    for call in ["f(1)", "f(1, 2)", "f(1, 2, 3)"] {
        assert_eq!(checked(&source(call)), [], "{call}");
    }
    for call in ["f()", "f(1, 2, 3, 4)"] {
        assert_eq!(checked(&source(call)), [("N0012".to_owned(), 8)], "{call}");
    }
}

#[test]
fn r063_a_default_sees_the_names_of_its_own_scope_and_none_of_the_callers() {
    let source = "scope main;\n\nconst LIMIT: u32 = 1;\n\nconst f := fn(value: u32 = LIMIT) -> u32 {\n    \
                  return value;\n};\n\nconst g := fn() -> u32 {\n    let hidden: u32 = 2;\n    return f() + hidden;\n};\n";
    assert_eq!(checked(source), []);
    let caller = source.replace("value: u32 = LIMIT", "value: u32 = hidden");
    assert_eq!(checked(&caller), [("N0008".to_owned(), 5)], "a local of a caller is no name of the default");
}
