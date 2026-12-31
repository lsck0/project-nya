//! A control form wherever an expression stands, R-061, as text: both parsers of R-007 and `nya format` take every
//! form in every place of `fuzz::control_forms`, and one that only parentheses make clear is one error that says so.

use std::collections::BTreeSet;

use frontend::diagnostic::{Applicability, Code, FileId};
use frontend::format::format;
use frontend::syntax::{SyntaxTree, TokenKind, parse};
use fuzz::control_forms::{
    FORMS, FORMS_WITHOUT_RESULT, TYPES, form_program, form_without_result_program, untyped_form_program, untyped_forms,
};
use fuzz::grammar::{Agreement, parse_compare};

fn body_parse(source: &str) -> SyntaxTree {
    parse(source.as_bytes(), FileId(0), "main")
}

fn body_of_main(statements: &str) -> String {
    format!("scope main;\n\nconst main := fn() {{\n    {statements}\n}};\n")
}

fn agrees(source: &str) {
    assert_eq!(parse_compare(source.as_bytes()), Ok(Agreement::Accepted), "{source}");
}

#[test]
fn r061_both_parsers_and_the_formatter_take_a_form_in_every_place() {
    let typed = FORMS.iter().map(|form| (form.name, form_program(form)));
    let without_result = FORMS_WITHOUT_RESULT.iter().map(|form| (form.name, form_without_result_program(form)));
    let untyped = TYPES.iter().flat_map(|place_type| {
        untyped_forms(place_type).map(move |form| (form.name, untyped_form_program(form, place_type)))
    });
    for (name, source) in typed.chain(without_result).chain(untyped) {
        let tree = body_parse(&source);
        assert_eq!(tree.diagnostics, [], "{name}\n{source}");
        agrees(&source);
        let formatted = format(source.as_bytes(), FileId(0), "main").expect("a program without errors is formatted");
        assert_eq!(format(&formatted, FileId(0), "main").as_ref(), Ok(&formatted), "{name}");
        agrees(&String::from_utf8(formatted).expect("the format is UTF-8"));
    }
}

const GRAMMAR: &str = include_str!("../../editors/tree-sitter-nya/grammar.js");

/// The text of `grammar.js` from `start` to the next `end`.
fn grammar_part(start: &str, end: &str) -> &'static str {
    let (_, behind) = GRAMMAR.split_once(start).expect("the grammar has the part");
    behind.split_once(end).expect("the part ends").0
}

