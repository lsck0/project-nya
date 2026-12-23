//! `switch`: what its arms give its place, which of them it needs and which no value reaches, its patterns, what they
//! bind and its guards.

use harness::sim::Seed;

use super::super::check::{
    check_error_text, check_run, codes_and_lines, line_containing, platform_with_std, with_meta,
};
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
    body_error("    return switch flag {\n        case true { 1; }\n        case false { 2 }\n    };\n", "N0040", 2);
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
        body_error(&one(arms, scrutinee), "N0035", 1);
    }
    let unreachable = [
        ("        case true {}\n        case true {}\n        case false {}\n", "flag", 3),
        ("        case true {}\n        case false {}\n        case _ {}\n", "flag", 4),
        ("        case 1 {}\n        case 2 {}\n        case 1, 2 if flag {}\n        case _ {}\n", "count", 4),
        ("        case _ {}\n        case 1 {}\n", "count", 3),
        ("        case .missing {}\n        case .missing {}\n        case _ {}\n", "sample", 3),
    ];
    for (arms, scrutinee, line) in unreachable {
        body_error(&one(arms, scrutinee), "N0036", line);
    }
    body_checks(&one("        case n if n > 3 {}\n        case n {}\n        case _ {}\n", "count"));
    body_error(&one("        case n {}\n", "count"), "N0035", 1);
    let every: String = (0..256).map(|value| format!("        case {value} {{}}\n")).collect();
    body_error(&one(&every, "small"), "N0035", 1);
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
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0036".to_owned(), 14)]));
}

#[test]
fn a_pattern_its_scrutinee_does_not_have_is_one_error() {
    let refused = [
        ("case .absent(n) { return n; }", "sample", "N0037"),
        ("case .missing(n) { return n; }", "sample", "N0037"),
        ("case .counted() {}", "sample", "N0037"),
        ("case .counted {}", "count", "N0037"),
        ("case 300 {}", "small", "N0010"),
        ("case true {}", "count", "N0009"),
        ("case leave() {}", "count", "N0037"),
        ("case (leave()) {}", "count", "N0037"),
        ("case .counted(n), .marked {}", "sample", "N0037"),
        ("case .counted(n), .flagged(n) {}", "sample", "N0037"),
        ("case .counted(n), .marked(m) {}", "sample", "N0037"),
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
    body_error(&guarded("let .some := n"), "N0037", 2);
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

/// `-0.0` and NaN make a float ambiguous as a pattern, so one is refused for a guard, literal or constant, R-212.
#[test]
fn no_float_is_a_pattern() {
    for pattern in ["1.5", "-0.0", "1", "(0.5)", "HALF", "UNTYPED"] {
        let source = format!(
            "scope main;\n\nconst HALF: f32 = 0.5;\nconst UNTYPED := 0.5;\n\nconst f := fn(value: f32) {{\n    \
             switch value {{\n        case {pattern} {{}}\n        case _ {{}}\n    }}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0037".to_owned(), 8)]), "{pattern}");
    }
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

/// The pattern after `is` is no value, R-276: its names are never looked up, whether the chain folds or not.
#[test]
fn a_pattern_after_is_is_never_checked_as_a_value() {
    let source = |test: &str| format!("scope main;\n\nconst f := fn(size: u32) {{\n    let tested := {test};\n}};\n");
    let platform = platform_with_std(Seed(0));
    for test in ["size is .{ width as w }", "size is .{ width as w } and true", "size is .one"] {
        let (code, errors) = check_error_text(&platform, source(test).as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P1b\n"), "{test}");
    }
    for (test, expected) in [
        ("missing is .{ width as w }", "N0008"),
        ("size is .{ width = w }", "N0032"),
        ("size is .{ width as w } <+> 3", "N0015"),
    ] {
        let (_, code, diagnostics) = check_run(&platform, source(test).as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(expected.to_owned(), 4)]), "{test}");
    }
}

/// An arm a template's quote writes never reports, R-272; the arms written in the use do.
#[test]
fn an_arm_a_template_writes_is_never_unreachable() {
    body_checks("    let kept := count else { return 1; };\n    return kept;\n");
    body_checks("    if let kept := count { return kept; } else { return 1; }\n");
    body_error(
        "    if flag {\n        switch flag {\n            case _ {}\n            case true {}\n        }\n    }\n    return 1;\n",
        "N0036",
        4,
    );
}

