//! Expansions keep the identity of the form they came from: an error inside one names the form as written, at the
//! use, with no note showing the prelude's expansion and one showing a user operator's, R-272.

use harness::sim::Seed;

use super::check::{STD_PATH, check_run, platform_with_std, primary_of};

/// Words of the core forms the prelude's `if`, `if let` and `for` expand to, which the tests' sources never write, so
/// a span or note holding one shows an expansion.
const EXPANSION_WORDS: &[&str] = &["switch", "case", "loop", "break", "next()"];

fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One error at the use of `form` on `line`, its message naming the form, no span inside `std/` and no span or note
/// showing an expansion.
fn form_error_assert(source: &[u8], form: &str, line: u64) {
    let written = String::from_utf8_lossy(source);
    assert!(EXPANSION_WORDS.iter().all(|word| !written.contains(word)), "the source writes no expansion word");
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one error inside `{form}`: {diagnostics:?}");
    let diagnostic = &diagnostics[0];
    let message = diagnostic["message"].as_str().expect("a message");
    assert!(message.contains(&format!("`{form}`")), "the message names `{form}` as written: {message}");
    assert_eq!(primary_of(diagnostic)["line"].as_u64(), Some(line), "the error is at the use: {diagnostic}");
    for span in diagnostic["spans"].as_array().expect("spans") {
        let file = span["file"].as_str().expect("a span names its file");
        assert!(!file.starts_with(STD_PATH), "no span points into the prelude's template: {span}");
        let text = span["text"].as_str().expect("a span's text");
        assert!(EXPANSION_WORDS.iter().all(|word| !text.contains(word)), "no span shows an expansion: {span}");
    }
    for note in diagnostic["notes"].as_array().expect("notes") {
        let text = note["text"].as_str().expect("a note's text");
        assert!(
            EXPANSION_WORDS.iter().all(|word| !text.contains(word)),
            "no note shows the prelude's expansion: {note}"
        );
    }
}

#[test]
fn r272_error_inside_for_names_the_for_at_the_use() {
    let source = b"scope main;\n\nconst Point := struct {\n    x: s32;\n    y: s32;\n};\n\nconst sum := fn(point: Point) -> s32 {\n    let mut total: s32 = 0;\n    for coordinate in point {\n        total = total + coordinate;\n    }\n    return total;\n};\n";
    form_error_assert(source, "for", 10);
}

#[test]
fn r272_error_inside_if_let_names_the_if_let_at_the_use() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst report := fn(count: u32) {\n    if let .some(value) := count {\n        io.print_line(\"some\");\n    } else {\n        io.print_line(\"none\");\n    }\n};\n";
    form_error_assert(source, "if let", 6);
}

#[test]
fn r272_error_inside_if_names_the_if_at_the_use() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\nconst report := fn(count: u32) {\n    if count {\n        io.print_line(\"some\");\n    }\n};\n";
    form_error_assert(source, "if", 6);
}

#[test]
fn r272_error_inside_a_user_operator_is_at_the_use_with_its_expansion() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst meta := scope \"std/meta\";\n\nconst Price := struct {\n    cents: s64;\n};\n\nconst Price.(_ + _) := fn(left: Price, $right: meta.Code) -> meta.Code {\n    return quote { Price.{ cents = $left.cents + $right } };\n};\n\nconst raised := fn(price: Price) -> Price {\n    return price + true;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one error inside the operator's expansion: {diagnostics:?}");
    let primary = primary_of(&diagnostics[0]);
    assert_eq!(primary["line"].as_u64(), Some(14), "the error is at the use: {primary}");
    assert_eq!(primary["text"], "price + true", "the use as written: {primary}");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    assert!(
        message.contains("`+`") || message.contains("`Price.(_ + _)`"),
        "the message names the user's operator as written: {message}"
    );
    let notes = diagnostics[0]["notes"].as_array().expect("notes");
    let expansion = notes
        .iter()
        .filter(|note| collapsed(note["text"].as_str().unwrap_or_default()).contains("price.cents + true"))
        .count();
    assert_eq!(expansion, 1, "one note shows the user operator's expansion: {notes:?}");
}