fn quoted_words(text: &'static str) -> impl Iterator<Item = &'static str> {
    text.split('"').skip(1).step_by(2)
}

/// What a form starts with: a word, or the first character of one that starts with none.
fn form_opener(text: &str) -> &str {
    let length = text.bytes().take_while(u8::is_ascii_lowercase).count();
    &text[..length.max(1)]
}

/// The tables of `fuzz::control_forms` name each form that the parser opens, as a whole value and behind an operator,
/// and each that the grammar does, so a form that joins either list joins every test over the tables.
#[test]
fn r061_the_table_of_forms_holds_each_form_of_both_parsers() {
    let texts: Vec<&str> =
        FORMS.iter().map(|form| form.text).chain(FORMS_WITHOUT_RESULT.iter().map(|form| form.text)).collect();
    let openers: BTreeSet<&str> = texts.iter().map(|text| form_opener(text)).collect();

    // A type or a value of one word, a prefix operator, and a function, which is no control form.
    let operands = ["true", "false", "struct", "union", "enum", "distinct", "scope", "not", "mut", "fn", "let"];
    let reserved: Vec<&str> = quoted_words(grammar_part("const RESERVED_WORDS = [", "];")).collect();
    assert!(reserved.iter().all(|word| TokenKind::keyword(word.as_bytes()).is_some()), "{reserved:?}");
    for before in ["", "1 + "] {
        let is_opened = |opener: &&str| {
            // A mark's name touches its `@`.
            let behind = if *opener == "@" { "a" } else { " " };
            let tree = body_parse(&body_of_main(&format!("let v := {before}{opener}{behind}")));
            !tree.diagnostics[0].message.ends_with(&format!("found `{opener}`"))
        };
        let starts = reserved.iter().copied().chain(["{", "[", "@"]).filter(|start| !operands.contains(start));
        let opened: BTreeSet<&str> = starts.filter(is_opened).collect();
        assert_eq!(opened, openers, "behind `{before}`");
    }

    let rule = grammar_part("_control_form: ($) =>", "\n\n");
    let mut in_grammar: BTreeSet<&str> = rule
        .split("$.")
        .skip(1)
        .map(|name| {
            let length = name.bytes().take_while(|byte| byte.is_ascii_lowercase() || *byte == b'_').count();
            &name[..length]
        })
        .collect();
    for form_of_words in ["form", "_reserved_form_closed", "_reserved_form_open"] {
        assert!(in_grammar.remove(form_of_words), "{rule}");
    }
    let kind_of = |opener: &str| match opener {
        "{" => Some("block"),
        "[" => Some("capture_block"),
        "@" => Some("marked_block"),
        "block" => Some("labeled_block"),
        "switch" => Some("switch_expression"),
        "loop" => Some("loop_expression"),
        "asm" => Some("asm_expression"),
        "quote" => Some("quote_expression"),
        _ => None,
    };
    assert_eq!(openers.iter().filter_map(|opener| kind_of(opener)).collect::<BTreeSet<_>>(), in_grammar);
    let nested = grammar_part("const NESTED_FORM_WORDS = [", "];");
    let leading = grammar_part("const LEADING_FORM_WORDS = [", "];");
    let words: BTreeSet<&str> = quoted_words(nested).chain(quoted_words(leading)).chain(["unroll"]).collect();
    let worded: BTreeSet<&str> = openers.iter().copied().filter(|opener| kind_of(opener).is_none()).collect();
    assert_eq!(worded, words);
}

#[test]
fn r061_a_form_ends_the_operators_it_stands_behind() {
    for statements in [
        "let v := a + { b };",
        "let v := a * b - [b] { b };",
        "let v := not if a { b } else { c };",
        "let v := -switch a { case _: b; };",
        "let v := a and block:out { break out b; };",
        "a = b + if c { d } else { e };",
        "a += b + if c { d } else { e };",
        "go(a + if b { c } else { d }, e);",
        "if a: return b + if c { d } else { e };",
        "return a or loop { return; };",
        "let v := a + @trace(\"b\") { c };",
        "let v := a + quote { b };",
        "let v := a + with b = c { d };",
        "let v := a + unroll for b in c { d };",
        "return a + tail b(c);",
        "switch a { case 0: b + if c { d } else { e }; case _: b; }",
        "if a { b } else { c }\n    -d;",
    ] {
        let source = body_of_main(statements);
        assert_eq!(body_parse(&source).diagnostics, [], "{statements}");
        agrees(&source);
    }
}

/// The block of a form in the head of another would read as the outer one's, and an operator behind a block as a part
/// of the block's value. Each is one error whose fix writes the parentheses.
#[test]
fn r270_a_form_that_only_parentheses_make_clear_is_one_error_that_writes_them() {
    for (written, fixed) in [
        ("if if a { b } else { c } { d(); }", "if (if a { b } else { c }) { d(); }"),
        ("if switch a { case _: b; } { d(); }", "if (switch a { case _: b; }) { d(); }"),
        ("if switch a { case _: b; } and c { d(); }", "if (switch a { case _: b; }) and c { d(); }"),
        ("while if a { b } else { c } { d(); }", "while (if a { b } else { c }) { d(); }"),
        (
            "while if a { b } else { c } limit iterations 9 { d(); }",
            "while (if a { b } else { c }) limit iterations 9 { d(); }",
        ),
        ("for x in if a { b } else { c } { d(); }", "for x in (if a { b } else { c }) { d(); }"),
        ("if if a { b } else { c } and d { e(); }", "if (if a { b } else { c }) and d { e(); }"),
        ("if if a { b } else { c }: return;", "if (if a { b } else { c }): return;"),
        ("if a == if b { c } else { d } { e(); }", "if a == (if b { c } else { d }) { e(); }"),
        ("if a == if b { c } else { d } and e { f(); }", "if a == (if b { c } else { d }) and e { f(); }"),
        ("if let x := if a { b } else { c } { d(); }", "if let x := (if a { b } else { c }) { d(); }"),
        ("switch a + if b { c } else { d } { case _: {}; }", "switch a + (if b { c } else { d }) { case _: {}; }"),
        ("let v := if a { b } else { c } + d;", "let v := (if a { b } else { c }) + d;"),
        ("let v := a - if b { c } else { d } - e;", "let v := a - (if b { c } else { d }) - e;"),
        ("let v := { a } + b;", "let v := ({ a }) + b;"),
        ("let v := if a { b } else { c }!;", "let v := (if a { b } else { c })!;"),
        ("return if a { b } else { c }.size;", "return (if a { b } else { c }).size;"),
        ("go(if a { b } else { c } == d, e);", "go((if a { b } else { c }) == d, e);"),
        ("let v := a - @trace(\"b\") { c } - d;", "let v := a - (@trace(\"b\") { c }) - d;"),
        ("let v := @trace(\"b\") { c } - d;", "let v := (@trace(\"b\") { c }) - d;"),
        ("let v := a - quote { b } - c;", "let v := a - (quote { b }) - c;"),
        ("let v := quote { b }.size;", "let v := (quote { b }).size;"),
        ("if a == @trace(\"b\") { c } { d(); }", "if a == (@trace(\"b\") { c }) { d(); }"),
        ("if @trace(\"b\") { c } and a { d(); }", "if (@trace(\"b\") { c }) and a { d(); }"),
        ("while a == quote { b } { d(); }", "while a == (quote { b }) { d(); }"),
        ("switch a + quote { b } { case _: {}; }", "switch a + (quote { b }) { case _: {}; }"),
        // A block or an operator on a later line is still the outer form's.
        ("if if a { b } else { c }\n    { d(); }", "if (if a { b } else { c })\n    { d(); }"),
        ("while switch a { case _: b; } // {\n    { d(); }", "while (switch a { case _: b; }) // {\n    { d(); }"),
        ("if if a { b } else { c }\n    and d { e(); }", "if (if a { b } else { c })\n    and d { e(); }"),
        ("let v := a + if b { c } else { d }\n    + e;", "let v := a + (if b { c } else { d })\n    + e;"),
        ("let v := { a }\n    - b;", "let v := ({ a })\n    - b;"),
        ("let v := { a } + { b };", "let v := ({ a }) + { b };"),
    ] {
        let source = body_of_main(written);
        let tree = body_parse(&source);
        assert_eq!(tree.diagnostics.len(), 1, "{written}: {:?}", tree.diagnostics);
        assert_eq!(tree.diagnostics[0].code, Code::UnexpectedToken, "{written}");
        let edits: Vec<_> = tree.diagnostics[0].edits.iter().map(|edit| (edit.span, edit.text.as_str())).collect();
        assert!(tree.diagnostics[0].edits.iter().all(|edit| edit.applicability == Applicability::Certain), "{written}");
        assert_eq!(edits.len(), 2, "{written}");
        let mut applied = source.clone();
        for (span, text) in edits.iter().rev() {
            applied.replace_range(span.start as usize..span.end as usize, text);
        }
        assert_eq!(applied, body_of_main(fixed), "{written}");
        assert_eq!(body_parse(&applied).diagnostics, [], "{fixed}");
        agrees(&applied);
        let agreement = parse_compare(source.as_bytes());
        assert!(
            agreement.as_ref().is_ok_and(|&agreement| agreement != Agreement::Accepted),
            "{written}: {agreement:?}"
        );
    }
}
