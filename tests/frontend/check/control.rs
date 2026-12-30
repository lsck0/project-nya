//! Blocks and their ends: which body returns on every path, and which statement ends one; what a `loop` and a
//! labelled block give their places, and the errors of their jumps.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{
    CORE_PATH, check_error_text, check_run, codes_and_lines, platform_with_std, primary_span,
    text_certain_edits_applied,
};

#[test]
fn a_body_ends_by_leaving_its_last_statement() {
    let platform = platform_with_std(Seed(0));
    let ends = [
        "    { return 1; }\n",
        "    { let inner := value; { return inner; } }\n",
        "    leave();\n",
        "    { leave(); }\n",
        "    return 1;\n    let after: u8 = 1;\n",
        "    leave();\n    let after: u8 = 1;\n",
        "    { return 1; let after: u8 = 1; }\n",
        "    { leave(); }\n    value;\n",
        "    let gone := leave();\n",
        "    let gone: u8 = leave();\n",
        "    return leave();\n",
        "    f(leave());\n",
    ];
    for end in ends {
        let source = format!(
            "scope main;\n\nconst leave := fn() -> noreturn {{\n    leave();\n}};\n\n\
             const f := fn(value: u8) -> u8 {{\n{end}}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "R-050, R-060: {end}{diagnostics:?}");
    }
}

#[test]
fn a_body_whose_end_is_reached_is_one_error() {
    let platform = platform_with_std(Seed(0));
    for body in ["    { let inner := value; }\n", "    let inner := value;\n", "    f(value);\n", ""] {
        let source = format!("scope main;\n\nconst f := fn(value: u8) -> u8 {{\n{body}}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(code, 1, "{diagnostics:?}");
        let end = 4 + body.lines().count() as u64;
        assert_eq!(codes_and_lines(&diagnostics), [("N0016".to_owned(), end)], "R-143: at the closing `}}`: {body}");
    }
}

/// A prelude without the mark a block's type needs is an error at the block, never a function that is not lowered.
#[test]
fn a_block_without_its_language_item_is_one_error() {
    let core_path = Path::new(CORE_PATH);
    for (item, body) in [("noreturn", "{ return 1; }"), ("void", "{ let x := value; } return 1;")] {
        let platform = platform_with_std(Seed(0));
        let core =
            String::from_utf8(platform.files.read(core_path).expect("language/core.nl reads")).expect("it is UTF-8");
        let unmarked = core.replacen(&format!("@lang(.{item})\n"), "\n", 1);
        assert_ne!(core, unmarked, "language/core.nl marks `{item}`");
        platform.files.write(core_path, unmarked.as_bytes()).expect("the simulated file system writes");
        let source = format!("scope main;\n\nconst f := fn(value: u8) -> u8 {{\n    {body}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0014".to_owned(), 4)]), "{item}");
    }
}

/// `@trace("name") { ... }`, R-134, as a statement and as a value, names the phase that brings it.
#[test]
fn a_traced_block_is_not_supported_yet_wherever_it_stands() {
    let platform = platform_with_std(Seed(0));
    for body in ["@trace(\"sum\") {}", "let x: u32 = @trace { 2 };", "let x: u32 = { @trace { 2 } };"] {
        let source = format!("scope main;\n\nconst main := fn() {{\n    {body}\n}};\n");
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P7\n"), "{body}");
    }
}

/// Evaluating an expression of `noreturn` never gives a value, so it stands wherever one is wanted, R-060, R-284.
#[test]
fn a_noreturn_expression_stands_where_any_type_is_wanted() {
    let platform = platform_with_std(Seed(0));
    let uses = [
        "    return leave();\n",
        "    let found: s32 = leave();\n",
        "    return g(leave());\n",
        "    return g(g(leave()));\n",
        "    return named(leave()).left;\n",
    ];
    for body in uses {
        let source = format!(
            "scope main;\n\nconst Pair := struct {{ left: s32; }};\n\nconst leave := fn() -> noreturn {{\n    \
             leave();\n}};\n\nconst g := fn(value: s32) -> s32 {{\n    return value;\n}};\n\n\
             const named := fn(pair: Pair) -> Pair {{\n    return pair;\n}};\n\nconst f := fn() -> s32 {{\n{body}}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{body}{diagnostics:?}");
    }
    for value in
        ["value + leave()", "leave() + value", "leave() + leave()", "value << leave()", "-leave()", "u8.(leave())"]
    {
        let source = format!(
            "scope main;\n\nconst leave := fn() -> noreturn {{\n    leave();\n}};\n\n\
             const f := fn(value: u8) -> u8 {{\n    return {value};\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "the other operand chooses, R-282: {value}: {diagnostics:?}");
    }
}

/// What every body checked through `body_errors` may name.
const DECLARED: &str = "const Sample := union {
    counted: u32;
    marked: u32;
    flagged: b8;
    missing;
};

