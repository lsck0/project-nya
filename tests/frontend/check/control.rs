//! Blocks and their ends: which body returns on every path, and which statement ends one; what a `loop` and a
//! labelled block give their places, and the errors of their jumps.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{
    CORE_PATH, MAIN, assert_one_edit, assert_program_checks, assert_project_clean, assert_project_one_error,
    check_error_text, check_one_error, check_run, checker_codes, codes_and_lines, diagnostic_positions, errors_of,
    one_error_on, one_error_within, platform_with_std, primary_line, primary_of, primary_span, program_one_error_at,
    text_certain_edits_applied, unmarked_write_code, variant,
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

#[test]
fn r050_a_body_returns_only_through_return() {
    let platform = platform_with_std(Seed(0));
    let missing = b"scope main;\n\nconst one := fn() -> u32 {\n    let value: u32 = 1;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, missing);
    assert_eq!((code, diagnostics.len()), (1, 1), "a value-returning body without return: {diagnostics:?}");
    let lines: Vec<u64> = diagnostic_positions(&diagnostics).iter().map(|(line, _)| *line).collect();
    assert!(lines.len() == 1 && (3..=5).contains(&lines[0]), "the error is within the function: {diagnostics:?}");
    let unmarked = unmarked_write_code(&platform);
    let missing_code = checker_codes(&diagnostics).remove(0);
    assert_ne!(missing_code, unmarked, "a missing return is its own refusal");
    let trailing = b"scope main;\n\nconst two := fn() -> u32 {\n    2\n};\n";
    let (_, code, diagnostics) = check_run(&platform, trailing);
    assert_eq!((code, diagnostics.len()), (1, 1), "a body's last expression is never its value: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(4, 5)], "the error is at the bare value");
    assert_ne!(checker_codes(&diagnostics).remove(0), unmarked, "a bare value ending a body is its own refusal");
    let returning = b"scope main;\n\n@c_import const exit: fn(status: s32) -> noreturn;\n@c_import const abs: fn(value: s32) -> s32;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n\nconst parity := fn(value: u32) -> u32 {\n    return switch (value % 2) == 0 {\n        case true: { 0 };\n        case false: { 1 };\n    };\n};\n\nconst stop := fn() -> u32 {\n    exit(3);\n};\n\nconst nothing := fn() {\n    let value: u32 = 1;\n};\n\nconst twice := fn(value: u32) -> u32 {\n    const double := fn(input: u32) -> u32 {\n        return input * 2;\n    };\n    return double(value);\n};\n\nconst magnitude := fn(value: s32) -> s32 {\n    return abs(value);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, returning);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "every form that ends in return or may reach its end: {diagnostics:?}"
    );
}

#[test]
fn r284_labelled_block_breaks_and_values_check() {
    let platform = platform_with_std(Seed(0));
    let blocks = br"scope main;

const search := fn(target: s32) -> s32 {
    let found := block:scan {
        let mut index: s32 = 0;
        loop limit iterations 10 {
            switch index == target {
                case true: { break scan index; };
                case false: {};
            }
            switch index == 6 {
                case true: { break; };
                case false: {};
            }
            index = index + 1;
        }
        9
    };
    return found;
};

const main := fn() {
    let mut count: s32 = 1;
    block:skip {
        count = 2;
        {
            switch count == 2 {
                case true: { break skip; };
                case false: {};
            }
        }
        count = 5;
    }
    let result: s32 = search(count);
};
";
    let (_, code, diagnostics) = check_run(&platform, blocks);
    assert_eq!((code, diagnostics.len()), (0, 0), "labelled blocks with and without values check: {diagnostics:?}");
    let bare = b"scope main;\n\nconst main := fn() {\n    let value: s32 = block:early { break early; };\n};\n";
    check_one_error(&platform, bare, "block:early", "a block left by a bare `break name;` is void");
    let looped = b"scope main;\n\nconst main := fn() {\n    let value: s32 = loop limit iterations 3 { break; };\n};\n";
    check_one_error(&platform, looped, "let value", "a loop a `break` leaves is void");
    let endless = b"scope main;\n\nconst main := fn() {\n    let value: s32 = loop limit none {};\n};\n";
    let (_, code, diagnostics) = check_run(&platform, endless);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a loop no `break` leaves is noreturn, which fits an s32: {diagnostics:?}"
    );
    let continued = b"scope main;\n\nconst main := fn() {\n    block:outer {\n        continue outer;\n    }\n};\n";
    check_one_error(&platform, continued, "continue outer;", "`continue` on a block is an error");
    let valued = br"scope main;

const main := fn() {
    loop:outer limit iterations 3 {
        break outer 1;
    }
};
";
    check_one_error(&platform, valued, "break outer 1;", "`break name value;` leaves only a labelled block");
    let escaping = br"scope main;

