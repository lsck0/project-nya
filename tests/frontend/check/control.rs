//! Blocks and their ends: which body returns on every path, and which statement ends one; what a `switch`, a `loop`
//! and a labelled block give their places, and the errors of their patterns, guards and jumps.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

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
    let operator = b"scope main;\n\nconst leave := fn() -> noreturn {\n    leave();\n};\n\n\
        const f := fn(value: u8) -> u8 {\n    return value + leave();\n};\n";
    let (code, errors) = check_error_text(&platform, operator);
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "the choice of an operator, R-282");
}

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
fn body_errors(body: &str) -> Vec<(String, u64)> {
    let head =
        format!("scope main;\n\n{DECLARED}const f := fn(sample: Sample, flag: b8, count: u32, small: u8) -> u32 {{\n");
    let before = head.lines().count() as u64;
    let source = format!("{head}{body}}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, u8::from(!diagnostics.is_empty()), "{body}{diagnostics:?}");
    codes_and_lines(&diagnostics).into_iter().map(|(code, line)| (code, line.saturating_sub(before))).collect()
}

fn body_checks(body: &str) {
    assert_eq!(body_errors(body), [], "{body}");
}

fn body_error(body: &str, code: &str, line: u64) {
    assert_eq!(body_errors(body), [(code.to_owned(), line)], "{body}");
}

#[test]
fn a_switch_gives_its_place_the_value_of_each_arm() {
    for body in [
        "    return switch sample {\n        case .counted(n), .marked(n) { n }\n        case .flagged(_) { 1 }\n        \
         case .missing { return 2; }\n    };\n",
        "    return switch count {\n        case 0, 1 { 1 }\n        case LIMIT { 2 }\n        case _ { count }\n    };\n",
        "    let found := switch flag {\n        case true { count }\n        case false { leave() }\n    };\n    return found;\n",
        "    switch flag {\n        case true { return 1; }\n        case false { leave(); }\n    }\n",
        "    return (switch flag { case true { switch small { case 0 { 1 } case _ { 2 } } } case false { { 3 } } });\n",
        "    switch sample {\n        case .flagged {}\n        case _ {}\n    }\n    return 1;\n",
    ] {
        body_checks(body);
    }
    body_error(
        "    let found := switch flag {\n        case true { count }\n        case false { small }\n    };\n    return 1;\n",
        "N0009",
        3,
    );
    body_error("    return switch flag {\n        case true { 1; }\n        case false { 2 }\n    };\n", "N0035", 2);
    body_error("    return switch flag {\n        case true { flag }\n        case false { 2 }\n    };\n", "N0009", 2);
}

#[test]
fn a_switch_covers_every_value_and_each_arm_is_reached() {
    let one = |arms: &str, scrutinee: &str| format!("    switch {scrutinee} {{\n{arms}    }}\n    return 1;\n");
    let uncovered = [
        ("        case true {}\n", "flag"),
        ("        case .counted {}\n        case .marked {}\n        case .missing {}\n", "sample"),
        (
            "        case .counted(n) if n > 3 {}\n        case .marked {}\n        case .flagged {}\n        \
          case .missing {}\n",
            "sample",
        ),
        ("        case 0 {}\n", "count"),
        ("        case _ if flag {}\n", "count"),
        ("", "flag"),
    ];
    for (arms, scrutinee) in uncovered {
        body_error(&one(arms, scrutinee), "N0030", 1);
    }
    let unreachable = [
        ("        case true {}\n        case true {}\n        case false {}\n", "flag", 3),
        ("        case true {}\n        case false {}\n        case _ {}\n", "flag", 4),
        ("        case 1 {}\n        case 2 {}\n        case 1, 2 if flag {}\n        case _ {}\n", "count", 4),
        ("        case _ {}\n        case 1 {}\n", "count", 3),
        ("        case .missing {}\n        case .missing {}\n        case _ {}\n", "sample", 3),
    ];
    for (arms, scrutinee, line) in unreachable {
        body_error(&one(arms, scrutinee), "N0031", line);
    }
    body_checks(&one("        case n if n > 3 {}\n        case n {}\n        case _ {}\n", "count"));
    body_error(&one("        case n {}\n", "count"), "N0030", 1);
    let every: String = (0..256).map(|value| format!("        case {value} {{}}\n")).collect();
    body_error(&one(&every, "small"), "N0030", 1);
    body_checks(&one(&format!("{every}        case _ {{}}\n"), "small"));
}

#[test]
fn a_variant_whose_payload_has_no_value_needs_no_arm() {
    let platform = platform_with_std(Seed(0));
    let program = |arm: &str| {
        format!(
            "scope main;\n\nconst Reason := struct {{ cause: noreturn; }};\n\nconst Outcome := union {{\n    done: u32;\n    \
             never: noreturn;\n    blocked: Reason;\n}};\n\nconst finish := fn(outcome: Outcome) -> u32 {{\n    \
             return switch outcome {{\n        case .done(count) {{ count }}\n{arm}    }};\n}};\n"
        )
    };
    let (_, code, diagnostics) = check_run(&platform, program("").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "R-060, R-215: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, program("        case .never(_) { 0 }\n").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0031".to_owned(), 14)]));
}

