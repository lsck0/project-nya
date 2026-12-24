//! Calls: the choice among a name's overloads and the diagnostics of a call's arguments.

use frontend::diagnostic::Code;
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
pub(super) fn checked(source: &str) -> Vec<(String, u64)> {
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

/// A function whose body is forgotten names a type, and each use of it as a function says where that stands.
#[test]
fn a_forgotten_body_is_said_at_a_method_call_and_beside_an_overload() {
    let method = "scope main;\n\nconst Hero := struct {\n    health: u32;\n};\n\n\
                  const Hero.heal := fn(hero: *Hero) -> u32;\n\nconst f := fn(hero: *Hero) -> u32 {\n    \
                  return CALL;\n};\n";
    for call in ["hero.heal()", "Hero.heal(hero)"] {
        let source = method.replace("CALL", call);
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [(Code::BodyMissing.to_string(), 10)], "{call}");
        let declared = &diagnostics[0]["spans"][1];
        assert_eq!((declared["line"].as_u64(), &declared["primary"]), (Some(7), &false.into()), "{call}: {declared}");
    }
    let body = "const pair := fn(value: u8) -> u8 { return value; };\n";
    let other = "const pair := fn(value: b8) -> b8 { return value; };\n";
    let forgotten = "const pair := fn(value: u16) -> u16;\n";
    for (declarations, line) in [([body, forgotten, other], 3), ([forgotten, body, other], 2)] {
        let source = format!("scope main;\n{}", declarations.concat());
        assert_eq!(checked(&source), [(Code::BodyMissing.to_string(), line)], "{source}");
    }
}

const CONVERTED_CALLS: &str = "scope main;

const Hero := struct { health: u32; };

const Hero.add := fn(hero: *Hero, value: u32) -> u32 { return value; };
const Hero.see := fn(hero: *Hero, value: *u32) -> u32 { return 1; };
const Hero.each := fn(hero: *Hero, value: u32) -> u32 { return value; };
const Hero.each := fn(hero: *Hero, value: b8) -> u32 { return 1; };

const add := fn(value: u32) -> u32 { return value; };
const see := fn(value: *u32) -> u32 { return 1; };
const each := fn(value: u32) -> u32 { return value; };
const each := fn(value: b8) -> u32 { return 1; };

const same := fn(kept: $T, value: u32) -> u32 { return value; };
const same_see := fn(kept: $T, value: *u32) -> u32 { return 1; };
const same_each := fn(kept: $T, value: u32) -> u32 { return value; };
const same_each := fn(kept: $T, value: b8) -> u32 { return 1; };
const pair := fn(left: $T, right: T) -> u32 { return 1; };

const f := fn(hero: *Hero, n: u8, number: u32, truth: b8, big: u64, pointer: *u32, writing: *mut u32, narrow: *u8) {
    let y := STATEMENT;
};
";

/// A function whose first parameter is not of its type is called through the type only, R-185, though the value would
/// widen into that parameter.
#[test]
fn a_receiver_never_converts_into_the_first_parameter() {
    let called = |call: &str| {
        checked(&format!(
            "scope main;\n\nconst u8.wide := fn(value: u32) -> u32 {{ return value; }};\n\n\
             const f := fn(n: u8) {{\n    let y := {call};\n}};\n"
        ))
    };
    assert_eq!(called("n.wide()"), [(Code::TypeMismatch.to_string(), 6)]);
    assert_eq!(called("u8.wide(n)"), [], "through the type it is an argument");
}

/// Runs `nya check` over a call of `CONVERTED_CALLS`: its exit code and what it wrote, without the places.
fn converted_call(call: &str) -> (u8, Vec<String>, String) {
    let platform = platform_with_std(Seed(0));
    let source = CONVERTED_CALLS.replace("STATEMENT", call);
    let (code, errors) = check_error_text(&platform, source.as_bytes());
    if code == 2 {
        return (code, Vec::new(), errors);
    }
    let (_, _, diagnostics) = check_run(&platform, source.as_bytes());
    let codes = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    (code, codes, String::new())
}

/// A direct call, a method's and a generic one take the same arguments by the same conversions, R-185, R-282.
#[test]
fn a_direct_a_method_and_a_generic_call_convert_their_arguments_alike() {
    const PENDING: &str = "nya check: not supported yet: P2\n";
    let accepted = (0, Vec::new(), String::new());
    let refused = |code: Code| (1, vec![code.to_string()], String::new());
    let pending = (2, Vec::new(), PENDING.to_owned());
    let table = [
        ("add", "number", accepted.clone()),
        ("add", "n", accepted.clone()),
        ("add", "pointer", accepted.clone()),
        ("add", "writing", accepted.clone()),
        // A value read and then widened is lowered from P2 on.
        ("add", "narrow", pending.clone()),
        ("add", "big", refused(Code::TypeMismatch)),
        ("add", "truth", refused(Code::TypeMismatch)),
        ("see", "pointer", accepted.clone()),
        ("see", "writing", accepted.clone()),
        ("see", "narrow", refused(Code::TypeMismatch)),
        ("each", "number", accepted.clone()),
        ("each", "truth", accepted),
        ("each", "n", pending.clone()),
        ("each", "pointer", pending.clone()),
        ("each", "narrow", pending),
        ("each", "big", refused(Code::ArgumentsInvalid)),
    ];
    for (function, argument, expected) in table {
        let generic = if function == "add" { "same".to_owned() } else { format!("same_{function}") };
        for call in [
            format!("{function}({argument})"),
            format!("Hero.{function}(hero, {argument})"),
            format!("hero.{function}({argument})"),
            format!("{generic}(truth, {argument})"),
        ] {
            assert_eq!(converted_call(&call), expected, "{call}");
        }
    }
}

/// A `$T` is bound by the first argument that names it and by equality, R-051, so the second one never widens into it.
#[test]
fn an_argument_never_widens_into_a_type_another_one_binds() {
    assert_eq!(converted_call("pair(number, number)"), (0, Vec::new(), String::new()));
    let refused = (1, vec![Code::TypeMismatch.to_string()], String::new());
    assert_eq!(converted_call("pair(number, n)"), refused);
}
