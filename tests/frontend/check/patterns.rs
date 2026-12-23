//! `switch`: what its arms give its place, which of them it needs and which no value reaches, its patterns, what they
//! bind and its guards.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};
use super::control::{body_checks, body_error};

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

/// The error of a `switch` names the first value no arm takes as a pattern, in R-046's order.
#[test]
fn the_first_value_no_arm_takes_is_named() {
    for (scrutinee, arms, missing) in [
        ("Sample", "case .counted(_) {} case .missing {}", ".marked(0)"),
        ("Sample", "case .counted(_), .marked(_) {} case .missing {}", ".flagged(false)"),
        ("Sample", "case .counted(_), .marked(_), .flagged(_) {}", ".missing"),
        ("Sample", "case .counted(n) if n > 3 {} case .marked {} case .flagged {} case .missing {}", ".counted(0)"),
        ("Holder", "", ".held(_)"),
        ("Nested", "", ".sample(.counted(0))"),
        ("b8", "case false {}", "true"),
        ("s8", "case -128, -127, 0 {}", "-126"),
        ("u8", "case 0, 1, 3 {}", "2"),
    ] {
        let source = format!(
            "scope main;\n\nconst Pair := struct {{ left: u32; right: u32; }};\n\n\
             const Holder := union {{ held: Pair; free; }};\n\nconst Nested := union {{ sample: Sample; }};\n\n\
             const Sample := union {{ counted: u32; marked: u32; flagged: b8; missing; }};\n\n\
             const f := fn(value: {scrutinee}) {{\n    switch value {{ {arms} }}\n}};\n"
        );
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics).len(), 1, "{arms}: {diagnostics:?}");
        let expected = format!("no arm of this `switch` takes `{missing}`");
        assert_eq!(diagnostics[0]["message"], expected.as_str(), "{scrutinee} {arms}");
    }
}

/// What a pattern binds is a name of its own arm, read by the patterns beside it as one and by no other arm.
#[test]
fn a_binding_is_a_name_of_its_arm_alone() {
    body_checks(
        "    switch sample {\n        case .counted(n), .marked(n) if n > 1 { return n; }\n        \
         case .flagged(n) { switch n { case true { return 1; } case false {} } }\n        case _ {}\n    }\n    return 0;\n",
    );
    body_error(
        "    switch sample {\n        case .counted(n) {}\n        case _ { return n; }\n    }\n    return 0;\n",
        "N0008",
        3,
    );
    body_error(
        "    switch sample {\n        case .counted(n) {}\n        case _ {}\n    }\n    return n;\n",
        "N0008",
        5,
    );
}

/// The patterns R-212 brings at P6 report it and are never an error of the program.
#[test]
fn patterns_of_a_later_phase_report_it() {
    for (parameter, arm) in [
        ("value: u32", "case 1..3 {}"),
        ("value: Outer", "case .inner(.one) {}"),
        ("value: Outer", "case .inner(1) {}"),
        ("value: Pair", "case _ {}"),
        ("value: String", "case \"a\" {}"),
        ("value: *u32", "case _ {}"),
    ] {
        let source = format!(
            "scope main;\n\nconst Pair := struct {{ left: u32; }};\n\nconst Inner := union {{ one; two; }};\n\n\
             const Outer := union {{ inner: Inner; }};\n\n\
             const f := fn({parameter}) {{\n    switch value {{ {arm} case _ {{}} }}\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P6\n"), "{parameter}: {arm}");
    }
}
