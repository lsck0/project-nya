//! What the arms of a `switch` cover, R-046, R-215: each value a `switch` leaves to no arm and each arm no value reaches
//! is an error, and the verdict equals the enumerator's over generated switches.

use fuzz::oracle::{Pattern, SwitchShape, switch_enumerate, switch_generate};
use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};
use super::control::{body_checks, body_error};

#[test]
fn a_switch_covers_every_value_and_each_arm_is_reached() {
    let one = |arms: &str, scrutinee: &str| format!("    switch {scrutinee} {{\n{arms}    }}\n    return 1;\n");
    let uncovered = [
        ("        case true: {};\n", "flag"),
        ("        case .counted: {};\n        case .marked: {};\n        case .missing: {};\n", "sample"),
        (
            "        case .counted(n) if n > 3: {};\n        case .marked: {};\n        case .flagged: {};\n        \
          case .missing: {};\n",
            "sample",
        ),
        ("        case 0: {};\n", "count"),
        ("        case _ if flag: {};\n", "count"),
        ("", "flag"),
    ];
    for (arms, scrutinee) in uncovered {
        body_error(&one(arms, scrutinee), "N0035", 1);
    }
    let unreachable = [
        ("        case true: {};\n        case true: {};\n        case false: {};\n", "flag", 3),
        ("        case true: {};\n        case false: {};\n        case _: {};\n", "flag", 4),
        ("        case 1: {};\n        case 2: {};\n        case 1, 2 if flag: {};\n        case _: {};\n", "count", 4),
        ("        case _: {};\n        case 1: {};\n", "count", 3),
        ("        case .missing: {};\n        case .missing: {};\n        case _: {};\n", "sample", 3),
    ];
    for (arms, scrutinee, line) in unreachable {
        body_error(&one(arms, scrutinee), "N0036", line);
    }
    body_checks(&one("        case n if n > 3: {};\n        case n: {};\n        case _: {};\n", "count"));
    body_error(&one("        case n: {};\n", "count"), "N0035", 1);
    let every: String = (0..256).map(|value| format!("        case {value}: {{}};\n")).collect();
    body_error(&one(&every, "small"), "N0035", 1);
    body_checks(&one(&format!("{every}        case _: {{}};\n"), "small"));
}

#[test]
fn a_variant_whose_payload_has_no_value_needs_no_arm() {
    let platform = platform_with_std(Seed(0));
    let program = |arm: &str| {
        format!(
            "scope main;\n\nconst Reason := struct {{ cause: noreturn; }};\n\nconst Outcome := union {{\n    done: u32;\n    \
             never: noreturn;\n    blocked: Reason;\n}};\n\nconst finish := fn(outcome: Outcome) -> u32 {{\n    \
             return switch outcome {{\n        case .done(count): {{ count }};\n{arm}    }};\n}};\n"
        )
    };
    let (_, code, diagnostics) = check_run(&platform, program("").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "R-060, R-215: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, program("        case .never(_): { 0 };\n").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0036".to_owned(), 14)]));
}

/// An arm that one instance leaves without a value is one that another needs, so no instance reports it, R-046. A
/// value that no arm of an instance takes is still an error.
#[test]
fn an_instance_reports_no_unreachable_arm() {
    let platform = platform_with_std(Seed(0));
    let source = |arms: &str, error: &str| {
        format!(
            "scope main;\n\nconst Failure := union {{ lost; }};\n\n\
             const taken := fn(answer: *?Result($T, $E)) {{\n    let copy := *answer;\n    switch copy {{ {arms} }}\n}};\n\n\
             const f := fn(answer: *?Result(u32, {error})) {{\n    taken(answer);\n}};\n"
        )
    };
    let nested = "case .some(.value(value)): {}; case .some(_): {}; case .none: {};";
    let named = "case .some(.value(value)): {}; case .some(.error(_)): {}; case .none: {};";
    let open = "case .some(.value(value)): {}; case .none: {};";
    for (arms, error, expected) in [
        (nested, "Failure", (0, vec![])),
        (nested, "noreturn", (0, vec![])),
        (named, "Failure", (0, vec![])),
        (named, "noreturn", (0, vec![])),
        (open, "Failure", (1, vec![("N0035".to_owned(), 7)])),
        (open, "noreturn", (0, vec![])),
    ] {
        let (_, code, diagnostics) = check_run(&platform, source(arms, error).as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), expected, "{error}: {arms}: {diagnostics:?}");
    }
}

