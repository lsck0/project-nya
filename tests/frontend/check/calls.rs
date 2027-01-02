//! Calls: the choice among a name's overloads and the diagnostics of a call's arguments.

use frontend::diagnostic::Code;
use harness::sim::Seed;

use crate::lines::line_of;

use super::super::check::{
    MAIN, SOURCE_PATH, assert_one_edit, check_error_text, check_one_error, check_run, codes_and_lines, edits_apply,
    error_line, platform_with_std, primaries, primary_positions, project_located, run_output,
};
use super::super::meta::{checks_clean, diagnostic_position};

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
    let source = b"scope main;\n\nconst h := fn(value: u8) -> u8 {\n    return value;\n};\n\nconst g := fn(value: s8) -> s8 {\n    return value;\n};\n\nconst g := fn(value: b8) -> b8 {\n    return value;\n};\n\nconst work := fn(text: String) {\n    let wide := g(h(text));\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let found = codes_and_lines(&diagnostics);
    assert_eq!(found, [("N0009".to_owned(), 16)], "the argument's error, and nothing of the choice over it, R-282");
}

/// Where only a literal tells the overloads apart, it takes its default, R-261.
#[test]
fn overloads_a_literal_alone_tells_apart_take_its_default() {
    let called = |types: [&str; 2], wanted: &str| {
        let overloads: String = types
            .iter()
            .map(|value| format!("const f := fn(value: {value}) -> {value} {{\n    return value;\n}};\n\n"))
            .collect();
        checked(&format!("scope main;\n\n{overloads}const main := fn() {{\n    let chosen: {wanted} = f(5);\n}};\n"))
    };
    assert_eq!(called(["u8", "s32"], "s32"), []);
    assert_eq!(called(["u8", "u64"], "u8"), [], "the type wanted chooses first");
    let undecided = "scope main;\n\nconst f := fn(value: u8) {};\nconst f := fn(value: u64) {};\n\n\
        const main := fn() {\n    f(5);\n};\n";
    assert_eq!(checked(undecided), [(Code::OverloadAmbiguous.to_string(), 7)], "neither takes the default");
}