const LIMIT: u32 = 3;

const leave := fn() -> noreturn {
    leave();
};

";

/// `body` as `f`'s over a parameter of each kind of scrutinee, checked: the errors, their lines counted in `body` from 1.
pub fn body_errors(body: &str) -> Vec<(String, u64)> {
    let head =
        format!("scope main;\n\n{DECLARED}const f := fn(sample: Sample, flag: b8, count: u32, small: u8) -> u32 {{\n");
    let before = head.lines().count() as u64;
    let source = format!("{head}{body}}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, u8::from(!diagnostics.is_empty()), "{body}{diagnostics:?}");
    codes_and_lines(&diagnostics).into_iter().map(|(code, line)| (code, line.saturating_sub(before))).collect()
}

pub fn body_checks(body: &str) {
    assert_eq!(body_errors(body), [], "{body}");
}

pub fn body_error(body: &str, code: &str, line: u64) {
    assert_eq!(body_errors(body), [(code.to_owned(), line)], "{body}");
}

#[test]
fn a_loop_and_a_labelled_block_give_what_leaves_them() {
    for body in [
        "    loop {}\n",
        "    loop limit none { return 1; }\n",
        "    loop:outer limit iterations small { loop { continue outer; } }\n",
        "    return block:found { loop { break found count; } };\n",
        "    return block:found { switch flag { case true: { break found 1; }; case false: {}; } 2 };\n",
        "    block:early { break early; }\n    return 1;\n",
        "    block:early { switch flag { case true: { break early 4; }; case false: {}; } }\n    return 1;\n",
        "    let nothing: void = block:early { break early; };\n    return 1;\n",
        "    let found := block:found { break found leave(); };\n",
    ] {
        body_checks(body);
    }
    for (body, code, line) in [
        ("    loop { break; }\n", "N0016", 2),
        ("    break;\n    return 1;\n", "N0038", 1),
        ("    block:b { continue; }\n    return 1;\n", "N0038", 1),
        ("    block:b { continue b; }\n    return 1;\n", "N0038", 1),
        ("    loop:l { break l 1; }\n    return 1;\n", "N0038", 1),
        ("    loop:l { break m; }\n", "N0038", 1),
        ("    return block:b { break b; };\n", "N0009", 1),
        ("    return block:b {\n        count;\n    };\n", "N0040", 3),
        ("    let x := block:b {\n        break b count;\n        small\n    };\n    return 1;\n", "N0009", 3),
        ("    loop limit depth 3 {}\n", "N0039", 1),
        ("    loop limit iterations -1 {}\n", "N0010", 1),
        ("    loop limit iterations flag {}\n", "N0009", 1),
        ("    count\n", "N0040", 1),
        ("    leeave();\n", "N0008", 1),
        ("    switch flag { case true: { leeave(); }; case false: { return 1; }; }\n", "N0008", 1),
        ("    return { leeave(); };\n", "N0008", 1),
        ("    let found := { leeave(); };\n    return found;\n", "N0008", 1),
    ] {
        body_error(body, code, line);
    }
}

#[test]
fn a_value_handed_to_a_loop_is_one_error() {
    body_error("    let found: u32 = loop:a { break a 4; };\n    return found;\n", "N0038", 1);
    body_error("    let found := loop:a { break a 4; };\n    return found;\n", "N0038", 1);
}

/// No path reaches a labelled block's end when each value a `break` hands it never arrives, R-060.
#[test]
fn a_break_whose_value_ends_the_path_below_its_top_reaches_nothing() {
    let codes = |body: &str| {
        let source = format!(
            "scope main;\n\n@c_import const leave: fn() -> noreturn;\n\nconst same := fn(value: u32) -> u32 {{\n    \
             return value;\n}};\n\nconst f := fn(flag: b8) -> u32 {{\n{body}}};\n"
        );
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        codes_and_lines(&diagnostics)
    };
    assert_eq!(codes("    let found: u32 = block:a { break a same(leave()); };\n"), []);
    assert_eq!(codes("    let found := block:a { break a same(same(leave())); };\n"), []);
    let arrives = "    let found: u32 = block:a {\n        switch flag {\n            case true: { break a same(leave()); };\n            \
                   case false: { break a 1; };\n        }\n    };\n";
    assert_eq!(codes(arrives), [("N0016".to_owned(), 16)]);
}

#[test]
fn a_limit_gives_its_type_to_each_value_of_a_block() {
    for bound in
        ["({ 3 })", "(switch flag { case true: { 3 }; case false: { 4 }; })", "(block:a { break a 3; })", "small"]
    {
        body_checks(&format!("    loop limit iterations {bound} {{ break; }}\n    return 1;\n"));
    }
    body_error("    loop limit iterations ({ -3 }) { break; }\n    return 1;\n", "N0010", 1);
}

/// A condition that never returns stands where a `b8` does, R-060, and no error speaks of the quote's own `case`.
#[test]
fn a_condition_that_never_returns_ends_the_path() {
    for body in [
        "if leave() {}",
        "if leave() { return 1; } else {}",
        "let found := leave() and flag;",
        "let found := not leave();",
    ] {
        body_checks(&format!("    {body}\n"));
    }
    body_checks("    while leave() {}\n    return 1;\n");
}

/// An operand of the wrong type is one error, at the operand, however often the quote uses its name, R-272; and a
/// quote writes through an operand only where its parameter is a `*mut` pointer, whatever pointer it is given.
#[test]
fn an_operand_has_the_type_its_parameter_declares_and_no_other() {
    let platform = platform_with_std(Seed(0));
    let source = |body: &str| {
        format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n\n\
             const id := fn(value: s32) -> s32 {{\n    return value;\n}};\n\n\
             const (two _ plus _) := fn(a: s32, b: s32) -> meta.Code {{\n    \
             return quote {{ id($a) + id($b) }};\n}};\n\n\
             const (fill _ with _) := fn(at: *mut s32, value: s32) -> meta.Code {{\n    \
             return quote {{ {{ *$at = $value; }} }};\n}};\n\n\
             const (store _ with _) := fn(at: *s32, value: s32) -> meta.Code {{\n    \
             return quote {{ {{ *$at = $value; }} }};\n}};\n\n\
             const run := fn(flag: b8) {{\n    let mut count: s32 = 4;\n    let at := &mut count;\n    {body}\n}};\n"
        )
    };
    let run = |body: &str| check_run(&platform, source(body).as_bytes());
    let (_, code, diagnostics) = run("let sum := two flag plus count;");
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0009");
    assert_eq!(primary_span(&diagnostics[0])["text"], "flag", "{diagnostics:?}");
    let (_, code, diagnostics) = run("fill at with 3;");
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let (_, code, diagnostics) = run("store at with 3;");
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0034");
}

