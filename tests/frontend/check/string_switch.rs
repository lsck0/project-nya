//! `switch` over a `String`, R-111: its patterns, its coverage and its refusals.

use harness::sim::Seed;

use super::super::check::{check_run, platform_with_std};

/// The exit code and the messages of a function that ends in `switch word { <arms> }`.
fn arms_run(arms: &str) -> (u8, Vec<String>) {
    let source = format!(
        "scope main;\n\nconst NAME := \"named\";\n\nconst rank := fn(word: String, reached: *String) -> u64 {{\n    \
         return switch word {{ {arms} }};\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let messages = diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default().to_owned());
    (code, messages.collect())
}

#[test]
fn a_case_takes_texts_constants_names_and_guards() {
    for arms in [
        "case \"a\": 1; case _: 0;",
        "case \"a\", \"b\": 1; case \"\": 2; case _: 0;",
        "case NAME: 1; case _: 0;",
        "case \"a\" if word.count > 3: 1; case \"a\": 2; case _: 0;",
        "case \"a\": 1; case other: other.count;",
        "case whole @ \"a\": whole.count; case other if other.count > 3: 1; case _: 0;",
        "case _: 0;",
    ] {
        assert_eq!(arms_run(arms), (0, Vec::new()), "{arms}");
    }
}

#[test]
fn a_text_twice_or_no_catch_all_or_another_type_is_one_error() {
    for arms in [
        "case \"a\": 1; case \"a\": 2; case _: 0;",
        "case NAME: 1; case \"named\": 2; case _: 0;",
        "case \"a\": 1;",
        "case 1: 1; case _: 0;",
        "case 'a': 1; case _: 0;",
        "case 'a' ..= 'b': 1; case _: 0;",
        "case ('a' ..= 'b'): 1; case _: 0;",
        "case \"a\" ..= \"b\": 1; case _: 0;",
    ] {
        let (code, messages) = arms_run(arms);
        assert_eq!((code, messages.len()), (1, 1), "{arms}: {messages:?}");
    }
}

/// The arms of a `switch` whose values are the two of `values`, over a string and over an integer.
fn switches_alike(values: [&str; 2]) -> [String; 2] {
    let [first, other] = values;
    [("text", "\"x\""), ("number", "1")]
        .map(|(scrutinee, case)| format!("switch {scrutinee} {{ case {case}: {first}; case _: {other}; }}"))
}

/// The exit code and the diagnostics' codes and messages of `declarations` and a function that holds `statement`.
fn judged(declarations: &str, statement: &str) -> (u8, Vec<String>) {
    let source = format!(
        "scope main;\n\nconst Either := union {{ @implicit whole: u16; @implicit letter: char; }};\n\
         const same := fn(value: $T) -> T {{ return value; }};\n\
         const both := fn(left: $T, right: T) -> T {{ return right; }};\n\
         const one := fn(value: u16) -> u16 {{ return value; }};\n\
         const chosen := fn(value: u8) -> u8 {{ return value; }};\n\
         const chosen := fn(value: String) -> String {{ return value; }};\n{declarations}\n\
         const judge := fn(text: String, number: u64, is_first: b8, byte: u8, cells: u8[9]) -> u8 {{\n    \
         {statement}\n    return byte;\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let told = |diagnostic: &serde_json::Value| format!("{} {}", diagnostic["code"], diagnostic["message"]);
    (code, diagnostics.iter().map(told).collect())
}

/// R-061, R-111: where no place says a type at once, the arms of a `switch` over a string wait for one as those of one
/// over an integer do, whatever literals they are and wherever it stands.
#[test]
fn a_switch_over_a_string_is_judged_as_one_over_an_integer() {
    let values = [
        ["2", "3"],
        ["2.5", "1"],
        ["true", "false"],
        ["'q'", "'r'"],
        ["\"q\"", "\"r\""],
        ["(1, 'q')", "(2, 'r')"],
        ["{ 2 }", "1 + 2"],
        ["1 << byte", "3"],
        ["2", "byte"],
        ["byte", "3"],
        ["2", ".none"],
        ["2", "{ return 7; }"],
        ["{ return 7; }", "{ return 8; }"],
        ["2", "true"],
        ["if is_first { 2 } else { 3 }", "4"],
        ["switch text { case \"y\": 2; case _: 3; }", "4"],
    ];
    let places = [
        "let taken := {};",
        "let taken := ({});",
        "let taken := { let held := 1; {} };",
        "let taken: u16 = {};",
        "let taken: ?u16 = {};",
        "let taken: Either = {};",
        "let taken := 1 + {};",
        "let taken := ({}) + 1;",
        "let taken := byte * {};",
        "let taken := ({}) == ({});",
        "let taken := -{};",
        "let taken := not {};",
        "let taken := cells[{}];",
        "for index in 0 .. ({}) { let held := index; }",
        "let taken := 0 ..= {};",
        "let taken := same({});",
        "let taken := both(byte, {});",
        "let taken := both({}, byte);",
        "let taken := one({});",
        "let taken := chosen({});",
        "let taken := ({}, 5);",
        "let taken := if is_first { {} } else { 5 };",
        "let taken := if is_first { byte } else { {} };",
        "let taken := switch number { case 5: {}; case _: 6; };",
        "let mut taken: u8 = 0; taken = {};",
        "let mut taken: u8 = 0; taken += {};",
        "if ({}) { let held := 1; }",
        "let taken := is_first and {};",
        "let .{ count as held } := {};",
        "return {};",
        "{};",
    ];
    let mut clean_count = 0;
    for pair in values {
        let [over_string, over_integer] = switches_alike(pair);
        for place in places {
            let statement = place.replace("{}", &over_string);
            let found = judged("", &statement);
            assert_eq!(found, judged("", &place.replace("{}", &over_integer)), "{statement}");
            clean_count += usize::from(found.0 == 0);
        }
        let constant = |scrutinee: &str, case: &str| {
            format!("const HELD := switch {scrutinee} {{ case {case}: {}; case _: {}; }};", pair[0], pair[1])
        };
        let found = judged(&constant("\"x\"", "\"x\""), "let held := HELD;");
        assert_eq!(found, judged(&constant("1", "1"), "let held := HELD;"), "a constant of {pair:?}");
    }
    assert!(clean_count > 100, "only {clean_count} of the forms check clean");
}