/// Behind a pointer an arm for a variant without a value may stand and is never asked for, R-046, wherever the pointer
/// comes from and however deep the variant lies; a `switch` on the value itself refuses it.
#[test]
fn behind_a_pointer_the_arm_of_an_empty_payload_may_stand_and_is_never_asked_for() {
    let source = |scrutinee: &str, arms: &str| {
        format!(
            "scope main;\n\nconst Outcome := union {{ done: u32; never: noreturn; }};\n\n\
             const Holder := union {{ outcome: Outcome; at: *Outcome; free; }};\n\n\
             const Nothing := union {{ absent: noreturn; }};\n\n\
             const f := fn(value: {scrutinee}) {{\n    switch value {{ {arms} }}\n}};\n"
        )
    };
    for (scrutinee, arms, code) in [
        ("Outcome", "case .done(_): {};", None),
        ("Outcome", "case .done(_): {}; case .never(_): {};", Some("N0036")),
        ("Outcome", "case .done(_): {}; case _: {};", Some("N0036")),
        ("*Outcome", "case .done(_): {};", None),
        ("*Outcome", "case .done(_): {}; case .never(_): {};", None),
        ("*Outcome", "case .never(at): {}; case .done(_): {};", None),
        ("*Outcome", "case .done(_): {}; case _: {};", None),
        ("*Outcome", "case .never(_): {};", Some("N0035")),
        ("*Outcome", "case .done(_): {}; case .never(_): {}; case .never(_): {};", Some("N0036")),
        ("*Outcome", "case _: {}; case .never(_): {};", Some("N0036")),
        ("*Holder", "case .outcome(.done(_)), .at(.done(_)): {}; case .free: {};", None),
        ("*Holder", "case .outcome(_), .at(_): {}; case .free: {};", None),
        ("*Holder", "case .outcome(.never(_)), .at(.never(_)): {}; case .outcome(_), .at(_), .free: {};", None),
        ("*Holder", "case .outcome(.never(_)), .at(_), .free: {};", Some("N0035")),
        ("Holder", "case .outcome(.done(_)), .at(.done(_)): {}; case .free: {};", None),
        ("Holder", "case .outcome(_), .at(.done(_)): {}; case .at(.never(_)): {}; case .free: {};", None),
        ("Holder", "case .outcome(.done(_)), .at(_), .free: {}; case .outcome(.never(_)): {};", Some("N0036")),
        ("*(Outcome, b8)", "case (.done(_), _): {};", None),
        ("*(Outcome, b8)", "case (.done(_), _): {}; case (.never(_), true): {};", None),
        ("*(Outcome, b8)", "case (.done(_), true): {}; case (.never(_), _): {};", Some("N0035")),
        ("*Nothing", "case .absent(_): {};", None),
        ("*Nothing", "", None),
    ] {
        let source = source(scrutinee, arms);
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!(codes, Vec::from_iter(code), "{scrutinee} {arms}: {diagnostics:?}");
    }
}

/// The error of a `switch` names the first value no arm takes as a pattern, in R-046's order.
#[test]
fn the_first_value_no_arm_takes_is_named() {
    for (scrutinee, arms, missing) in [
        ("Sample", "case .counted(_): {}; case .missing: {};", ".marked(0)"),
        ("Sample", "case .counted(_), .marked(_): {}; case .missing: {};", ".flagged(false)"),
        ("Sample", "case .counted(_), .marked(_), .flagged(_): {};", ".missing"),
        (
            "Sample",
            "case .counted(n) if n > 3: {}; case .marked: {}; case .flagged: {}; case .missing: {};",
            ".counted(0)",
        ),
        ("Holder", "", ".held(.{ left = 0, right = 0 })"),
        ("Tree", "", ".node(_)"),
        ("*Tree", "case .node(.node): {};", ".node(.leaf(.{ text = _, size = 0 }))"),
        ("*Sample", "", ".counted(0)"),
        ("Nested", "", ".sample(.counted(0))"),
        ("b8", "case false: {};", "true"),
        ("s8", "case -128, -127, 0: {};", "-126"),
        ("u8", "case 0, 1, 3: {};", "2"),
    ] {
        let source = format!(
            "scope main;\n\nconst Pair := struct {{ left: u32; right: u32; }};\n\n\
             const Holder := union {{ held: Pair; free; }};\n\nconst Nested := union {{ sample: Sample; }};\n\n\
             const Sample := union {{ counted: u32; marked: u32; flagged: b8; missing; }};\n\n\
             const Leaf := struct {{ text: String; size: u8; }};\n\nconst Tree := union {{ node: *Tree; leaf: Leaf; }};\n\n\
             const f := fn(value: {scrutinee}) {{\n    switch value {{ {arms} }}\n}};\n"
        );
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics).len(), 1, "{arms}: {diagnostics:?}");
        let expected = format!("no arm of this `switch` takes `{missing}`");
        assert_eq!(diagnostics[0]["message"], expected.as_str(), "{scrutinee} {arms}");
    }
}

