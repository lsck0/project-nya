//! `switch`: what its arms give its place, its patterns, what they bind and its guards.

use harness::sim::Seed;

use super::super::check::{
    check_error_text, check_run, codes_and_lines, line_containing, platform_with_std, with_meta,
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