const main := fn() {
    block:outer {
        const leave := fn() {
            break outer;
        };
    }
};
";
    check_one_error(&platform, escaping, "break outer;", "a `break` never leaves its function");
}

#[test]
fn r284_loop_label_stands_before_the_limit_and_break_and_continue_name_it() {
    let platform = platform_with_std(Seed(0));
    let labelled = br"scope main;

const main := fn() {
    let mut row: s32 = 0;
    loop:outer limit iterations 10 {
        row = row + 1;
        loop:inner limit none {
            switch row == 4 {
                case true: { break outer; };
                case false: {};
            }
            switch row == 2 {
                case true: { continue outer; };
                case false: { break inner; };
            }
        }
    }
};
";
    let (_, code, diagnostics) = check_run(&platform, labelled);
    assert_eq!((code, diagnostics.len()), (0, 0), "a labelled loop is left and continued by name: {diagnostics:?}");
    let after = b"scope main;\n\nconst main := fn() {\n    loop limit iterations 3 :outer { break outer; }\n};\n";
    let (_, code, diagnostics) = check_run(&platform, after);
    let line = diagnostics.first().and_then(primary_line);
    assert_eq!((code, line), (1, Some(4)), "a label after the `limit` clause is an error: {diagnostics:?}");
    for statement in ["break inner;", "continue inner;"] {
        let source = format!(
            "scope main;\n\nconst main := fn() {{\n    loop:outer limit iterations 3 {{\n        {statement}\n    }}\n}};\n"
        );
        check_one_error(&platform, source.as_bytes(), statement, "no enclosing loop has the label `inner`");
    }
}

const R276_CHAINS: &str = r"scope main;

const Entry := struct {
    port: ?u16;
};

const entry_port := fn(found: ?Entry) -> u16 {
    let mut result: u16 = 0;
    switch found {
        case .some(entry) if let .some(port) := entry.port and port > 1024: {
            result = port;
        };
        case _: {};
    }
    return result;
};

const first_port := fn(found: ?u16, ready: b8, open: b8) -> u16 {
    let mut result: u16 = 1;
    if let .some(port) := found and port > 1024 and ready {
        result = port;
    } else {
        result = 2;
    }
    if let true := (ready and open) {
        result = 3;
    } else {
        result = 4;
    }
    if let .some(port) := found and (ready and open) {
        result = port;
    }
    if let .some(port) := found {
        result = port + 1;
    }
    return result;
};
";

#[test]
fn r276_let_chain_binds_left_to_right_and_its_value_ends_at_and() {
    assert_project_clean(
        &[(MAIN, R276_CHAINS)],
        "let-chains in a guard and in `if let`, a parenthesized `and` among them, and an `if let` without `else` \
         whose generated arm never warns",
    );
    let reversed = R276_CHAINS.replace(
        "if let .some(port) := entry.port and port > 1024",
        "if port > 1024 and let .some(port) := entry.port",
    );
    let files = [(MAIN, reversed.as_str())];
    assert_project_one_error(&files, MAIN, "if port > 1024 and let", "an entry reads only the names before it");
    let alternative = R276_CHAINS.replace("found and port > 1024 and ready", "found or ready");
    let files = [(MAIN, alternative.as_str())];
    let error = assert_project_one_error(&files, MAIN, "found or ready", "a top-level `or` after the value");
    assert_one_edit(&error, "found or ready", "(found or ready)");
}

#[test]
fn r056_return_break_and_continue_in_a_deferred_statement_are_errors() {
    let platform = platform_with_std(Seed(0));
    let cases: [(&str, &[u8], u64); 3] = [
        ("`return` in a defer", b"scope main;\n\nconst leave := fn() {\n    defer return;\n};\n", 4),
        (
            "`break` in a defer",
            b"scope main;\n\nconst leave := fn() {\n    let count: u64 = 2;\n    for index in 0..count {\n        defer break;\n    }\n};\n",
            6,
        ),
        (
            "`continue` in a defer",
            b"scope main;\n\nconst leave := fn() {\n    let count: u64 = 2;\n    for index in 0..count {\n        defer continue;\n    }\n};\n",
            6,
        ),
    ];
    for (case, source, line) in cases {
        one_error_on(&platform, source, line, case);
    }
}