/// A quote may write its operand where the same write by hand may stand, and no value, constant, local without `mut` or
/// pointee of a reading pointer.
#[test]
fn a_quote_writes_only_an_operand_that_may_be_written() {
    let platform = platform_with_std(Seed(0));
    let operands = [
        ("4", false),
        ("same(count)", false),
        ("LIMIT", false),
        ("fixed", false),
        ("*reading", false),
        ("reading", false),
        ("given", false),
        ("count", true),
        ("*writing", true),
        ("writing", true),
    ];
    for (operand, is_writable) in operands {
        let source = format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst LIMIT: s32 = 9;\n\n\
             const same := fn(value: s32) -> s32 {{\n    return value;\n}};\n\n\
             const (put _ to _) := fn(at: s32, value: s32) -> meta.Code {{\n    \
             return quote {{ {{ $at = $value; }} }};\n}};\n\n\
             const run := fn(given: s32) {{\n    let mut count: s32 = 4;\n    let fixed: s32 = 5;\n    \
             let reading := &count;\n    let writing := &mut count;\n    put {operand} to 3;\n}};\n"
        );
        let (_, _, diagnostics) = check_run(&platform, source.as_bytes());
        let codes: Vec<&str> = diagnostics.iter().filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
        let expected = if is_writable { vec![] } else { vec!["N0034"] };
        assert_eq!(codes, expected, "`{operand}`: {diagnostics:?}");
    }
}