/// A pointer reads as its pointee where a value stands, R-283, and a pattern is no such place: it is an error wherever
/// it stands, and never an arm that vanishes.
#[test]
fn a_pointer_to_the_scrutinee_s_type_is_no_pattern() {
    let head = "    let flags := flag;\n    let at := &flags;\n";
    for (body, line) in [
        ("    switch flag {\n        case (at) { return 1; }\n        case true, false {}\n    }\n    return 2;\n", 4),
        ("    return switch flag {\n        case (at) { 1 }\n    };\n", 4),
        (
            "    return switch flag {\n        case true { 1 }\n        case ((at)) { 2 }\n        case false { 3 }\n    };\n",
            5,
        ),
        (
            "    switch count {\n        case _ if let (at) := flag { return 1; }\n        case _ {}\n    }\n    return 2;\n",
            4,
        ),
    ] {
        body_error(&format!("{head}{body}"), "N0037", line);
    }
    let source = "scope main;\n\nconst P := struct { at: *u8; to: *mut u8; };\n\nconst same := fn(at: *u8) -> *u8 {\n    \
                  return at;\n};\n\nconst f := fn(p: P, value: u8) {\n    switch value {\n        case PATTERN {}\n        \
                  case _ {}\n    }\n};\n";
    for pattern in ["p.at", "(p.to)", "(same(p.at))"] {
        let source = source.replace("PATTERN", pattern);
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [("N0037".to_owned(), 11)], "{pattern}: {diagnostics:?}");
    }
}

#[test]
fn an_unknown_name_in_a_pattern_is_reported_once() {
    body_error("    return switch count {\n        case (n) { n + n }\n        case _ { 1 }\n    };\n", "N0008", 2);
    body_error("    return switch count {\n        case (n), 3 { n }\n        case _ { 1 }\n    };\n", "N0008", 2);
}

/// A name in parentheses that is a type or a scope is that one error: it binds nothing, so it shadows nothing, R-380.
#[test]
fn a_type_or_a_scope_in_a_pattern_is_reported_once() {
    for name in ["P", "u8", "meta"] {
        let source = with_meta(&format!(
            "const P := struct {{ x: u64; }};\n\nconst f := fn(value: u64) {{\n    switch value {{\n        \
             case ({name}) {{}}\n        case _ {{}}\n    }}\n}};\n"
        ));
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let expected = vec![("N0017".to_owned(), line_containing(&source, "case ("))];
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected), "{name}: {diagnostics:?}");
    }
}

#[test]
fn a_guard_s_let_matches_what_a_case_does() {
    let source = "scope main;\n\nconst f := fn(value: s32) -> s32 {\n    return switch value {\n        \
                  case _ if let -1 := value { 1 }\n        case _ if let (-2) := value and let 3 := value { 2 }\n        \
                  case _ { 3 }\n    };\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// Each variant found by its name among many, the first and last in order of name and of declaration among them.
#[test]
fn a_switch_finds_each_variant_of_a_wide_union() {
    let names: Vec<String> = (0..300).map(|index| format!("v{}", (index * 7) % 300)).collect();
    let variants: String = names.iter().map(|name| format!("    {name}: u32;\n")).collect();
    let arms: String = names.iter().rev().map(|name| format!("        case .{name}(n) {{ n }}\n")).collect();
    let source = |extra: &str| {
        format!(
            "scope main;\n\nconst Wide := union {{\n{variants}}};\n\nconst f := fn(wide: Wide) -> u32 {{\n    \
             return switch wide {{\n{arms}{extra}    }};\n}};\n\nconst g := fn() -> u32 {{\n    return f(.v299(1));\n}};\n"
        )
    };
    for (extra, expected) in
        [("", None), ("        case .v300 { 1 }\n", Some("N0037")), ("        case .a { 1 }\n", Some("N0037"))]
    {
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source(extra).as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!(codes, expected.into_iter().collect::<Vec<_>>(), "{extra}: {diagnostics:?}");
    }
}

/// The `else` of a `let` ends its path, R-212, whether its pattern may fail or takes every value: an end a path reaches
/// is one error at the `else`, and a value there is not the `let`'s.
#[test]
fn the_else_of_a_let_ends_its_path() {
    let fails = [
        "    let kept := count\n        else { count; };\n    return kept;\n",
        "    let kept := count\n        else { 0 };\n    return kept;\n",
        "    let .counted(kept) := sample\n        else { 0 };\n    return kept;\n",
        "    let .counted(kept) := sample\n        else {};\n    return kept;\n",
        "    let .counted(kept) := sample\n        else { if flag { return 1; } };\n    return kept;\n",
    ];
    for body in fails {
        body_error(body, "N0040", 2);
    }
    for end in
        ["return 1;", "leave();", "leave()", "{ return 1; }", "if flag { return 1; } else { leave(); }", "loop {}"]
    {
        body_checks(&format!("    let .counted(kept) := sample else {{ {end} }};\n    return kept;\n"));
    }
    body_checks(
        "    while flag {\n        let .counted(kept) := sample else { break; };\n        let .counted(same) := sample else { \
         continue; };\n        return kept + same;\n    }\n    return 1;\n",
    );
}