#[test]
fn r056_error_and_success_defers_need_a_fallible_return() {
    let platform = platform_with_std(Seed(0));
    for kind in ["error", "success"] {
        let source = format!(
            "scope main;\n\nconst count := fn() -> u64 {{\n    let mut value: u64 = 1;\n    defer(.{kind}) value = 2;\n    return value;\n}};\n"
        );
        one_error_on(&platform, source.as_bytes(), 5, &format!("`defer(.{kind})` returning a `u64`"));
    }
    let fallible = b"scope main;\n\nconst Outcome := struct {\n    failed: b8;\n};\n\nconst Outcome.is_failure := fn(outcome: *Outcome) -> b8 {\n    return outcome.failed;\n};\n\nconst attempt := fn(value: *mut u64) -> Outcome {\n    defer(.error) *value = 0;\n    defer(.success) *value = 1;\n    return .{ failed = true };\n};\n";
    let (code, errors) = errors_of(&platform, fallible);
    assert_eq!((code, errors.len()), (0, 0), "a return type with `is_failure` takes both: {errors:?}");
}

const EXPRESSION_BRANCHES: &str = r#"scope main;

const label := fn(flag: b8) -> String {
    let text := if flag { "on" } else { "off" };
    return text;
};

const sign := fn(amount: s32) -> s32 {
    return if amount < 0 { 0 - 1 } else if amount == 0 { 0 } else { 1 };
};

const size := fn(found: ?u32, other: ?u32) -> u32 {
    return if let .some(count) := found { count } else if let .some(count) := other { count } else { 0 };
};

const parity := fn(count: u32) -> String {
    let name: String = switch count % 2 {
        case 0: { "even" };
        case _: { "odd" };
    };
    return name;
};
"#;

#[test]
fn r061_if_and_switch_used_as_values_end_every_branch_in_an_expression_without_semicolon() {
    assert_program_checks(EXPRESSION_BRANCHES, "if, else if, else if let and switch used as values");
    let missing_else = variant(
        EXPRESSION_BRANCHES,
        r#"let text := if flag { "on" } else { "off" };"#,
        r#"let text := if flag { "on" };"#,
    );
    let diagnostic = program_one_error_at(&missing_else, "let text := if flag", "an if used as a value without else");
    let written = primary_of(&diagnostic)["text"].as_str().unwrap_or_default();
    assert!(written.starts_with("if flag"), "the error names the `if` as written, not its expansion: {written}");
    let semicolon = variant(EXPRESSION_BRANCHES, r#"{ "on" } else { "off" }"#, r#"{ "on"; } else { "off" }"#);
    program_one_error_at(&semicolon, r#"{ "on"; }"#, "a branch used as a value ending in `;`");
    let unreturned =
        format!("{EXPRESSION_BRANCHES}\nconst pick := fn(flag: b8) -> u32 {{ if flag {{ 1 }} else {{ 2 }} }};\n");
    program_one_error_at(&unreturned, "const pick", "a function returns an if's value only through return");
}

#[test]
fn r061_else_takes_a_block_or_another_if_and_a_chain_used_as_a_value_needs_its_final_else() {
    let bare = variant(EXPRESSION_BRANCHES, "else if amount == 0 { 0 } else { 1 };", "else 1;");
    program_one_error_at(&bare, "else 1;", "`else` followed by neither a block nor an if");
    let open_chain =
        variant(EXPRESSION_BRANCHES, "else if amount == 0 { 0 } else { 1 };", "else if amount == 0 { 0 };");
    program_one_error_at(
        &open_chain,
        "else if amount == 0 { 0 };",
        "an else-if chain used as a value without its final else",
    );
}

const NORETURN_PATHS: &str = r#"scope main;

const Never := union {};

const halt := fn() -> noreturn {
    loop limit none {
    }
};

const stall := fn() -> Never {
    loop limit none {
    }
};

const rest := fn() {
};

const pick := fn(flag: b8) -> u32 {
    if flag {
        return 1;
    }
    halt();
};

const choose := fn(flag: b8) -> u32 {
    if flag {
        return 2;
    }
    stall();
};
"#;

#[test]
fn r060_a_call_returning_a_union_without_variants_ends_its_path() {
    assert_program_checks(NORETURN_PATHS, "bodies ended by calls returning noreturn and another empty union");
    let returning = variant(NORETURN_PATHS, "    halt();\n", "    rest();\n");
    one_error_within(&returning, "const pick", "\n};\n", "a u32 function whose end a void call reaches");
}

#[test]
fn r060_a_loop_without_break_is_noreturn_and_a_loop_a_break_leaves_is_not() {
    let left = variant(
        NORETURN_PATHS,
        "const halt := fn() -> noreturn {\n    loop limit none {\n    }\n};",
        "const halt := fn() -> noreturn {\n    loop limit none {\n        break;\n    }\n};",
    );
    one_error_within(&left, "const halt", "\n};\n", "a noreturn function whose loop a break leaves");
}

const NORETURN_VALUES: &str = r#"scope main;

const rest := fn() {
};

const size := fn(flag: b8) -> u32 {
    let chosen: u32 = if flag { 1 } else { return 0; };
    return chosen;
};

const total := fn(bound: u32) -> u32 {
    let mut sum: u32 = 0;
    let mut index: u32 = 0;
    loop limit iterations 100 {
        index += 1;
        let step: u32 = if index < bound { index } else { break; };
        let odd: u32 = if step % 2 == 1 { step } else { continue; };
        sum += odd;
    }
    return sum;
};
"#;

#[test]
fn r060_return_break_and_continue_are_noreturn_values() {
    assert_program_checks(NORETURN_VALUES, "return, break and continue as the value of a u32 branch");
    for (written, what) in [
        ("{ return 0; }", "a void call in place of return"),
        ("{ break; }", "a void call in place of break"),
        ("{ continue; }", "a void call in place of continue"),
    ] {
        let voided = variant(NORETURN_VALUES, written, "{ rest() }");
        program_one_error_at(&voided, "{ rest() }", what);
    }
}

#[test]
fn r060_a_call_returning_noreturn_ends_its_path_for_initialization() {
    let settled = format!(
        "{NORETURN_PATHS}\nconst settled := fn(found: ?u32) -> u32 {{\n    let .some(count) := found else {{\n        halt();\n    }};\n    return count;\n}};\n"
    );
    assert_program_checks(&settled, "a let ... else whose else ends in a noreturn call binds its name");
    let open = variant(&settled, "        halt();\n    };", "        rest();\n    };");
    program_one_error_at(&open, "let .some(count)", "a let ... else whose else ends in a void call");
}

const EMPTY_SIZES: &str = r#"scope main;

const Blocked := struct {
    reason: noreturn;
};

const empty_only := fn(T: type)
requires T: Sized(0)
{
};

const sizes := fn() {
    empty_only(noreturn);
    empty_only(Blocked);
    empty_only((u32, noreturn));
    empty_only(noreturn[2]);
    empty_only(noreturn[0]);
};
"#;

#[test]
fn r060_the_empty_type_and_every_type_holding_it_by_value_have_size_zero() {
    assert_program_checks(EMPTY_SIZES, "noreturn, a struct, a tuple and arrays holding it by value meet Sized(0)");
    let sized =
        variant(EMPTY_SIZES, "    empty_only(noreturn[0]);\n", "    empty_only(noreturn[0]);\n    empty_only(u32);\n");
    program_one_error_at(&sized, "empty_only(u32);", "a u32 is no empty type");
}

#[test]
fn r060_a_payload_holding_noreturn_by_value_needs_no_arm_and_noreturn_array_of_zero_does() {
    let empty = "scope main;

const Outcome := union {
    done: u32;
    never: noreturn;
    blocked: struct { reason: noreturn; };
    pair: (u32, noreturn);
    stuck: noreturn[2];
    idle: noreturn[0];
};

const finish := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(count): { count };
        case .idle(_): { 0 };
    };
};
";
    assert_program_checks(empty, "payloads with an empty by-value part left out of coverage");
    let idle = variant(empty, "        case .idle(_): { 0 };\n", "");
    program_one_error_at(&idle, "switch outcome", "noreturn[0] holds one value, as void does, and needs its arm");
}

