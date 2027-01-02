//! `switch`: what its arms give its place, its patterns, what they bind and its guards.

use harness::sim::Seed;

use crate::lines::line_of;

use super::super::check::{
    algebraic_reports, assert_names, assert_program_checks, check_error_text, check_run, check_source, check_text,
    codes_and_lines, line_containing, one_error_within, platform_with_std, primary_line, program_one_error_at,
    program_run, variant, with_meta,
};
use super::control::{body_checks, body_error};

#[test]
fn a_switch_gives_its_place_the_value_of_each_arm() {
    for body in [
        "    return switch sample {\n        case .counted(n), .marked(n): { n };\n        case .flagged(_): { 1 };\n        \
         case .missing: { return 2; };\n    };\n",
        "    return switch count {\n        case 0, 1: { 1 };\n        case LIMIT: { 2 };\n        case _: { count };\n    };\n",
        "    let found := switch flag {\n        case true: { count };\n        case false: { leave() };\n    };\n    return found;\n",
        "    switch flag {\n        case true: { return 1; };\n        case false: { leave(); };\n    }\n",
        "    return (switch flag { case true: { switch small { case 0: { 1 }; case _: { 2 }; } }; case false: { { 3 } }; });\n",
        "    switch sample {\n        case .flagged: {};\n        case _: {};\n    }\n    return 1;\n",
    ] {
        body_checks(body);
    }
    body_error(
        "    let found := switch flag {\n        case true: { count };\n        case false: { small };\n    };\n    return 1;\n",
        "N0009",
        3,
    );
    body_error(
        "    return switch flag {\n        case true: { 1; };\n        case false: { 2 };\n    };\n",
        "N0040",
        2,
    );
    body_error(
        "    return switch flag {\n        case true: { flag };\n        case false: { 2 };\n    };\n",
        "N0009",
        2,
    );
}

#[test]
fn a_pattern_its_scrutinee_does_not_have_is_one_error() {
    let refused = [
        ("case .absent(n): { return n; };", "sample", "N0037"),
        ("case .missing(n): { return n; };", "sample", "N0037"),
        ("case .counted(): {};", "sample", "N0037"),
        ("case .counted: {};", "count", "N0037"),
        ("case 300: {};", "small", "N0010"),
        ("case true: {};", "count", "N0009"),
        ("case leave(): {};", "count", "N0037"),
        ("case (leave()): {};", "count", "N0037"),
        ("case .counted(n), .marked: {};", "sample", "N0037"),
        ("case .counted(n), .flagged(n): {};", "sample", "N0037"),
        ("case .counted(n), .marked(m): {};", "sample", "N0037"),
    ];
    for (arm, scrutinee, code) in refused {
        let body = format!("    switch {scrutinee} {{\n        {arm}\n        case _: {{}};\n    }}\n    return 1;\n");
        body_error(&body, code, 2);
    }
}

/// A syntax error in a union leaves its variants unknown, and what matches them says nothing more, R-380.
#[test]
fn a_pattern_over_a_union_in_error_leaves_the_one_error_of_the_union() {
    for arm in [
        ".second(.none)",
        ".second(_)",
        ".second",
        ".second(1), .third",
        "1",
        "(1, _)",
        "other if let .second := choice",
    ] {
        let source = format!(
            "scope main;\n\nconst Choice := union {{ empty; y first: u8; second: ?u8; }};\n\n\
            const read := fn(choice: Choice) -> s32 {{\n    return switch choice {{\n        case {arm}: {{ 1 }};\n        \
            case _: {{ 2 }};\n    }};\n}};\n\nconst main := fn() {{\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0003".to_owned(), 3)]), "{arm}");
    }
}

#[test]
fn a_guard_reads_what_the_entries_before_it_bind() {
    body_checks(
        "    return switch sample {\n        case .counted(n) if n > 3 and let .marked(m) := sample and m > n: { m };\n        \
         case .counted(n) if let whole := n and (whole > 1): { whole };\n        case _: { 0 };\n    };\n",
    );
    let guarded = |guard: &str| {
        format!("    switch count {{\n        case n if {guard}: {{}};\n        case _: {{}};\n    }}\n    return 1;\n")
    };
    body_checks("    switch flag {\n        case true if leave(): {};\n        case _: { return 1; };\n    }\n");
    body_error(&guarded("n"), "N0009", 2);
    body_error(&guarded("m > 1 and let m := n"), "N0008", 2);
    body_error(&guarded("let .some := n"), "N0037", 2);
}

/// What a pattern binds is a name of its own arm, read by the patterns beside it as one and by no other arm.
#[test]
fn a_binding_is_a_name_of_its_arm_alone() {
    body_checks(
        "    switch sample {\n        case .counted(n), .marked(n) if n > 1: { return n; };\n        \
         case .flagged(n): { switch n { case true: { return 1; }; case false: {}; } };\n        case _: {};\n    }\n    return 0;\n",
    );
    body_error(
        "    switch sample {\n        case .counted(n): {};\n        case _: { return n; };\n    }\n    return 0;\n",
        "N0008",
        3,
    );
    body_error(
        "    switch sample {\n        case .counted(n): {};\n        case _: {};\n    }\n    return n;\n",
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
             switch value {{\n        case {pattern}: {{}};\n        case _: {{}};\n    }}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0037".to_owned(), 8)]), "{pattern}");
    }
}