#[test]
fn a_pattern_its_scrutinee_does_not_have_is_one_error() {
    let refused = [
        ("case .absent(n) { return n; }", "sample", "N0032"),
        ("case .missing(n) { return n; }", "sample", "N0032"),
        ("case .counted() {}", "sample", "N0032"),
        ("case .counted {}", "count", "N0032"),
        ("case 300 {}", "small", "N0010"),
        ("case true {}", "count", "N0009"),
        ("case leave() {}", "count", "N0032"),
        ("case (leave()) {}", "count", "N0032"),
        ("case .counted(n), .marked {}", "sample", "N0032"),
        ("case .counted(n), .flagged(n) {}", "sample", "N0032"),
        ("case .counted(n), .marked(m) {}", "sample", "N0032"),
    ];
    for (arm, scrutinee, code) in refused {
        let body = format!("    switch {scrutinee} {{\n        {arm}\n        case _ {{}}\n    }}\n    return 1;\n");
        body_error(&body, code, 2);
    }
}

#[test]
fn a_guard_reads_what_the_entries_before_it_bind() {
    body_checks(
        "    return switch sample {\n        case .counted(n) if n > 3 and let .marked(m) := sample and m > n { m }\n        \
         case .counted(n) if let whole := n and (whole > 1) { whole }\n        case _ { 0 }\n    };\n",
    );
    let guarded = |guard: &str| {
        format!("    switch count {{\n        case n if {guard} {{}}\n        case _ {{}}\n    }}\n    return 1;\n")
    };
    body_checks("    switch flag {\n        case true if leave() {}\n        case _ { return 1; }\n    }\n");
    body_error(&guarded("n"), "N0009", 2);
    body_error(&guarded("m > 1 and let m := n"), "N0008", 2);
    body_error(&guarded("let .some := n"), "N0032", 2);
}

#[test]
fn a_loop_and_a_labelled_block_give_what_leaves_them() {
    for body in [
        "    loop {}\n",
        "    loop limit none { return 1; }\n",
        "    loop:outer limit iterations small { loop { continue outer; } }\n",
        "    return block:found { loop { break found count; } };\n",
        "    return block:found { switch flag { case true { break found 1; } case false {} } 2 };\n",
        "    block:early { break early; }\n    return 1;\n",
        "    block:early { switch flag { case true { break early 4; } case false {} } }\n    return 1;\n",
        "    let nothing: void = block:early { break early; };\n    return 1;\n",
        "    let found := block:found { break found leave(); };\n",
    ] {
        body_checks(body);
    }
    for (body, code, line) in [
        ("    loop { break; }\n", "N0016", 2),
        ("    break;\n    return 1;\n", "N0033", 1),
        ("    block:b { continue; }\n    return 1;\n", "N0033", 1),
        ("    block:b { continue b; }\n    return 1;\n", "N0033", 1),
        ("    loop:l { break l 1; }\n    return 1;\n", "N0033", 1),
        ("    loop:l { break m; }\n", "N0033", 1),
        ("    return block:b { break b; };\n", "N0009", 1),
        ("    return block:b {\n        count;\n    };\n", "N0035", 3),
        ("    let x := block:b {\n        break b count;\n        small\n    };\n    return 1;\n", "N0009", 3),
        ("    loop limit depth 3 {}\n", "N0034", 1),
        ("    loop limit iterations -1 {}\n", "N0010", 1),
        ("    loop limit iterations flag {}\n", "N0009", 1),
        ("    count\n", "N0035", 1),
        ("    leeave();\n", "N0008", 1),
        ("    switch flag { case true { leeave(); } case false { return 1; } }\n", "N0008", 1),
        ("    return { leeave(); };\n", "N0008", 1),
        ("    let found := { leeave(); };\n    return found;\n", "N0008", 1),
    ] {
        body_error(body, code, line);
    }
}