/// The condition of each form is a `b8`, said at the operand and never of the `switch` a template wrote around it.
#[test]
fn a_condition_that_is_no_b8_is_the_one_error_of_its_form() {
    let platform = platform_with_std(Seed(0));
    let conditions: [(&str, &str); 6] = [
        ("if count {}", "count"),
        ("if count {} else {}", "count"),
        ("while count {}", "count"),
        ("if flag and count {}", "count"),
        ("if not (count + 1) {}", "count + 1"),
        ("let found := count or flag;", "count"),
    ];
    for (statement, operand) in conditions {
        let source = format!("scope main;\n\nconst run := fn(flag: b8, count: u32) {{\n    {statement}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "`{statement}` is one error: {diagnostics:?}");
        let span = primary_span(&diagnostics[0]);
        assert_eq!(span["text"], operand, "`{statement}`: at the operand: {span}");
    }
}

/// What a `defer` takes and what never leaves one, R-056: one error each, at the word that is wrong.
#[test]
fn a_defer_takes_an_exit_and_a_statement_that_stays_in_it() {
    let platform = platform_with_std(Seed(0));
    let run = |result: &str, body: &str| {
        let source = format!(
            "scope main;\n\nconst f := fn(value: ?u64, other: *mut u64) -> {result} {{\n    {body}\n    return value;\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        (code, diagnostics)
    };
    for body in [
        "defer *other = 1;",
        "defer f(value, other);",
        "defer(.error) *other = 1;",
        "defer(.success) { *other = 1; *other = 2; }",
        "defer { loop { break; } }",
        "defer { loop:own { loop { continue own; } } }",
        "defer { defer *other = 1; *other = 2; }",
        "defer { for index in 0..3 { if index == 1 { break; } } }",
    ] {
        let (code, diagnostics) = run("?u64", body);
        assert_eq!((code, diagnostics.len()), (0, 0), "{body}: {diagnostics:?}");
    }
    for (body, what) in [
        ("defer { return value; }", "a `return` never leaves a deferred statement"),
        ("loop { defer { break; } }", "a `break` never leaves a deferred statement"),
        ("loop { defer { continue; } }", "a `continue` never leaves a deferred statement"),
        ("loop:around { defer { break around; } }", "a `break` never leaves a deferred statement"),
        ("loop:around { defer { loop { continue around; } } }", "a `continue` never leaves a deferred statement"),
        ("defer(.failure) *other = 1;", "`defer` takes `.error`, `.success` or no parentheses"),
        ("defer(.error, .success) *other = 1;", "`defer` takes `.error`, `.success` or no parentheses"),
        ("defer() *other = 1;", "`defer` takes `.error`, `.success` or no parentheses"),
        ("defer missing(other);", "`missing`"),
    ] {
        let (code, diagnostics) = run("?u64", body);
        assert_eq!((code, diagnostics.len()), (1, 1), "{body}: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{body}: {message}");
    }
    let source = b"scope main;\n\nconst f := fn(other: *mut u64) -> u64 {\n    defer(.error) *other = 1;\n    \
        defer(.success) *other = 2;\n    return 1;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 2), "{diagnostics:?}");
    let message = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains("`u64` attaches no `is_failure`"), "{message}");
    let lost = b"scope main;\n\nconst Outcome := struct { failed: b8; };\n\n\
        const Outcome.is_failure := fn(value: *Outcome -> b8 { return value.failed; };\n\n\
        const f := fn(other: *mut u64, given: Outcome) -> Outcome {\n    defer(.error) *other = 1;\n    return given;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, lost);
    assert!(diagnostics.iter().all(|diagnostic| diagnostic["code"] == "N0003"), "{diagnostics:?}");
    assert_eq!(code, 1, "the syntax error alone is reported");
}

/// `=` where a form wants a value is one error at the `=` in each form, whatever else the program has wrong, R-142, and
/// `nya fix` writes the `==` of a condition with two plain sides, R-141.
#[test]
fn an_assignment_as_the_operand_of_a_form_is_one_error_whose_fix_compares() {
    let platform = platform_with_std(Seed(0));
    let count_assigned = "count = 2";
    for (statement, is_certain) in [
        ("if count = 2 { count = 3; }", true),
        ("if count = 2 { count = 3; } else { count = 4; }", true),
        ("if count == 2 { count = 3; } else if count = 2 { count = 4; }", true),
        ("while count = 2 { count = 3; }", true),
        ("let chosen := if count = 2 { count } else { count + 1 };", true),
        ("if count = 2 and is_ready { count = 3; }", false),
        ("if count = 2 and (is_ready or is_ready) { count = 3; }", false),
        ("if is_ready and count = 2 { count = 3; }", false),
        ("if is_ready and not is_ready and count = 2 { count = 3; }", false),
        ("if not count = 2 { count = 3; }", false),
        ("for step in count = 2 { count = step; }", false),
    ] {
        for mistake_beside in ["", "    missing();\n"] {
            let source = format!(
                "scope main;\n\nconst main := fn() {{\n    let is_ready := true;\n    let mut count: u32 = 1;\n    \
                 {statement}\n{mistake_beside}}};\n"
            );
            let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
            let assigned_at = source.find(count_assigned).expect("the statement assigns") + "count ".len();
            let expected: &[(&str, u64)] =
                if mistake_beside.is_empty() { &[("N0003", 6)] } else { &[("N0003", 6), ("N0008", 7)] };
            let expected: Vec<(String, u64)> = expected.iter().map(|&(code, line)| (code.to_owned(), line)).collect();
            assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected), "{statement}{diagnostics:?}");
            assert_eq!(primary_span(&diagnostics[0])["byte_start"], assigned_at, "{statement}{diagnostics:?}");
            let edit = &diagnostics[0]["edits"][0];
            let applicability = if is_certain { "certain" } else { "suggested" };
            assert_eq!((&edit["text"], &edit["applicability"]), (&"==".into(), &applicability.into()), "{edit}");
        }
    }
}