/// The patterns R-212 brings at P6 report it and are never an error of the program, nor are uses of their names.
#[test]
fn patterns_of_a_later_phase_report_it() {
    for (parameter, arm, phase) in [
        ("value: u32", "case 1..3: {};", "P6"),
        ("value: Pair", "case _: {};", "P6"),
        ("value: Pair", "case .{ left } if left > 0: {};", "P6"),
        ("value: Pair", "case .{ left as other, .. } if other > 0: {};", "P6"),
        ("value: Pair", "case .{ left = .{ inner } } if inner > 0: {};", "P6"),
        ("value: (String, u32)", "case (\"a\", _): {};", "P6"),
    ] {
        let source = format!(
            "scope main;\n\nconst Pair := struct {{ left: u32; }};\n\n\
             const f := fn({parameter}) {{\n    switch value {{ {arm} case _: {{}}; }}\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        let expected = format!("nya check: not supported yet: {phase}\n");
        assert_eq!((code, errors), (2, expected), "{parameter}: {arm}");
    }
}

/// The names a struct pattern in `let` binds are known after it, though the pattern itself is P6's: a plain field, a new
/// name and what is inside a field. `field = name` is the mistake N0032 names, and its name is known too, in a `case`
/// as in a `let`; only the name of a constant is matched and binds nothing.
#[test]
fn the_names_of_a_struct_pattern_are_known_after_a_let() {
    let platform = platform_with_std(Seed(0));
    let source = |body: &str| {
        format!(
            "scope main;\n\nconst Inner := struct {{ depth: u32; }};\n\n\
             const Size := struct {{ width: u32; height: u32; inner: Inner; }};\n\nconst LIMIT: u32 = 3;\n\n\
             const f := fn(size: Size) -> u32 {{\n    {body}\n}};\n"
        )
    };
    for body in [
        "let .{ width, .. } := size; return width;",
        "let .{ width as w, .. } := size; return w;",
        "let .{ inner = .{ depth }, .. } := size; return depth;",
        "let .{ width as w, height, inner = .{ depth as d } } := size; return w * height + d;",
        "switch size { case .{ width = LIMIT, height, .. }: { return height; }; case _: { return LIMIT; }; }",
    ] {
        let (code, errors) = check_error_text(&platform, source(body).as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P6\n"), "{body}");
    }
    for (body, expected) in [
        ("let .{ width = w, .. } := size; return w;", "N0032"),
        ("let .{ inner = .{ depth = d }, .. } := size; return d;", "N0032"),
        ("switch size { case .{ width = w, .. }: { return w; }; case _: { return 0; }; }", "N0032"),
        ("let .{ width as w, .. } := size; return width;", "N0008"),
    ] {
        let (_, code, diagnostics) = check_run(&platform, source(body).as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(expected.to_owned(), 10)]), "{body}");
    }
}

/// The pattern after `is` is no value, R-276: its names are never looked up, whether the chain folds or not.
#[test]
fn a_pattern_after_is_is_never_checked_as_a_value() {
    let source = |test: &str| format!("scope main;\n\nconst f := fn(size: u32) {{\n    let tested := {test};\n}};\n");
    let platform = platform_with_std(Seed(0));
    for test in ["size is .{ width as w }", "size is .{ width as w } and true", "size is .one"] {
        let (code, errors) = check_error_text(&platform, source(test).as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P6\n"), "{test}");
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

/// A pointer reads as its pointee where a value stands, R-283, and a pattern is no such place: it is an error wherever
/// it stands, and never an arm that vanishes.
#[test]
fn a_pointer_to_the_scrutinee_s_type_is_no_pattern() {
    let head = "    let flags := flag;\n    let at := &flags;\n";
    for (body, line) in [
        (
            "    switch flag {\n        case (at): { return 1; };\n        case true, false: {};\n    }\n    return 2;\n",
            4,
        ),
        ("    return switch flag {\n        case (at): { 1 };\n    };\n", 4),
        (
            "    return switch flag {\n        case true: { 1 };\n        case ((at)): { 2 };\n        case false: { 3 };\n    };\n",
            5,
        ),
        (
            "    switch count {\n        case _ if let (at) := flag: { return 1; };\n        case _: {};\n    }\n    return 2;\n",
            4,
        ),
    ] {
        body_error(&format!("{head}{body}"), "N0037", line);
    }
    let source = "scope main;\n\nconst P := struct { at: *u8; to: *mut u8; };\n\nconst same := fn(at: *u8) -> *u8 {\n    \
                  return at;\n};\n\nconst f := fn(p: P, value: u8) {\n    switch value {\n        case PATTERN: {};\n        \
                  case _: {};\n    }\n};\n";
    for pattern in ["p.at", "(p.to)", "(same(p.at))"] {
        let source = source.replace("PATTERN", pattern);
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [("N0037".to_owned(), 11)], "{pattern}: {diagnostics:?}");
    }
}

#[test]
fn an_unknown_name_in_a_pattern_is_reported_once() {
    body_error("    return switch count {\n        case (n): { n + n };\n        case _: { 1 };\n    };\n", "N0008", 2);
    body_error("    return switch count {\n        case (n), 3: { n };\n        case _: { 1 };\n    };\n", "N0008", 2);
}

/// A name in parentheses that is a type or a scope is that one error: it binds nothing, so it shadows nothing, R-380.
#[test]
fn a_type_or_a_scope_in_a_pattern_is_reported_once() {
    for name in ["P", "u8", "meta"] {
        let source = with_meta(&format!(
            "const P := struct {{ x: u64; }};\n\nconst f := fn(value: u64) {{\n    switch value {{\n        \
             case ({name}): {{}};\n        case _: {{}};\n    }}\n}};\n"
        ));
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let expected = vec![("N0017".to_owned(), line_containing(&source, "case ("))];
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected), "{name}: {diagnostics:?}");
    }
}

