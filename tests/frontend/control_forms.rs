//! A control form wherever an expression stands, R-061, as text: both parsers of R-007 and `nya format` take every
//! form in every place of `fuzz::control_forms`, and one that only parentheses make clear is one error that says so.

use frontend::diagnostic::{Applicability, Code, FileId};
use frontend::format::format;
use frontend::syntax::{SyntaxTree, parse};
use fuzz::control_forms::{FORMS, form_program};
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
    for form in FORMS {
        let source = form_program(form);
        let tree = body_parse(&source);
        assert_eq!(tree.diagnostics, [], "{}", form.name);
        agrees(&source);
        let formatted = format(source.as_bytes(), FileId(0), "main").expect("a program without errors is formatted");
        assert_eq!(format(&formatted, FileId(0), "main").as_ref(), Ok(&formatted), "{}", form.name);
        agrees(&String::from_utf8(formatted).expect("the format is UTF-8"));
    }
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