/// The error of a missing value adds the `case` that takes it, for the author to fill, as wide as the other arms let
/// it.
#[test]
fn an_uncovered_switch_offers_the_missing_case() {
    let source = |arms: &str| {
        format!(
            "scope main;\n\nconst Cause := union {{ empty; long: u32; }};\n\n\
             const Step := union {{ failed: Cause; count: u32; }};\n\nconst f := fn(step: Step, count: u8) {{\n{arms}}};\n"
        )
    };
    for (arms, expected) in [
        (
            "    switch step {\n        case .count(_): {};\n    }\n",
            "    switch step {\n        case .count(_): {};\n        case .failed(_): {};\n    }\n",
        ),
        (
            "    switch step {\n        case .count(_), .failed(.empty): {};\n    }\n",
            "    switch step {\n        case .count(_), .failed(.empty): {};\n        case .failed(.long(_)): {};\n    }\n",
        ),
        (
            "    switch step { case .failed(_), .count(0): {}; }\n",
            "    switch step { case .failed(_), .count(0): {}; case .count(_): {}; }\n",
        ),
        (
            "    switch count { case 0 if count > 3: {}; }\n",
            "    switch count { case 0 if count > 3: {}; case _: {}; }\n",
        ),
        (
            "    switch step { case .failed(_): {}; case .count(0) if count > 3: {}; }\n",
            "    switch step { case .failed(_): {}; case .count(0) if count > 3: {}; case .count(_): {}; }\n",
        ),
        (
            "    switch count {\n        case 1: {};\n    }\n",
            "    switch count {\n        case 1: {};\n        case _: {};\n    }\n",
        ),
    ] {
        let platform = platform_with_std(Seed(0));
        let written = source(arms);
        let (_, _, diagnostics) = check_run(&platform, written.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics).len(), 1, "{arms}: {diagnostics:?}");
        let edits = diagnostics[0]["edits"].as_array().expect("the error has its edits");
        assert_eq!((edits.len(), &edits[0]["applicability"]), (1, &"suggested".into()), "{arms}: {edits:?}");
        let at = edits[0]["span"]["byte_start"].as_u64().expect("an edit has its place") as usize;
        let mut fixed = written.clone();
        fixed.insert_str(at, edits[0]["text"].as_str().expect("an edit has its text"));
        assert_eq!(fixed, source(expected));
        let (_, code, diagnostics) = check_run(&platform, fixed.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{fixed}: {diagnostics:?}");
    }
}

/// An arm a template's quote writes never reports, R-272; the arms written in the use do.
#[test]
fn an_arm_a_template_writes_is_never_unreachable() {
    body_checks("    let kept := count else { return 1; };\n    return kept;\n");
    body_checks("    if let kept := count { return kept; } else { return 1; }\n");
    body_error(
        "    if flag {\n        switch flag {\n            case _: {};\n            case true: {};\n        }\n    }\n    return 1;\n",
        "N0036",
        4,
    );
}

/// Whether the checker does not take the pattern yet, whose phase it names.
fn is_of_a_later_phase(pattern: &Pattern) -> bool {
    matches!(
        pattern,
        Pattern::Char(_)
            | Pattern::String(_)
            | Pattern::IntegerRange { .. }
            | Pattern::CharRange { .. }
            | Pattern::Struct { .. }
    )
}

/// The verdict on each generated switch equals the enumerator's, the missing value as it writes it, as far as the
/// switch's patterns are ones the checker takes.
#[test]
fn a_verdict_equals_the_enumerator_s() {
    const SEEDS: u64 = 3_000;
    let platform = platform_with_std(Seed(0));
    let mut judged = 0;
    let mut uncovered = 0;
    for seed in 0..SEEDS {
        let generated = switch_generate(Seed(seed), SwitchShape::Concrete);
        let (_, code, diagnostics) = check_run(&platform, generated.source.as_bytes());
        // An error beside such a pattern ends the check with 1, and its arm is judged by no phase yet.
        if code == 2 || generated.switch.patterns.iter().any(is_of_a_later_phase) {
            continue;
        }
        judged += 1;
        let coverage = switch_enumerate(&generated.switch);
        let mut expected: Vec<(String, u64)> = coverage
            .unreachable
            .iter()
            .map(|&arm| ("N0036".to_owned(), u64::from(generated.arm_lines[arm as usize])))
            .collect();
        expected.extend(coverage.missing.iter().map(|_| ("N0035".to_owned(), u64::from(generated.switch_line))));
        expected.sort_by_key(|&(_, line)| line);
        assert_eq!(codes_and_lines(&diagnostics), expected, "seed {seed}: {coverage:?}\n{}", generated.source);
        if let Some(missing) = coverage.missing {
            uncovered += 1;
            let message = format!("no arm of this `switch` takes `{missing}`");
            assert_eq!(diagnostics[0]["message"], message.as_str(), "seed {seed}:\n{}", generated.source);
        }
    }
    assert!(
        judged > SEEDS / 5 && uncovered > judged / 10,
        "{judged} switches judged, {uncovered} with a value missing"
    );
}

/// `name @ pattern` covers what its pattern covers, R-212.
#[test]
fn r212_a_name_for_the_whole_covers_what_its_pattern_does() {
    let one = |arms: &str, scrutinee: &str| format!("    switch {scrutinee} {{\n{arms}    }}\n    return 1;\n");
    body_checks(&one("        case yes @ true: {};\n        case no @ false: {};\n", "flag"));
    body_checks(&one("        case low @ 0: {};\n        case _: {};\n", "count"));
    body_error(&one("        case yes @ true: {};\n", "flag"), "N0035", 1);
    body_error(&one("        case a @ 1: {};\n        case b @ 1: {};\n        case _: {};\n", "count"), "N0036", 3);
}