#[test]
fn a_guard_s_let_matches_what_a_case_does() {
    let source = "scope main;\n\nconst f := fn(value: s32) -> s32 {\n    return switch value {\n        \
                  case _ if let -1 := value: { 1 };\n        case _ if let (-2) := value and let 3 := value: { 2 };\n        \
                  case _: { 3 };\n    };\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// Each variant found by its name among many, the first and last in order of name and of declaration among them.
#[test]
fn a_switch_finds_each_variant_of_a_wide_union() {
    let names: Vec<String> = (0..300).map(|index| format!("v{}", (index * 7) % 300)).collect();
    let variants: String = names.iter().map(|name| format!("    {name}: u32;\n")).collect();
    let arms: String = names.iter().rev().map(|name| format!("        case .{name}(n): {{ n }};\n")).collect();
    let source = |extra: &str| {
        format!(
            "scope main;\n\nconst Wide := union {{\n{variants}}};\n\nconst f := fn(wide: Wide) -> u32 {{\n    \
             return switch wide {{\n{arms}{extra}    }};\n}};\n\nconst g := fn() -> u32 {{\n    return f(.v299(1));\n}};\n"
        )
    };
    for (extra, expected) in
        [("", None), ("        case .v300: { 1 };\n", Some("N0037")), ("        case .a: { 1 };\n", Some("N0037"))]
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

/// The name for the whole is the matched value, of its type, and each of several patterns gives it, R-212, R-276.
#[test]
fn r212_a_name_for_the_whole_is_the_value_its_pattern_matches() {
    body_checks("    return switch count {\n        case low @ 0: low;\n        case _: 1;\n    };\n");
    body_checks(
        "    switch sample {\n        case whole @ .counted(_), whole @ .missing: {\n            let kept: Sample = whole;\n        };\n        \
         case _: {};\n    }\n    return 1;\n",
    );
    body_checks(
        "    return switch sample {\n        case .counted(at @ 3) if at > 2 and let two @ 2 := at - 1: two;\n        \
         case _: 1;\n    };\n",
    );
    let kept = "    switch sample {\n        case whole @ .counted(_), .missing: {};\n        case _: {};\n    }\n    return 1;\n";
    body_error(kept, "N0037", 2);
    let twice =
        "    switch sample {\n        case whole @ .counted(whole): {};\n        case _: {};\n    }\n    return 1;\n";
    body_error(twice, "N0030", 2);
    let wrong =
        "    switch flag {\n        case whole @ true: { return whole; };\n        case _: {};\n    }\n    return 1;\n";
    body_error(wrong, "N0009", 2);
}

const PAYLOADS: &str = "scope main;

const Pair := struct {
    low: u32;
    high: u32;
};

const Sample := union {
    counted: u32;
    pair: Pair;
    pointed: *Pair;
    missing;
};

const first := fn(sample: Sample) -> u32 {
    return switch sample {
        case .counted(count): { count };
        case .pair(pair): { pair.high };
        case .pointed(pointer): { pointer.low };
        case .missing: { 0 };
    };
};
";

const PAYLOAD_MISTYPED: &str = "scope main;

const Sample := union {
    counted: u32;
    flagged: b8;
    missing;
};

const flag := fn(sample: Sample) -> b8 {
    return switch sample {
        case .counted(count): { count };
        case .flagged(flagged): { flagged };
        case .missing: { false };
    };
};
";

const VARIANT_UNKNOWN: &str = "scope main;

const Sample := union {
    counted: u32;
    missing;
};

const first := fn(sample: Sample) -> u32 {
    return switch sample {
        case .counted(count): { count };
        case .absent: { 0 };
        case .missing: { 0 };
    };
};
";

#[test]
fn r211_switch_binds_each_variant_payload_by_its_type() {
    let (code, diagnostics) = check_source(PAYLOADS);
    assert_eq!((code, diagnostics.len()), (0, 0), "each arm binds its variant's payload: {diagnostics:?}");
    let (code, diagnostics) = check_source(PAYLOAD_MISTYPED);
    assert_eq!((code, diagnostics.len()), (1, 1), "a u32 payload is no b8: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(line_of(PAYLOAD_MISTYPED.as_bytes(), ".counted(count)")));
}

#[test]
fn r211_switch_names_only_declared_variants() {
    let (code, diagnostics) = check_source(VARIANT_UNKNOWN);
    assert_eq!((code, diagnostics.len()), (1, 1), "a value is one of its declared variants: {diagnostics:?}");
    assert_eq!(
        primary_line(&diagnostics[0]),
        Some(line_of(VARIANT_UNKNOWN.as_bytes(), ".absent")),
        "the error is at the arm"
    );
}

#[test]
fn r211_payload_is_any_type_and_meta_variant_names_the_current_one() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Shape := union {
    circle: f32;
    box: struct { width: u32; height: u32; };
    pair: (u32, u32);
    maybe: ?u32;
    point;
};

const measure := fn(shape: Shape) -> u32 {
    return switch shape {
        case .circle(_): { 0 };
        case .box(.{ width, height }): { width * height };
        case .pair((first, second)): { first + second };
        case .maybe(.some(count)): { count };
        case .maybe(.none): { 1 };
        case .point: { 2 };
    };
};

const counted := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return .value(count);
};

const or_zero := fn(result: Result(u32, union { empty; })) -> u32 {
    return switch result {
        case .value(count): { count };
        case .error(.empty): { 0 };
    };
};

const main := fn() {
    report(measure(.box(.{ width = 3, height = 4 })) == 12, "an anonymous struct payload");
    report(measure(.pair((5, 6))) == 11, "a tuple payload");
    report(measure(.maybe(.some(7))) == 7, "an optional payload");
    report(measure(.maybe(.none)) == 1, "an optional payload's none");
    report(measure(.point) == 2, "a variant without payload");
    let shape: Shape = .circle(2.0);
    report(meta.variant(shape) == .circle, "meta.variant is the current variant");
    report(meta.variant(Shape.point) == meta.Variant(Shape).point, "meta.Variant names the variants");
    report(meta.values(meta.Variant(Shape)).count == 5, "meta.Variant is a closed enum of every variant");
    report(meta.values(meta.Variant(Shape))[1] == .box, "in declaration order");
    report(or_zero(counted(4)) == 4 and or_zero(counted(0)) == 0, "a Result is read by pattern");
    report(meta.variant(counted(0)) == .error, "a Result is an ordinary union");
};
"#;
    algebraic_reports(
        "r211_payloads",
        source,
        &[
            "an anonymous struct payload",
            "a tuple payload",
            "an optional payload",
            "an optional payload's none",
            "a variant without payload",
            "meta.variant is the current variant",
            "meta.Variant names the variants",
            "meta.Variant is a closed enum of every variant",
            "in declaration order",
            "a Result is read by pattern",
            "a Result is an ordinary union",
        ],
    );
}

/// `source` with every edit `diagnostic` offers applied, by its byte range.
fn edits_applied(source: &str, diagnostic: &serde_json::Value) -> String {
    let mut edits: Vec<(usize, usize, String)> = diagnostic["edits"]
        .as_array()
        .expect("a diagnostic carries its edits")
        .iter()
        .map(|edit| {
            let offset = |field: &str| {
                usize::try_from(edit["span"][field].as_u64().expect("an edit's span has its byte range"))
                    .expect("an offset fits")
            };
            let text = edit["text"].as_str().expect("an edit has its text").to_owned();
            (offset("byte_start"), offset("byte_end"), text)
        })
        .collect();
    assert!(!edits.is_empty(), "the diagnostic offers its fix as an edit: {diagnostic}");
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut fixed = source.to_owned();
    for (start, end, text) in edits {
        fixed.replace_range(start..end, &text);
    }
    fixed
}

/// A name of a constant is matched by value wherever it stands, R-212, whether its declaration holds the value or the
/// interpreter gives it, and never shadows the constant.
#[test]
fn a_constant_of_a_truth_an_integer_or_a_text_is_matched_by_value() {
    let source = "scope main;
const io := scope \"std/io\";
const GT: b8 = true;
const LT := false;
const FOLD: b8 = 1 < 2;
const yes := fn() -> b8 { return true; };
const CALL: b8 = yes();
const CALLED := yes();
const three := fn() -> u32 { return 3; };
const N: u32 = three();
const M := three();
const ONE: b1 = true;
const f := fn(x: b8) -> u32 { return switch x { case GT: 1; case LT: 2; }; };
const g := fn(x: b8) -> u32 { return switch x { case CALL: 1; case _: 2; }; };
const h := fn(x: b8) -> u32 { return switch x { case CALLED: 1; case false: 2; }; };
const i := fn(x: u32) -> u32 { return switch x { case N: 1; case _: 2; }; };
const j := fn(x: (b8, u32)) -> u32 { return switch x { case (GT, M): 1; case (LT, _): 2; case _: 3; }; };
const k := fn(x: b1) -> u32 { return switch x { case ONE: 1; case _: 2; }; };
const l := fn(x: *b8) -> u32 { return switch x { case FOLD: 1; case _: 2; }; };
const o := fn(x: ?b8) -> u32 { return switch x { case .some(GT): 1; case _: 2; }; };
const main := fn() { if f(true) + f(false) + g(true) + h(false) + i(3) + j((true, 3)) + j((false, 9)) + o(true) == 11 { io.println(\"eleven\"); } };
";
    let run = program_run("constants_as_patterns", source);
    assert_eq!((run.code, run.stdout.as_str()), (0, "eleven\n"), "{}", run.stderr);
    for (scrutinee, arms, code, part) in [
        ("b8", "case ON: {}; case true: {}; case false: {};", "N0036", "take every value it matches"),
        ("b8", "case ON: {};", "N0035", "takes `false`"),
        ("b8", "case NARROW: {}; case _: {};", "N0009", "expected `b8`, found `b1`"),
        ("b8", "case TEXT: {}; case _: {};", "N0009", "expected `b8`, found `String`"),
        ("u32", "case ON: {}; case _: {};", "N0009", "expected `u32`, found `b8`"),
        ("u32", "case BYTE: {}; case _: {};", "N0009", "expected `u32`, found `u8`"),
    ] {
        let source = format!(
            "scope main;\n\nconst ON: b8 = true;\nconst NARROW: b1 = true;\nconst TEXT := \"a\";\n\
             const nine := fn() -> u8 {{ return 9; }};\nconst BYTE := nine();\n\
             const f := fn(value: {scrutinee}) {{ switch value {{ {arms} }} }};\n"
        );
        let (_, found) = check_text(&source);
        let message = found[0]["message"].as_str().unwrap_or_default();
        assert_eq!((found.len(), found[0]["code"].as_str()), (1, Some(code)), "{scrutinee}, {arms}: {found:?}");
        assert!(message.contains(part), "{scrutinee}, {arms}: {message}");
    }
    // A text inside another pattern waits for P6, as its literal does.
    let source = "scope main;\n\nconst A := \"a\";\nconst f := fn(value: (String, u32)) {\n    \
                  switch value { case (A, 1): {}; case _: {}; }\n};\n";
    let found = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(found, (2, "nya check: not supported yet: P6\n".to_owned()));
}

/// A bare name without a guard takes every value as `_` does, R-046, over each type that has more than a pattern names.
#[test]
fn a_bare_name_ends_a_switch() {
    let source = "scope main;
const io := scope \"std/io\";
const Level := enum open u8 { low = 1; high = 9; };
const f := fn(n: u32) -> u32 { return switch n { case 0: 1; case other: other + 1; }; };
const e := fn(n: Level) -> u32 { return switch n { case .low: 1; case other: if other == .high { 2 } else { 3 }; }; };
const p := fn(n: *u32) -> u32 { return switch n { case 0: 1; case other: other + 2; }; };
const s := fn(n: String) -> u32 { return switch n { case \"a\": 1; case other: 2; }; };
const d := fn(n: f32) -> f32 { return switch n { case x if x == 1.0: 3.0; case other: other; }; };
const t := fn(n: b8) -> u32 { return switch n { case true: 1; case other: 2; }; };
const main := fn() {
    let v: u32 = 5;
    if f(0) + f(5) == 7 { io.println(\"number\"); }
    if e(.low) + e(.high) == 3 { io.println(\"enum\"); }
    if p(&v) == 7 { io.println(\"pointer\"); }
    if s(\"a\") + s(\"b\") == 3 { io.println(\"string\"); }
    if d(2.0) == 2.0 { io.println(\"float\"); }
    if t(false) == 2 { io.println(\"truth\"); }
};
";
    let run = program_run("bare_name_arms", source);
    let expected = "number\nenum\npointer\nstring\nfloat\ntruth\n";
    assert_eq!((run.code, run.stdout.as_str()), (0, expected), "{}", run.stderr);
    for (arms, code) in [
        ("case 0: {}; case other if other > 3: {};", "N0035"),
        ("case 0: {}; case other: {}; case _: {};", "N0036"),
        ("case other: {}; case 0: {};", "N0036"),
        ("case f: {}; case _: {};", "N0030"),
    ] {
        let source = format!("scope main;\n\nconst f := fn(value: u32) {{ switch value {{ {arms} }} }};\n");
        let (_, found) = check_text(&source);
        assert_eq!(codes_and_lines(&found), [(code.to_owned(), 3)], "{arms}: {found:?}");
    }
}

const CONSTANT_PATTERNS: &str = r#"scope main;

const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Point := struct {
    x: s32;
    y: s32;
};

const LIMIT: u8 = 9;
const ENABLED: b8 = true;
const QUIT_KEY: char = 'q';
const HOME: Direction = .north;
const QUIT := "quit";
const ORIGIN := Point.{ x = 0, y = 0 };

const count_kind := fn(count: u8) -> u8 {
    return switch count {
        case 0: { 0 };
        case LIMIT: { 2 };
        case _: { 1 };
    };
};

const flag_kind := fn(flag: b8) -> u8 {
    return switch flag {
        case ENABLED: { 1 };
        case false: { 0 };
    };
};

const key_kind := fn(key: char) -> u8 {
    return switch key {
        case QUIT_KEY: { 1 };
        case 'h': { 2 };
        case _: { 0 };
    };
};

const direction_kind := fn(direction: Direction) -> u8 {
    return switch direction {
        case HOME: { 1 };
        case .east, .south, .west: { 0 };
    };
};

const word_kind := fn(word: String) -> u8 {
    return switch word {
        case QUIT: { 1 };
        case "help": { 2 };
        case _: { 0 };
    };
};
"#;

const ORIGIN_SWITCH: &str = "
const at_origin := fn(point: Point) -> b8 {
    return switch point {
        case ORIGIN: { true };
        case _: { false };
    };
};
";

#[test]
fn r212_constant_patterns_match_by_value_and_any_other_constant_offers_a_guard() {
    assert_program_checks(CONSTANT_PATTERNS, "constants of an integer, b8, char, enum and String type as patterns");
    let by_value = variant(CONSTANT_PATTERNS, "case .east, .south, .west: { 0 };", "case .east, .south: { 0 };");
    program_one_error_at(&by_value, "switch direction", "HOME matches .north alone, so .west is missing");
    let struct_constant = format!("{CONSTANT_PATTERNS}{ORIGIN_SWITCH}");
    let diagnostic = program_one_error_at(&struct_constant, "case ORIGIN", "a struct constant as a pattern");
    assert_program_checks(&edits_applied(&struct_constant, &diagnostic), "the offered guard");
}

const RANGE_PATTERNS: &str = r#"scope main;

const LIMIT: u8 = 9;

const grade := fn(score: u8) -> u8 {
    return switch score {
        case 0: { 0 };
        case 1..5: { 1 };
        case 5..=LIMIT: { 2 };
        case _: { 3 };
    };
};

const letter := fn(character: char) -> u8 {
    return switch character {
        case 'a'..='z': { 1 };
        case 'A'..'[': { 2 };
        case _: { 0 };
    };
};

const sign := fn(ratio: f32) -> u8 {
    return switch ratio {
        case negative if negative < 0.0: { 1 };
        case _: { 0 };
    };
};

const Span := struct(T: type) {
    start: T;
    end: T;
};

const (_ in _) := fn(value: $T, span: *Span(T)) -> b8
{
    return value >= span.start and value < span.end;
};

const within := fn(score: u32, span: *Span(u32)) -> u8 {
    return switch score {
        case inside if inside in span: { 1 };
        case _: { 0 };
    };
};

const FIRST := "a";
const LAST := "m";

const word_rank := fn(word: String) -> u8 {
    return switch word {
        case early if early == FIRST: { 1 };
        case late if late == LAST: { 2 };
        case _: { 0 };
    };
};
"#;

const FLOAT_GUARD: &str = "        case negative if negative < 0.0: { 1 };";

#[test]
fn r212_ranges_match_integer_and_character_constants_and_no_float_is_a_pattern() {
    assert_program_checks(
        RANGE_PATTERNS,
        "a..b and a..=b over integer and character constants, a float and a library type through a guard",
    );
    let literal = variant(RANGE_PATTERNS, FLOAT_GUARD, "        case 0.0: { 1 };");
    program_one_error_at(&literal, "case 0.0", "a float literal as a pattern");
    let constant = variant(
        &variant(RANGE_PATTERNS, FLOAT_GUARD, "        case HALF: { 1 };"),
        "const LIMIT: u8 = 9;\n",
        "const LIMIT: u8 = 9;\nconst HALF: f32 = 0.5;\n",
    );
    program_one_error_at(&constant, "case HALF", "a float constant as a pattern");
    let range = variant(RANGE_PATTERNS, FLOAT_GUARD, "        case 0.0..1.0: { 1 };");
    program_one_error_at(&range, "case 0.0..1.0", "a float range as a pattern");
    let bound = format!(
        "{RANGE_PATTERNS}\nconst below := fn(score: u8, bound: u8) -> u8 {{\n    return switch score {{\n        case 0..bound: {{ 1 }};\n        case _: {{ 0 }};\n    }};\n}};\n"
    );
    program_one_error_at(&bound, "case 0..bound", "a range pattern over a bound that is no constant");
    let library = variant(RANGE_PATTERNS, "case early if early == FIRST: { 1 };", "case FIRST..LAST: { 1 };");
    program_one_error_at(
        &library,
        "case FIRST..LAST",
        "a String, a library type, matched by a range pattern of its constants",
    );
}

const RANGE_ENDS: &str = r#"scope main;

const ends := fn(score: u8, letter: char) {
    switch score {
        case 1..5: { };
        case 5: { };
        case _: { };
    }
    switch letter {
        case 'a'..'e': { };
        case 'e': { };
        case _: { };
    }
};
"#;

#[test]
fn r212_a_range_excludes_its_end_and_an_inclusive_range_holds_it() {
    assert_program_checks(RANGE_ENDS, "5 after 1..5 and 'e' after 'a'..'e', each end left to the next arm");
    let integer = variant(RANGE_ENDS, "case 1..5: { };", "case 1..=5: { };");
    program_one_error_at(&integer, "case 5: { };", "5 after 1..=5, which already holds it");
    let character = variant(RANGE_ENDS, "case 'a'..'e': { };", "case 'a'..='e': { };");
    program_one_error_at(&character, "case 'e': { };", "'e' after 'a'..='e', which already holds it");
}

#[test]
fn r212_a_slice_is_never_taken_apart_by_a_pattern() {
    let sliced = format!(
        "{RANGE_PATTERNS}\nconst head := fn(values: Slice(*u32)) -> u32 {{\n    return switch values {{\n        case [first, ..]: {{ first }};\n        case _: {{ 0 }};\n    }};\n}};\n"
    );
    program_one_error_at(&sliced, "case [first, ..]", "a slice-shaped pattern over a Slice(*u32)");
}

const SHAPE_PATTERNS: &str = r#"scope main;

const .{ println as say } := scope "std/io";

const Circle := struct {
    radius: f32;
};

const Shape := union {
    circle: Circle;
    rectangle: struct { width: f32; height: f32; };
    point;
};

const Point := struct {
    x: s32;
    y: s32;
};

const extent := fn(shape: Shape) -> f32 {
    return switch shape {
        case .circle(.{ radius }): { radius };
        case .rectangle(.{ width, .. }): { width };
        case .point: { 0.0 };
    };
};

const has_area := fn(shape: Shape) -> b8 {
    return switch shape {
        case .circle, .rectangle(_): { true };
        case .point: { false };
    };
};

const column := fn(point: Point) -> s32 {
    return switch point {
        case .{ x = 0, y }: { y };
        case .{ x as across, .. }: { across };
    };
};

const bounds := fn() -> (u32, u32) {
    return (1, 9);
};

const span := fn() -> u32 {
    let (low, high) := bounds();
    return high - low;
};

const greet := fn() {
    say("hello");
};
"#;

#[test]
fn r212_variant_struct_scope_and_tuple_patterns_bind_names() {
    assert_program_checks(SHAPE_PATTERNS, ".variant, .variant(pattern), .{ } over a struct and a scope, and (a, b)");
    let unnamed = variant(SHAPE_PATTERNS, "case .{ x as across, .. }", "case .{ x as across }");
    program_one_error_at(&unnamed, "case .{ x as across }", "a struct pattern without `..` names every field");
    let rest = variant(SHAPE_PATTERNS, "const .{ println as say } :=", "const .{ println as say, .. } :=");
    program_one_error_at(&rest, "println as say, ..", "a scope pattern takes no `..`");
    let payload = variant(SHAPE_PATTERNS, "case .circle(.{ radius }): { radius };", "case .circle(whole): { whole };");
    program_one_error_at(
        &payload,
        "case .circle(whole)",
        "a payload binds with the payload's type, Circle and not f32",
    );
    let tuple = variant(SHAPE_PATTERNS, "let (low, high) := bounds();", "let (low, high, extra) := bounds();");
    program_one_error_at(&tuple, "let (low, high, extra)", "a tuple pattern of three over a pair");
    let field = format!(
        "{SHAPE_PATTERNS}\nconst circle_read := fn(shape: Shape) -> Circle {{\n    return shape.circle;\n}};\n"
    );
    program_one_error_at(&field, "shape.circle;", "reading a union field by name does not exist");
}

const ALTERNATIVE_PATTERNS: &str = r#"scope main;

const Reading := union {
    celsius: s32;
    kelvin: s32;
    label: String;
};

const Slot := union {
    shared: *u32;
    owned: *mut u32;
};

const degrees := fn(reading: Reading) -> s32 {
    return switch reading {
        case .celsius(amount), .kelvin(amount): { amount };
        case .label(_): { 0 };
    };
};

const slot_read := fn(slot: Slot) -> u32 {
    return switch slot {
        case .shared(target): { target };
        case .owned(target): { target };
    };
};
"#;

#[test]
fn r212_alternatives_bind_only_names_both_bind_each_of_one_type_and_mutability() {
    assert_program_checks(ALTERNATIVE_PATTERNS, "case p1, p2 binding one name of one type in both");
    let one_side = variant(ALTERNATIVE_PATTERNS, ".kelvin(amount): { amount }", ".kelvin(_): { amount }");
    program_one_error_at(&one_side, ".kelvin(_): { amount }", "a name only one alternative binds");
    let types = variant(
        ALTERNATIVE_PATTERNS,
        "        case .celsius(amount), .kelvin(amount): { amount };\n        case .label(_): { 0 };",
        "        case .celsius(amount), .label(amount): { 0 };\n        case .kelvin(_): { 0 };",
    );
    let diagnostic = program_one_error_at(&types, ".label(amount)", "a name bound as an s32 and as a String");
    for binding in [".celsius(amount)", ".label(amount)"] {
        let offset = types.find(binding).expect("the alternative stands") + binding.len() - "amount)".len();
        assert_names(&diagnostic, offset, "the error names both bindings");
    }
    let mutability = variant(
        ALTERNATIVE_PATTERNS,
        "        case .shared(target): { target };\n        case .owned(target): { target };",
        "        case .shared(target), .owned(target): { target };",
    );
    let diagnostic = program_one_error_at(&mutability, ".owned(target)", "a name bound as a *u32 and as a *mut u32");
    for binding in [".shared(target)", ".owned(target)"] {
        let offset = mutability.find(binding).expect("the alternative stands") + binding.len() - "target)".len();
        assert_names(&diagnostic, offset, "the error names both bindings");
    }
}

const SLOT_BUMP: &str = "
const slot_bump := fn(slot: Slot) {
    switch &slot {
        case .owned(target): { *target += 1; };
        case _: { };
    }
};
";

#[test]
fn r212_a_pointer_payload_binds_as_itself_through_a_pointer_never_as_a_pointer_to_a_pointer() {
    let bump = format!("{ALTERNATIVE_PATTERNS}{SLOT_BUMP}");
    assert_program_checks(&bump, "a write through a *mut u32 payload bound through a read-only *Slot");
    let shared = variant(&bump, "case .owned(target): { *target += 1; };", "case .shared(target): { *target += 1; };");
    program_one_error_at(&shared, "*target += 1;", "a write through a *u32 payload");
}

#[test]
fn r212_a_guard_is_ignored_by_the_coverage_check() {
    let guarded = "scope main;

const size := fn(found: ?u32) -> u32 {
    return switch found {
        case .some(count) if count > 3: { count };
        case .some(_): { 3 };
        case .none: { 0 };
    };
};
";
    assert_program_checks(guarded, "a guarded arm and an unguarded one over .some");
    let only_guarded = variant(guarded, "        case .some(_): { 3 };\n", "");
    program_one_error_at(&only_guarded, "switch found", ".some covered only under a guard");
}

const PATTERN_SITES: &str = r#"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const Cursor := struct {
    remaining: u32;
};

const find := fn(key: u32) -> ?u32 {
    if key == 0 {
        return .none;
    }
    return key;
};

const cursor_next := fn(cursor: *mut Cursor) -> ?u32 {
    if cursor.remaining == 0 {
        return .none;
    }
    cursor.remaining -= 1;
    return cursor.remaining;
};

const digit_value := fn(byte: u8) -> ?u32 {
    if byte < 48 or byte > 57 {
        return .none;
    }
    return u32.(byte - 48);
};

const found_or_two := fn(key: u32) -> u32 {
    let mut result: u32 = 1;
    if let .some(found) := find(key) {
        result = found;
    } else {
        result = 2;
    }
    return result;
};

const drained := fn(start: u32) -> u32 {
    let mut cursor: Cursor = .{ remaining = start };
    let mut sum: u32 = 0;
    while let .some(step) := cursor_next(&mut cursor) limit iterations 100 {
        sum += step;
    }
    return sum;
};

const spread := fn(points: Slice(*Point)) -> s32 {
    let mut sum: s32 = 0;
    for .{ x, y } in points {
        sum += x;
        sum -= y;
    }
    return sum;
};

const first_digit := fn(text: String) -> u32 {
    for byte in text.bytes() {
        let .some(digit) := digit_value(byte) else {
            continue;
        };
        return digit;
    }
    return 0;
};

const present := fn(key: u32) -> b8 {
    return find(key) is .some(_);
};
"#;

#[test]
fn r212_patterns_stand_in_if_let_while_let_for_let_else_and_is() {
    assert_program_checks(PATTERN_SITES, "patterns in if let, while let, for, let ... else and is");
    let refutable = format!(
        "{PATTERN_SITES}\nconst strict := fn(key: u32) -> u32 {{\n    let .some(exact) := find(key);\n    return exact;\n}};\n"
    );
    program_one_error_at(&refutable, "let .some(exact)", "a pattern that can fail in a plain let");
    let open_else = format!(
        "{PATTERN_SITES}\nconst loose := fn(key: u32) -> u32 {{\n    let .some(near) := find(key) else {{ }};\n    return near;\n}};\n"
    );
    program_one_error_at(&open_else, "let .some(near)", "a let ... else whose else does not end its path");
    let parenthesized = format!(
        "{PATTERN_SITES}\nconst settled := fn(flag: b8) -> u32 {{\n    let .some(count) := (switch flag {{\n        case true: {{ find(1) }};\n        case false: {{ find(0) }};\n    }}) else {{\n        return 0;\n    }};\n    return count;\n}};\n"
    );
    assert_program_checks(&parenthesized, "a let ... else value ending in `}` inside parentheses");
    let bare = variant(&variant(&parenthesized, ":= (switch flag", ":= switch flag"), "    }) else {", "    } else {");
    one_error_within(&bare, "const settled", "\n};\n", "a let ... else value ending in `}` outside parentheses");
    let test = format!(
        "{PATTERN_SITES}\nconst tested := fn(key: u32) -> u32 {{\n    if find(key) is .some(bound) {{ return bound; }}\n    return 0;\n}};\n"
    );
    program_one_error_at(&test, "is .some(bound)", "`is` binds nothing");
}

const POINTER_PATTERNS: &str = r#"scope main;

const Circle := struct {
    radius: f32;
};

const Shape := union {
    circle: Circle;
    point;
};

const Expr := union {
    number: f64;
    negate: *Expr;
    add: struct { left: *Expr; right: *Expr; };
};

const grow := fn(shape: *mut Shape) {
    switch shape {
        case .circle(circle): { circle.radius *= 2.0; };
        case _: {};
    }
};

const evaluate := fn(expr: *Expr) -> f64
limit depth 64
{
    return switch expr {
        case .number(number): { number };
        case .negate(inner): { 0.0 - evaluate(inner) };
        case .add(.{ left = .number(first), right = .number(second) }): { first + second };
        case .add(.{ left, right }): { evaluate(left) + evaluate(right) };
    };
};
"#;

#[test]
fn r212_matching_through_a_pointer_binds_pointers_of_its_mutability_and_looks_through_payload_pointers() {
    assert_program_checks(POINTER_PATTERNS, "a write through a *mut binding, nested patterns through *Expr payloads");
    let read_only = variant(POINTER_PATTERNS, "fn(shape: *mut Shape)", "fn(shape: *Shape)");
    program_one_error_at(&read_only, "circle.radius *= 2.0", "matching through a *Shape binds a *Circle");
}