const DISCARDS: &str = r#"scope main;

const parse := fn(text: String) -> Result(u32, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return 1;
};

@must_use
const area := fn(width: u32, height: u32) -> u32 {
    return width * height;
};

const doubled := fn(count: u32) -> u32 {
    return count * 2;
};

const ignore := fn(_: u32, count: u32) -> u32 {
    return count;
};

const run := fn(text: String) -> u32 {
    _ = parse(text);
    _ = area(2, 3);
    doubled(4);
    return ignore(5, 6);
};
"#;

#[test]
fn r064_a_result_or_must_use_value_is_used_or_discarded_with_underscore_assignment() {
    assert_program_checks(DISCARDS, "`_ =` over a Result and a @must_use result, another result dropped");
    let result = variant(DISCARDS, "    _ = parse(text);", "    parse(text);");
    program_one_error_at(&result, "    parse(text);", "a Result dropped without `_ =`");
    let must_use = variant(DISCARDS, "    _ = area(2, 3);", "    area(2, 3);");
    program_one_error_at(&must_use, "    area(2, 3);", "a @must_use result dropped without `_ =`");
    let let_discard = variant(DISCARDS, "    _ = parse(text);", "    let _ := parse(text);");
    program_one_error_at(&let_discard, "let _ := parse(text);", "`let _ :=` is no discard form");
}

#[test]
fn r064_a_parameter_named_underscore_takes_its_argument_without_a_name() {
    assert_program_checks(DISCARDS, "a parameter named `_` given an argument");
    let named = variant(DISCARDS, "    return count;\n", "    return _;\n");
    program_one_error_at(&named, "return _;", "a `_` parameter has no name to read");
}
