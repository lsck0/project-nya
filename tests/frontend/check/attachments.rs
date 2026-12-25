//! What a scope attaches and declares free: the errors of a name declared twice, R-186, of a foreign attachment the
//! type's own scope already has, R-222, of a function a field hides, R-185, and of an operator's name, R-192.

use super::super::check::{MAIN, codes_and_lines, project_check};

const MONEY: (&str, &str) = (
    "money.nl",
    "scope money;\n\npub const Price := struct {\n    cents: u32;\n};\n\n\
     pub const Price.half := fn(price: Price) -> Price {\n    return price;\n};\n\n\
     const Price.hidden := fn(price: Price) -> Price {\n    return price;\n};\n",
);

/// The codes and lines of the errors of a main file that declares `declarations` from its line 5 on.
fn declared(declarations: &str) -> Vec<(String, u64)> {
    let main = format!("scope main;\n\nconst .{{ Price }} := scope \"money\";\n\n{declarations}");
    codes_and_lines(&project_check(&[(MAIN, &main), MONEY]).1)
}

fn duplicate(line: u64) -> [(String, u64); 1] {
    [("N0030".to_owned(), line)]
}

#[test]
fn a_second_declaration_no_use_tells_apart_is_an_error_at_it() {
    let body = "fn(value: u8) -> u8 {\n    return value;\n};\n";
    let other = "fn(value: b8) -> u8 {\n    return 1;\n};\n";
    for name in ["f", "u8.f", "(_<+>)", "(shout _)", "(+-_)"] {
        assert_eq!(declared(&format!("const {name} := {body}const {name} := {other}")), [], "{name} overloads");
        assert_eq!(declared(&format!("const {name} := {body}const {name} := {body}")), duplicate(8), "{name}");
    }
    let prefix_beside_postfix = format!("const (+-_) := {body}const (_+-) := {body}");
    assert_eq!(declared(&prefix_beside_postfix), [], "a prefix and a postfix are two names");
}

#[test]
fn a_foreign_attachment_of_a_name_the_types_scope_has_is_an_error_at_it() {
    let attached = |name: &str| format!("const Price.{name} := fn(price: Price) -> u8 {{\n    return 1;\n}};\n");
    assert_eq!(declared(&attached("half")), duplicate(5));
    assert_eq!(declared(&attached("hidden")), [], "a private one is not seen, R-222");
    assert_eq!(declared(&attached("(-_)")), []);
    assert_eq!(declared(&attached("cents")), duplicate(5), "a field's name, R-185");
}

#[test]
fn an_operators_name_states_its_operands_and_is_not_the_languages() {
    let unary = "fn(value: u8) -> u8 {\n    return value;\n};\n";
    assert_eq!(
        declared(&format!("@precedence(.add) const (_ <+> _) := {unary}")),
        [("N0012".to_owned(), 5)],
        "two marked, one taken"
    );
    assert_eq!(declared(&format!("const (raise _ by _) := {unary}")), [("N0012".to_owned(), 5)]);
    for name in ["(&_)", "(*_)", "(not _)"] {
        assert_eq!(declared(&format!("const {name} := {unary}")), [("N0015".to_owned(), 5)], "{name}");
    }
}

#[test]
fn a_form_no_use_reaches_is_refused_where_it_is_declared() {
    let refused =
        [("(plus _ _)", 2, "(plus _ to _)"), ("(raise up _)", 1, "(raise _)"), ("(shout _ or _)", 2, "(shout _ to _)")];
    for (name, count, form) in refused {
        let parameters = ["left: u8", "right: u8"][..count].join(", ");
        let main = format!("scope main;\n\nconst {name} := fn({parameters}) -> u8 {{\n    return left;\n}};\n");
        let diagnostics = project_check(&[(MAIN, &main)]).1;
        assert_eq!(codes_and_lines(&diagnostics), [("N0015".to_owned(), 3)], "{name}");
        let text = diagnostics[0].to_string();
        assert!(text.contains("leading word"), "{name} names the forms that work: {text}");
        assert!(text.contains(form), "{name} names the forms that work: {text}");
    }
    for name in ["(plus _ to _)", "(combine _ with _)"] {
        assert_eq!(declared(&format!("const {name} := fn(left: u8, right: u8) -> u8 {{\n    return left;\n}};\n")), []);
    }
    assert_eq!(declared("const (raise _ up) := fn(left: u8) -> u8 {\n    return left;\n};\n"), []);
}
