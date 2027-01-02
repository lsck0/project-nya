//! What the arms of a `switch` cover, R-046, R-215: each value a `switch` leaves to no arm and each arm no value reaches
//! is an error, and the verdict equals the enumerator's over generated switches.

use fuzz::oracle::{Pattern, SwitchShape, switch_enumerate, switch_generate};
use harness::sim::{Seed, SeededTest, seeded_run};

use super::super::check::{
    assert_program_checks, check_run, codes_and_lines, one_error, platform_with_std, primary_of, program_check,
    program_one_error_at, variant,
};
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
    body_checks(&one("        case n if n > 3: {};\n        case n: {};\n", "count"));
    body_checks(&one("        case n: {};\n", "count"));
    body_error(&one("        case n if n > 3: {};\n", "count"), "N0035", 1);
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

const CLOSED_SWITCHES: &str = r#"scope main;

const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Signal := struct {
    ready: b8;
    urgent: b8;
};

const turned := fn(direction: Direction) -> Direction {
    return switch direction {
        case .north: { .east };
        case .east: { .south };
        case .south: { .west };
        case .west: { .north };
    };
};

const heading := fn(found: ?Direction) -> u8 {
    return switch found {
        case .some(.north), .some(.south): { 1 };
        case .some(.east): { 2 };
        case .some(.west): { 3 };
        case .none: { 0 };
    };
};

const priority := fn(signal: Signal) -> u8 {
    return switch signal {
        case .{ ready = true, urgent = true }: { 3 };
        case .{ ready = true, urgent = false }: { 2 };
        case .{ ready = false, .. }: { 0 };
    };
};

const flag_value := fn(flag: b8) -> u8 {
    return switch flag {
        case true: { 1 };
        case false: { 0 };
    };
};
"#;

#[test]
fn r046_switch_over_a_closed_enum_union_or_b8_covers_every_value_through_nested_patterns() {
    assert_program_checks(CLOSED_SWITCHES, "switches covering a closed enum, ?Direction, a struct of b8 and a b8");
    let missing = [
        ("        case .west: { .north };\n", "switch direction", "a closed enum missing .west"),
        ("        case .some(.west): { 3 };\n", "switch found", "a union missing .some(.west) under nesting"),
        ("        case .{ ready = true, urgent = false }: { 2 };\n", "switch signal", "struct fields missing a pair"),
        ("        case false: { 0 };\n", "switch flag", "a b8 missing false"),
    ];
    for (arm, needle, what) in missing {
        program_one_error_at(&variant(CLOSED_SWITCHES, arm, ""), needle, what);
    }
    let after_every_value = variant(
        CLOSED_SWITCHES,
        "        case .west: { .north };\n",
        "        case .west: { .north };\n        case _: { .north };\n",
    );
    program_one_error_at(&after_every_value, "case _: { .north };", "a `case _` no value of a closed enum reaches");
    let repeated = variant(
        CLOSED_SWITCHES,
        "        case .some(.west): { 3 };\n",
        "        case .some(.west): { 3 };\n        case .some(.east): { 4 };\n",
    );
    program_one_error_at(&repeated, "case .some(.east): { 4 };", "an arm an earlier arm already takes");
}

#[test]
fn r046_arms_are_tried_in_order() {
    let ordered = "scope main;

const bucket := fn(count: u8) -> u8 {
    return switch count {
        case 5: { 2 };
        case 1..10: { 1 };
        case _: { 0 };
    };
};
";
    assert_program_checks(ordered, "5 before the range holding it");
    let shadowed = variant(
        ordered,
        "        case 5: { 2 };\n        case 1..10: { 1 };\n",
        "        case 1..10: { 1 };\n        case 5: { 2 };\n",
    );
    program_one_error_at(&shadowed, "case 5: { 2 };", "5 after the range that takes it first");
}

/// `bucket(5)` evaluated at compile time, R-210, and checked by an `assert` over that constant, which fails the build
/// when false, R-121: 2 when the first arm that matches runs alone, 1 when another arm runs first, 3 on a fallthrough.
const ARM_ORDER: &str = "scope main;

