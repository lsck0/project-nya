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