/// An overload that a pointer reaches by being read fits exactly, R-283, and one by a conversion where no other does,
/// R-282.
#[test]
fn an_overload_a_pointer_reaches_is_chosen() {
    for (parameters, argument) in
        [("*u32 *u8", "*mut u32"), ("u32 b8", "*u32"), ("u32 u64", "*u32"), ("u64 b8", "*mut u32")]
    {
        let overloads: String = parameters
            .split(' ')
            .map(|parameter| format!("const read := fn(p: {parameter}) -> u8 {{\n    return 1;\n}};\n\n"))
            .collect();
        let source =
            format!("scope main;\n\n{overloads}const f := fn(p: {argument}) -> u8 {{\n    return read(p);\n}};\n");
        assert_eq!(checked(&source), [], "{parameters} {argument}");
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

/// The errors of `f`, whose body ends in `value` at line 5 without a `;`.
fn last_value_checked(result: &str, value: &str) -> Vec<serde_json::Value> {
    let source =
        format!("scope main;\n\nconst f := fn(value: u8){result} {{\n    let one := value;\n    {value}\n}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{source}");
    diagnostics
}

#[test]
fn a_body_ending_in_a_value_is_one_error_at_it() {
    for value in ["2", "value", "f(value)"] {
        let diagnostics = last_value_checked(" -> u8", value);
        assert_eq!(codes_and_lines(&diagnostics), [("N0040".to_owned(), 5)], "R-050: `{value}`");
        let edits = diagnostics[0]["edits"].as_array().expect("its edits");
        let texts: Vec<_> = edits.iter().map(|edit| (edit["applicability"].as_str(), edit["text"].as_str())).collect();
        assert_eq!(texts, [(Some("suggested"), Some("return ")), (Some("suggested"), Some(";"))], "`{value}`");
    }
}

#[test]
fn a_function_without_a_value_misses_the_semicolon_of_its_last_line() {
    let diagnostics = last_value_checked("", "f(value)");
    assert_eq!(codes_and_lines(&diagnostics), [("N0003".to_owned(), 5)], "R-141");
    assert_eq!(primary_positions(&diagnostics), [(5, 13)], "the byte after the statement's last token");
    assert_eq!(diagnostics[0]["message"].as_str(), Some("expected `;`, found `}`"));
    assert_eq!(assert_one_edit(&diagnostics[0], "", ";"), "certain");
}

/// The one error of a program whose last body ends in a value without a `;`.
fn last_value_error(declarations: &str) -> serde_json::Value {
    let source = format!("scope main;\n\nconst meta := scope \"std/meta\";\n\n{declarations}\n");
    let (_, code, mut diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{source}: {diagnostics:?}");
    diagnostics.remove(0)
}

#[test]
fn a_last_value_misses_only_its_semicolon_where_the_end_of_the_body_is_right() {
    let declared = "const Failure := union { empty; };\n\
                    const nothing := fn() {};\n\
                    const failing := fn() -> Result(void, Failure) { return .error(.empty); };\n\
                    const leave := fn() -> noreturn { loop {} };\n";
    for (result, value) in [
        ("Result(void, Failure)", "nothing()"),
        ("Result(void, Failure)", "failing()!"),
        ("Result(void, Failure)", "leave()"),
        ("u32", "leave()"),
    ] {
        let error = last_value_error(&format!("{declared}const f := fn() -> {result} {{ {value} }};"));
        assert_eq!(error["code"], "N0003", "`{value}` in a `{result}`: {error}");
        assert_eq!(assert_one_edit(&error, "", ";"), "certain", "`{value}` in a `{result}`");
    }
    // A `;` would drop the failure, so the edits write `return`.
    let error = last_value_error(&format!("{declared}const f := fn() -> Result(void, Failure) {{ failing() }};"));
    assert_eq!(error["code"], "N0040", "R-064: {error}");
    let edits = error["edits"].as_array().expect("its edits");
    assert!(edits.len() == 2 && edits.iter().all(|edit| edit["applicability"] == "suggested"), "{error}");
}

#[test]
fn a_missing_semicolon_is_certain_in_a_generic_function_only_where_no_instance_misses_return() {
    for (body, applicability) in [
        ("const f := fn(value: $T) { f(value) };\nconst g := fn() { f(u8.(1)); };", "certain"),
        ("const f := fn(value: $T) -> T { f(value) };\nconst g := fn(value: void) { f(value); };", "suggested"),
    ] {
        let error = last_value_error(body);
        assert_eq!(error["code"], "N0003", "{body}: {error}");
        assert_eq!(assert_one_edit(&error, "", ";"), applicability, "{body}");
    }
}

/// A template that writes an end of the expression, or moves an operand to it, does not move the edits.
#[test]
fn the_edits_of_a_last_value_stand_around_it_as_written() {
    let templates = "const Pair := struct { first: s32; };\n\
                     const sum := fn(left: s32, right: s32) -> meta.Code { return quote { $left + $right }; };\n\
                     const first_of := fn($pair: meta.Code) -> meta.Code { return quote { $pair.first }; };\n\
                     const (double _ now) := fn($v: meta.Code) -> meta.Code { return quote { $v + $v }; };\n";
    for value in ["base + sum(base, base)", "first_of(pair) + 1", "base + (double base now)"] {
        let source = |result: &str, last: &str| {
            format!(
                "scope main;\n\nconst meta := scope \"std/meta\";\n\n{templates}\
                 const f := fn(base: s32, pair: Pair){result} {{ {last} }};\n"
            )
        };
        for (result, last) in [("", format!("{value};")), (" -> s32", format!("return {value};"))] {
            let written = source(result, value);
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), written.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{written}: {diagnostics:?}");
            let fixed = edits_apply(written.as_bytes(), &diagnostics[0]);
            assert_eq!(String::from_utf8_lossy(&fixed), source(result, &last));
        }
    }
}

#[test]
fn the_last_value_of_a_function_inside_a_body_is_found_in_it() {
    for (body, code) in [
        ("const inner := fn() -> u8 { 2 };\n    g(inner());", "N0040"),
        ("const inner := fn() { g(2) };\n    inner();", "N0003"),
    ] {
        let error = last_value_error(&format!("const g := fn(value: u8) {{}};\nconst f := fn() {{\n    {body}\n}};"));
        assert_eq!((error["code"].as_str(), error["edits"][0]["span"]["line"].as_u64()), (Some(code), Some(7)));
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
fn a_c_import_takes_128_bits() {
    let source = b"scope main;\n\n@c_import const f: fn(value: u128) -> s32;\n";
    let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source);
    assert_eq!((code, errors.as_str()), (0, ""), "R-303 classifies it");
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
const pair := fn(left: $T, right: $T) -> u32 { return 1; };
const wider := fn(left: $T, right: T) -> u32 { return 1; };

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
    assert_eq!(called("n.wide()"), [(Code::NameUnknown.to_string(), 6)], "associated with `u8`, R-185");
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
    let accepted = (0, Vec::new(), String::new());
    let refused = |code: Code| (1, vec![code.to_string()], String::new());
    let table = [
        ("add", "number", accepted.clone()),
        ("add", "n", accepted.clone()),
        ("add", "pointer", accepted.clone()),
        ("add", "writing", accepted.clone()),
        ("add", "narrow", accepted.clone()),
        ("add", "big", refused(Code::TypeMismatch)),
        ("add", "truth", refused(Code::TypeMismatch)),
        ("see", "pointer", accepted.clone()),
        ("see", "writing", accepted.clone()),
        ("see", "narrow", refused(Code::TypeMismatch)),
        ("each", "number", accepted.clone()),
        ("each", "truth", accepted.clone()),
        ("each", "n", accepted.clone()),
        ("each", "pointer", accepted.clone()),
        ("each", "narrow", accepted),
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

/// A `$T` is bound by the first argument that names it and by equality, R-051, so a second `$T` never widens into it.
/// What a parameter written `T` takes widens, R-279, as the table of `argument_judging.rs` holds.
#[test]
fn an_argument_never_widens_into_a_type_another_one_binds() {
    assert_eq!(converted_call("pair(number, number)"), (0, Vec::new(), String::new()));
    let refused = (1, vec![Code::TypeMismatch.to_string()], String::new());
    assert_eq!(converted_call("pair(number, n)"), refused);
    assert_eq!(converted_call("wider(number, n)"), (0, Vec::new(), String::new()));
    assert_eq!(converted_call("wider(n, number)"), refused);
}

const R063_HELPERS: &str = r#"scope helpers;

const BONUS := 2;

pub const restore := fn(amount: u32, bonus: u32 = BONUS) -> u32 {
    return amount + bonus;
};
"#;

const R063_DEFAULTS: &str = r#"scope main;

const helpers := scope "helpers";

const BONUS := "seven";

const Money := struct {
    cents: u64;
};

const Money.(_ + _) := fn(left: Money, right: Money, rounding: u64 = 0) -> Money {
    return .{ cents = left.cents + right.cents + rounding };
};

const heal := fn(amount: u32, bonus: u32 = amount) -> u32 {
    return amount + bonus;
};

const spawn := fn(health: u32, armor: u32 = 1, speed: u32 = armor + 1) -> u32 {
    return health + armor + speed;
};

const use_defaults := fn(left: Money, right: Money) {
    let doubled := heal(5);
    let explicit := heal(5, 1);
    let total := left + right;
    let rounded := (_ + _)(left, right, 1);
    let restored := helpers.restore(3);
    let fresh := spawn(10);
    let armored := spawn(10, 2);
    let full := spawn(10, 2, 3);
};
"#;

const R063_REFUSED: &str = r#"scope main;

const meta := scope "std/meta";

const heal := fn(amount: u32, bonus: u32 = 1) -> u32 {
    return amount + bonus;
};

const misplaced := fn(amount: u32 = 1, target: u32) -> u32 {
    return amount + target;
};

const location_of := fn(site: meta.Location) -> meta.Location {
    return site;
};

const nested := fn(amount: u32, site: meta.Location = location_of(meta.caller())) -> u32 {
    return amount;
};

const use_defaults := fn() {
    let action := heal;
    let short := action(5);
    let full := action(5, 1);
    let here := meta.caller();
};
"#;

#[test]
fn r063_trailing_defaults_are_left_out_and_resolve_where_declared() {
    let files = [(MAIN, R063_DEFAULTS), ("helpers.nl", R063_HELPERS)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, located),
        (0, vec![]),
        "a default reading `amount`, a run of two left out, an operator's left to its default and passed by name, \
         `BONUS` resolved in helpers, where it is an integer, never main's String"
    );
    let files = [(MAIN, R063_REFUSED)];
    let (code, located, _) = project_located(&files);
    let expected = vec![
        error_line(&files, MAIN, "const misplaced"),
        error_line(&files, MAIN, "const nested"),
        error_line(&files, MAIN, "let short"),
        error_line(&files, MAIN, "let here"),
    ];
    assert_eq!(
        (code, primaries(&located)),
        (1, expected),
        "a default before a plain parameter, `meta.caller()` inside a default but not all of it, a function value \
         missing its defaulted argument, `meta.caller()` outside a default"
    );
}

const R063_CALLER_PATH: &str = "target/frontend/r063_caller/main.nl";
const R063_CALLER: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Money := struct {
    cents: u64;
};

const Money.(_ + _) := fn(left: Money, right: Money, site: meta.Location = meta.caller()) -> meta.Location {
    return site;
};

const Narrow := struct {
    value: u32;
};

const Spot := struct {
    site: meta.Location;
};

@implicit
const to_spot := fn(narrow: Narrow, site: meta.Location = meta.caller()) -> Spot {
    return .{ site = site };
};

const spot_of := fn(spot: Spot) -> meta.Location {
    return spot.site;
};

const location_here := fn(site: meta.Location = meta.caller()) -> meta.Location {
    return site;
};

const report := fn(holds: b8, text: String) {
    if holds {
        io.println(text);
    } else {
        io.println("elsewhere");
    }
};

const main := fn() {
    let first := location_here();
    let second := location_here();
    report(first.line == 44 and second.line == 45, "at each call");
    let money: Money = .{ cents = 1 };
    let added := money + money;
    report(added.line == 48 and added.column == 24, "at the operator's symbol");
    let narrow: Narrow = .{ value = 1 };
    let converted := spot_of(narrow);
    report(converted.line == 51 and converted.column == 30, "at the wrap site");
};
"#;

#[test]
fn r063_caller_default_is_the_call_the_operator_or_the_wrap_site() {
    let (code, texts) = run_output(R063_CALLER_PATH, R063_CALLER, "stdout");
    assert_eq!(
        (code, texts),
        (
            0,
            vec!["at each call\n".to_owned(), "at the operator's symbol\n".to_owned(), "at the wrap site\n".to_owned()]
        ),
        "each `site` is its own call's line, an operator use's symbol and a conversion's argument"
    );
}

const PURE_HEAD: &str = "scope main;

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 0;
};

const frame_count := fn() {
    context.counters.frames += 1;
};

const step := fn() {
    frame_count();
};

@c_import const strlen: fn(bytes: *u8) -> u64;

const fill := fn(values: *mut u64[], count: u64) {
    for index in 0..count {
        _ = values.push(index);
    }
};

const Holder := struct {
    values: *mut u64[];
};

";

#[test]
fn r391_pure_functions_are_checked_through_the_call_graph() {
    let platform = platform_with_std(Seed(0));
    let filling = format!(
        "{PURE_HEAD}#pure const squares := fn(count: u64) -> u64[] {{\n    let mut values: u64[] = .{{}};\n    \
         for index in 0..count {{\n        _ = values.push(index * index);\n    }}\n    return values;\n}};\n"
    );
    checks_clean(&platform, &filling, "a pure function fills a local DynamicArray and returns it");
    let path =
        format!("{PURE_HEAD}#pure const total := fn(value: u64) -> u64 {{\n    step();\n    return value;\n}};\n");
    let (_, code, diagnostics) = check_run(&platform, path.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a context write two calls away: {diagnostics:?}");
    let line = line_of(path.as_bytes(), "#pure const total");
    let (file, found, _) = diagnostic_position(&diagnostics[0]);
    assert_eq!((file, found), (Some(SOURCE_PATH), Some(line)), "the error is at the pure function");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    let step = message.find("step").expect("the path names `step`");
    let frame_count = message.find("frame_count").expect("the path names `frame_count`");
    assert!(step < frame_count, "the path runs from `step` to `frame_count`: {message}");
    let untrusted = format!("{PURE_HEAD}#pure const length := fn() -> u64 {{\n    return strlen(\"four\");\n}};\n");
    check_one_error(&platform, untrusted.as_bytes(), "#pure const length", "an unmarked C import is impure");
    let trusted = untrusted.replacen("@c_import const strlen", "#pure(.{ trusted = true }) @c_import const strlen", 1);
    checks_clean(&platform, &trusted, "a C import stating trusted purity is pure");
    let pointer = format!("{PURE_HEAD}#pure const reset := fn(value: *mut u64) {{\n    *value = 0;\n}};\n");
    check_one_error(&platform, pointer.as_bytes(), "#pure const reset", "a pure function takes no `*mut`");
    let reading =
        format!("{PURE_HEAD}#pure const frames := fn() -> u64 {{\n    return context.counters.frames;\n}};\n");
    check_one_error(&platform, reading.as_bytes(), "#pure const frames", "a pure function reads no context field");
    let trapping = format!(
        "{PURE_HEAD}const meta := scope \"std/meta\";\n\n#pure const nonzero := fn(value: u64) -> u64 {{\n    \
         if value == 0 {{\n        meta.trap(.bounds, \"zero\");\n    }}\n    return value;\n}};\n"
    );
    check_one_error(&platform, trapping.as_bytes(), "#pure const nonzero", "an intrinsic with an effect is impure");
    let local = format!(
        "{PURE_HEAD}#pure const filled := fn(count: u64) -> u64[] {{\n    let mut values: u64[] = .{{}};\n    \
         fill(&mut values, count);\n    return values;\n}};\n"
    );
    checks_clean(&platform, &local, "a helper writing only through `&mut` of the caller's own local is pure");
    let allocators = format!(
        "{PURE_HEAD}#pure const allocators_held := fn(count: u64) -> u64 {{\n    _ = context.allocator;\n    \
         _ = context.temporary;\n    return count;\n}};\n"
    );
    checks_clean(&platform, &allocators, "a pure function reads its allocators, the context fields it may read");
    let shared = format!("{PURE_HEAD}#pure const refill := fn(holder: *Holder) {{\n    fill(holder.values, 3);\n}};\n");
    check_one_error(
        &platform,
        shared.as_bytes(),
        "#pure const refill",
        "a helper writing through a `*mut` of non-local data",
    );
}