const bucket := fn(count: u8) -> u8 {
    let mut result: u8 = 0;
    switch count {
        case 5: { result += 2; };
        case 1..10: { result += 1; };
        case _: { };
    }
    return result;
};

const BUCKET := bucket(5);

const main := fn() {
    assert BUCKET == 2;
};
";

#[test]
fn r046_the_first_matching_arm_runs_alone_and_no_arm_falls_through() {
    assert_program_checks(ARM_ORDER, "bucket(5) is 2: the arm of 5 runs, before the range and without falling into it");
    for other in ["assert BUCKET == 1;", "assert BUCKET == 3;"] {
        program_one_error_at(&variant(ARM_ORDER, "assert BUCKET == 2;", other), other, "bucket(5) is no other value");
    }
    let arrow = variant(ARM_ORDER, "        case _: { };\n", "        case _ =>: { };\n");
    program_one_error_at(&arrow, "case _ =>: { };", "a switch arm written with an arrow");
}

const OPEN_SWITCHES: &str = r#"scope main;

const Key := enum open u8 {
    escape = 27;
    space = 32;
};

const byte_kind := fn(count: u8) -> u8 {
    return switch count {
        case 0..=127: { 1 };
        case 128..=255: { 2 };
        case _: { 0 };
    };
};

const letter_kind := fn(letter: char) -> u8 {
    return switch letter {
        case 'a'..='z': { 1 };
        case _: { 3 };
    };
};

const word_kind := fn(word: String) -> u8 {
    return switch word {
        case "quit": { 1 };
        case _: { 4 };
    };
};

const key_kind := fn(key: Key) -> u8 {
    return switch key {
        case .escape: { 1 };
        case .space: { 2 };
        case _: { 5 };
    };
};
"#;

#[test]
fn r046_switch_over_an_open_enum_integer_char_or_string_ends_in_exactly_one_case_underscore() {
    assert_program_checks(OPEN_SWITCHES, "open switches ending in `case _`, one of them left unreachable over u8");
    let missing = [
        ("        case _: { 0 };\n", "switch count", "an integer switch without `case _`, every value covered"),
        ("        case _: { 3 };\n", "switch letter", "a char switch without `case _`"),
        ("        case _: { 4 };\n", "switch word", "a String switch without `case _`"),
        ("        case _: { 5 };\n", "switch key", "an open enum switch naming every value without `case _`"),
    ];
    for (arm, needle, what) in missing {
        program_one_error_at(&variant(OPEN_SWITCHES, arm, ""), needle, what);
    }
    let twice = variant(OPEN_SWITCHES, "        case _: { 3 };\n", "        case _: { 3 };\n        case _: { 6 };\n");
    program_one_error_at(&twice, "case _: { 6 };", "a second `case _`");
    let default = variant(OPEN_SWITCHES, "        case _: { 4 };\n", "        default { 4 }\n");
    program_one_error_at(&default, "default { 4 }", "there is no `default`");
}

/// A switch over a struct of 30 `b8` columns: one arm per column taking it set, then, unless `open`, the arm with
/// every column clear.
fn columns_program(open: bool) -> String {
    const COLUMNS: u32 = 30;
    let fields: String = (0..COLUMNS).map(|column| format!("    c{column:02}: b8;\n")).collect();
    let arms: String =
        (0..COLUMNS).map(|column| format!("        case .{{ c{column:02} = true, .. }}: {{ {column} }};\n")).collect();
    let clear: Vec<String> = (0..COLUMNS).map(|column| format!("c{column:02} = false")).collect();
    let last =
        if open { String::new() } else { format!("        case .{{ {} }}: {{ {COLUMNS} }};\n", clear.join(", ")) };
    format!(
        "scope main;\n\nconst Columns := struct {{\n{fields}}};\n\nconst first_set := fn(columns: Columns) -> u8 {{\n    return switch columns {{\n{arms}{last}    }};\n}};\n"
    )
}