/// A place and a value of the assignment keep their own mistakes, R-142.
#[test]
fn an_assignment_as_an_operand_hides_no_mistake_of_its_sides() {
    let platform = platform_with_std(Seed(0));
    for (statement, codes) in [
        ("if count = absent {}", ["N0003", "N0008"]),
        ("if absent and count = 1 {}", ["N0008", "N0003"]),
        ("absent and count = 1;", ["N0008", "N0034"]),
    ] {
        let source = format!("scope main;\n\nconst main := fn() {{\n    let count: u32 = 1;\n    {statement}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let expected = codes.map(|code| (code.to_owned(), 5));
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected.to_vec()), "{statement}: {diagnostics:?}");
    }
}

/// A condition as the target of an assignment is no place, R-047, whichever of its words joins it.
#[test]
fn an_assignment_to_a_condition_is_one_error() {
    let platform = platform_with_std(Seed(0));
    for target in ["ready and done", "ready or done", "not ready", "not ready and done"] {
        let source = format!(
            "scope main;\n\nconst main := fn() {{\n    let ready := true;\n    let mut done := false;\n    \
             {target} = true;\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0034".to_owned(), 6)]), "{diagnostics:?}");
    }
}

/// An `=` in a condition is one error at the `=`, a `let` before it included, R-269, R-276.
#[test]
fn r276_an_assignment_behind_a_let_in_a_condition_is_one_error() {
    for condition in [
        "let .counted(n) := sample and flag = true",
        "let .counted(n) := sample and n <= 1 = true",
        "flag and let .counted(n) := sample = sample",
        "let .counted(n) := sample and let .marked(m) := sample = sample",
    ] {
        body_error(&format!("    if {condition} {{}}\n    return 1;\n"), "N0003", 1);
    }
}

#[test]
fn r275_a_short_if_takes_a_call_only_where_it_never_returns() {
    for body in [
        "    if flag: leave();\n    return 1;\n",
        "    if flag: return 1;\n    return 2;\n",
        "    if let .counted(n) := sample: return n;\n    return 1;\n",
        "    if flag and let .counted(n) := sample: return n;\n    return 1;\n",
        "    loop { if flag: break; if count > 1: continue; }\n    return 1;\n",
    ] {
        body_checks(body);
    }
    body_error("    if flag: f(sample, flag, count, small);\n    return 1;\n", "N0040", 1);
    let source = |body: &str| {
        format!("scope main;\n\nconst go := fn() {{}};\n\nconst f := fn(flag: b8, count: u32) {{\n    {body}\n}};\n")
    };
    let error_of = |body: &str| {
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source(body).as_bytes());
        assert_eq!(diagnostics.len(), 1, "{body}: {diagnostics:?}");
        diagnostics[0].clone()
    };
    for (written, fixed) in [
        ("if flag: go();", "if flag { go(); }"),
        (
            "switch count { case 0: if flag: go(); case _: {}; }",
            "switch count { case 0: if flag { go(); }; case _: {}; }",
        ),
    ] {
        let applied = text_certain_edits_applied(source(written).as_bytes(), &error_of(written));
        assert_eq!(applied, source(fixed), "{written}");
    }
    // Behind a `}` the `go` on its line would be a word of the form.
    assert_eq!(error_of("if flag: go(); go();")["edits"], serde_json::json!([]));
    // Its end is reached where the condition fails, and its names end with it.
    body_error("    if flag: return 1;\n", "N0016", 2);
    body_error("    if let .counted(n) := sample: return n;\n    return n;\n", "N0008", 2);
}