#[test]
fn r046_switch_over_thirty_boolean_columns_checks_inside_the_coverage_budget() {
    assert_program_checks(&columns_program(false), "30 boolean columns, each arm reachable, every value covered");
    let open = columns_program(true);
    program_one_error_at(&open, "switch columns", "30 boolean columns missing the row with every column clear");
}

/// A generated table past any row budget: a switch over a struct of `p<pigeon>_<hole>` flags, 13 pigeons and 12 holes,
/// whose arms are the pigeonhole principle's clauses, one per pigeon that sits in no hole and one per two pigeons that
/// share a hole. No value escapes every arm, every arm takes a value the arms before it leave, and proving it walks a
/// matrix of `n^(c n)` rows, `c` a constant, in any column order, since tree resolution refutes the pigeonhole
/// principle no faster.
fn pigeonhole_program() -> String {
    const PIGEONS: u32 = 13;
    const HOLES: u32 = PIGEONS - 1;
    let flag = |pigeon: u32, hole: u32| format!("p{pigeon:02}_{hole:02}");
    let fields: String = (0..PIGEONS)
        .flat_map(|pigeon| (0..HOLES).map(move |hole| format!("    {}: b8;\n", flag(pigeon, hole))))
        .collect();
    let mut arms = String::new();
    let mut value = 0;
    for pigeon in 0..PIGEONS {
        let clear: Vec<String> = (0..HOLES).map(|hole| format!("{} = false", flag(pigeon, hole))).collect();
        arms.push_str(&format!("        case .{{ {}, .. }}: {{ {value} }};\n", clear.join(", ")));
        value += 1;
    }
    for hole in 0..HOLES {
        for first in 0..PIGEONS {
            for second in first + 1..PIGEONS {
                let (first, second) = (flag(first, hole), flag(second, hole));
                arms.push_str(&format!("        case .{{ {first} = true, {second} = true, .. }}: {{ {value} }};\n"));
                value += 1;
            }
        }
    }
    format!(
        "scope main;\n\nconst Seating := struct {{\n{fields}}};\n\nconst clause := fn(seating: Seating) -> u32 {{\n    return switch seating {{\n{arms}    }};\n}};\n"
    )
}

#[test]
fn r046_a_switch_past_the_coverage_budget_is_an_error_at_the_switch_naming_the_budget() {
    let table = pigeonhole_program();
    let diagnostic =
        program_one_error_at(&table, "switch seating", "a generated table whose coverage walk passes the budget");
    let message = diagnostic["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains("budget"), "the error names the coverage budget: {diagnostic}");
}

const PER_INSTANCE_SWITCHES: &str = r#"scope main;

const meta := scope "std/meta";

const Readings := struct {
    sure: Result(u32, noreturn);
    risky: Result(u32, union { empty; });
};

const value_or_zero := fn(T: type, result: T) -> u32 {
    return switch result {
        case .value(found): { found };
        case .error(_): { 0 };
    };
};

const readings_total := fn(T: type, readings: T) -> u32 {
    let mut total: u32 = 0;
    unroll for field in meta.fields(T) {
        total += switch meta.field_get(readings, field) {
            case .value(found): { found };
            case .error(_): { 0 };
        };
    }
    return total;
};

const never_fails := fn() -> Result(u32, noreturn) {
    return 7;
};

const totals := fn(readings: Readings) -> u32 {
    return value_or_zero(Result(u32, noreturn), never_fails()) + readings_total(Readings, readings);
};
"#;

#[test]
fn r046_an_arm_unreachable_in_a_copy_checked_per_instance_never_errors() {
    assert_program_checks(
        PER_INSTANCE_SWITCHES,
        "error arms that the noreturn instance and the noreturn field copy leave dead",
    );
    let concrete = format!(
        "{PER_INSTANCE_SWITCHES}\nconst direct := fn() -> u32 {{\n    return switch never_fails() {{\n        case .value(found): {{ found }};\n        case .error(_): {{ 0 }};\n    }};\n}};\n"
    );
    let dead_offset = concrete.rfind("case .error(_): { 0 };").expect("the dead arm stands");
    let dead = u64::try_from(concrete[..dead_offset].matches('\n').count() + 1).expect("a line fits");
    let diagnostic = one_error(&concrete, "the same error arm in a body checked once over Result(u32, noreturn)");
    assert_eq!(primary_of(&diagnostic)["line"].as_u64(), Some(dead), "the error is at the dead arm of `direct`");
}

const EMPTY_PAYLOAD_SWITCHES: &str = r#"scope main;

const meta := scope "std/meta";

const Outcome := union {
    done: u32;
    stuck: noreturn;
};

const value_or := fn(result: Result($T, $E), fallback: T) -> T {
    return switch result {
        case .value(found): { found };
        case .error(_): { fallback };
    };
};

const never_fails := fn() -> Result(u32, noreturn) {
    return 7;
};

const generic_read := fn() -> u32 {
    return value_or(never_fails(), 0);
};

const direct_read := fn() -> u32 {
    return switch never_fails() {
        case .value(found): { found };
    };
};

const finished := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(count): { count };
    };
};

const foreign := fn(any: meta.Any) -> u32 {
    if let .some(cast) := meta.cast(Outcome, any) {
        return switch cast {
            case .done(count): { count };
            case .stuck(_): { 0 };
        };
    }
    return 1;
};

@c_import const outcome_current: fn() -> ?*Outcome;

const imported := fn() -> u32 {
    if let .some(current) := outcome_current() {
        return switch current {
            case .done(count): { count };
            case .stuck(_): { 2 };
        };
    }
    return 3;
};
"#;

#[test]
fn r046_coverage_leaves_out_built_noreturn_payloads_and_judges_reachability_at_the_definition() {
    assert_program_checks(
        EMPTY_PAYLOAD_SWITCHES,
        "a generic error arm dead for E = noreturn, noreturn payloads without arms on built values",
    );
    let foreign = variant(EMPTY_PAYLOAD_SWITCHES, "            case .stuck(_): { 0 };\n", "");
    assert_program_checks(&foreign, "an empty payload behind a pointer from meta.cast needs no arm");
    let imported = variant(EMPTY_PAYLOAD_SWITCHES, "            case .stuck(_): { 2 };\n", "");
    assert_program_checks(&imported, "an empty payload behind a pointer from @c_import needs no arm");
}

/// The checker's verdict on generated switches equals the brute-force enumeration of `fuzz::oracle`, the one
/// exhaustiveness enumerator, COMPILER_SPEC, Fuzzing: an error at each arm no value reaches, then one at the `switch`
/// when some value reaches no arm, and nothing else.
#[test]
fn r046_coverage_verdict_equals_a_brute_force_enumeration_over_generated_switches() {
    let test = SeededTest::new(
        "frontend",
        "r046_coverage_verdict_equals_a_brute_force_enumeration_over_generated_switches",
        100_000,
    );
    seeded_run(&test, |seed: Seed| {
        let generated = fuzz::oracle::switch_generate(seed, fuzz::oracle::SwitchShape::Concrete);
        let coverage = fuzz::oracle::switch_enumerate(&generated.switch);
        let mut expected: Vec<u64> =
            coverage.unreachable.iter().map(|arm| u64::from(generated.arm_lines[*arm as usize])).collect();
        if coverage.missing.is_some() {
            expected.push(u64::from(generated.switch_line));
        }
        expected.sort_unstable();
        let (code, diagnostics) = program_check(&generated.source);
        let mut lines: Vec<u64> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["severity"] == "error")
            .filter_map(|diagnostic| primary_of(diagnostic)["line"].as_u64())
            .collect();
        lines.sort_unstable();
        let expected_code = u8::from(!expected.is_empty());
        let count = diagnostics.len();
        if (code, lines.len(), &lines) != (expected_code, count, &expected) {
            return Err(format!(
                "exit {code}, errors on lines {lines:?} of {count} diagnostics; the enumeration expects exit \
                 {expected_code} and errors on lines {expected:?}:\n{}",
                generated.source
            ));
        }
        Ok(())
    });
}
