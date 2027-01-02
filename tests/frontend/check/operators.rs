//! Operator declarations and their precedence groups.

use harness::sim::Seed;

use super::super::check::{
    BODY_EXPRESSION_COLUMN, MAIN, assert_project_clean, assert_project_one_error, check_error_text, check_run,
    check_source, checker_codes, codes_and_lines, errors_one_error_at, errors_run_prints, function_source,
    platform_with_std, position, primary_site, primary_span,
};

#[test]
fn non_associative_chain_is_one_error_at_its_second_operator() {
    let platform = platform_with_std(Seed(0));
    let equal = b"scope main;\n\nconst f := fn(a: b8, b: b8, c: b8) -> b8 {\n    return a == b\n        == c;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, equal);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0022".to_owned(), 5)], "`==` is in `.equal`, `.none`");
    let compare = b"scope main;\n\nconst f := fn(a: u32, b: u32, c: u32) -> b8 {\n    return a < b\n        < c;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, compare);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0022".to_owned(), 5)], "`<` is in `.compare`, `.none`");
    let add = b"scope main;\n\nconst f := fn(a: u32, b: u32, c: u32) -> u32 {\n    return a + b + c + 1;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, add);
    assert_eq!((code, diagnostics.len()), (0, 0), "`+` is in `.add`, left by default: {diagnostics:?}");
}

/// What does not fold gives a body no value, so only the chain's own error says why the program is refused.
#[test]
fn a_chain_that_does_not_fold_is_one_error_of_the_program() {
    let platform = platform_with_std(Seed(0));
    for (chain, code) in [
        ("ok or ok and ok", "N0023"),
        ("ok and ok or ok", "N0023"),
        ("bits & bits == 0", "N0023"),
        ("bits <+> bits == 0", "N0015"),
    ] {
        let source = format!(
            "scope main;\n\nconst f := fn(ok: b8, bits: u32) {{\n    if {chain} {{\n        return;\n    }}\n}};\n"
        );
        let (_, exit, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((exit, codes_and_lines(&diagnostics)), (1, vec![(code.to_owned(), 4)]), "`{chain}`");
    }
}

/// An operator `language/core` declares in a later phase reports that phase in every chain, after the errors of its
/// operands: `|>`, R-218, whose step is a call without its first argument, which is no error of it.
#[test]
fn an_operator_of_a_later_phase_reports_it_in_every_chain() {
    let platform = platform_with_std(Seed(0));
    let source = |value: &str| {
        format!(
            "scope main;\n\nconst count := fn(value: u32) -> u32 {{\n    return value;\n}};\n\n\
             const f := fn(size: u32) {{\n    let x := {value};\n}};\n"
        )
    };
    for value in ["size |> count", "size |> count()", "size |> count() == 0"] {
        let (code, errors) = check_error_text(&platform, source(value).as_bytes());
        assert_eq!((code, errors), (2, "nya check: not supported yet: P6\n".to_owned()), "`{value}`");
    }
    for value in ["0..size", "0..size + 1", "0..=3"] {
        let (code, errors) = check_error_text(&platform, source(value).as_bytes());
        assert_eq!((code, errors), (0, String::new()), "`{value}` is a range, R-278");
    }
    for (value, expected) in [
        ("0..missing", "N0008"),
        ("missing |> count()", "N0008"),
        ("size |> missing()", "N0008"),
        ("size |> count(missing)", "N0008"),
        ("size |> count() <+> 1", "N0015"),
    ] {
        let (_, code, diagnostics) = check_run(&platform, source(value).as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(expected.to_owned(), 8)]), "`{value}`");
    }
}

/// A prefix symbol that no scope declares is an error at the symbol, and `!` offers `not`, R-101.
#[test]
fn an_undeclared_prefix_operator_is_an_error() {
    for (value, symbol, edits) in [("!ready", "!", 1), ("%ready", "%", 0), ("!ready and ready", "!", 1)] {
        let source =
            format!("scope main;\n\nconst main := fn() {{\n    let ready := false;\n    if {value} {{}}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0015".to_owned(), 5)]), "{diagnostics:?}");
        assert_eq!(diagnostics[0]["message"], format!("no scope declares a prefix operator `{symbol}`"));
        assert_eq!(diagnostics[0]["edits"].as_array().map_or(0, Vec::len), edits, "{diagnostics:?}");
    }
}

/// One symbol has one group, R-269, so a second mark that names another is an error at it, which names the first.
#[test]
fn a_second_group_on_one_operator_is_an_error_naming_both() {
    let platform = platform_with_std(Seed(0));
    let marked = |second: &str| {
        format!(
            "scope main;\n\n@precedence(.multiply)\n@precedence(.{second})\nconst u32.(_ <+> _) := fn(left: u32, \
             right: u32) -> u32 {{\n    return left;\n}};\n"
        )
    };
    let (_, code, diagnostics) = check_run(&platform, marked("add").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0024".to_owned(), 4)]), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][1]["line"].as_u64(), Some(3), "the first mark is named: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, marked("multiply").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "one group said twice is one group: {diagnostics:?}");
}

const ANGLES_OVER_VALUES: &str = "scope main;

const both := fn(left: b8, right: b8) -> b8 {
    return left;
};

const ordered := fn(a: u32, b: u32, c: u32, d: u32) -> b8 {
    return both(a < b, c > d);
};
";

const ANGLES_OVER_TYPES: &str = "scope main;

const both := fn(left: b8, right: b8) -> b8 {
    return left;
};

const ordered := fn() -> b8 {
    return both(u32 < u64, s32 > s64);
};
";

#[test]
fn r221_angle_brackets_stand_only_in_operators() {
    let (code, diagnostics) = check_source(ANGLES_OVER_VALUES);
    assert_eq!((code, diagnostics.len()), (0, 0), "`a < b, c > d` is two comparisons: {diagnostics:?}");
    let syntax_code = {
        let (_, broken) = check_source(&ANGLES_OVER_TYPES.replace("u32 < u64", "u32 <"));
        checker_codes(&broken).remove(0)
    };
    let comparisons = ["u32 < u64", "s32 > s64"];
    let sources = [
        ANGLES_OVER_TYPES.to_owned(),
        ANGLES_OVER_TYPES.replace(comparisons[0], "true"),
        ANGLES_OVER_TYPES.replace(comparisons[1], "true"),
    ];
    for source in &sources {
        let (code, diagnostics) = check_source(source);
        assert_eq!(code, 1, "over types they stay comparisons, which no type has: {diagnostics:?}");
        assert!(!diagnostics.is_empty(), "the refused comparison is reported");
        let places = comparisons.iter().filter(|comparison| source.contains(**comparison)).map(|comparison| {
            let (line, column) = position(source.as_bytes(), comparison);
            (line, column..column + comparison.len() as u64)
        });
        let places: Vec<(u64, std::ops::Range<u64>)> = places.collect();
        for (diagnostic, error_code) in diagnostics.iter().zip(checker_codes(&diagnostics)) {
            assert_ne!(error_code, syntax_code, "the program parses, no bracket opened: {diagnostic:?}");
            let (line, column, text) = primary_site(diagnostic);
            let end = column + text.len() as u64;
            let within =
                places.iter().any(|(at, columns)| *at == line && columns.contains(&column) && end <= columns.end);
            assert!(within, "each error lies within one comparison: {diagnostic:?}");
        }
    }
}

const R249_MASKS: &str = r"scope main;

const Mask := struct {
    bits: u32;
};

const Mask.(_ & _) := fn(left: Mask, right: Mask) -> Mask {
    return .{ bits = left.bits & right.bits };
};

const Mask.(_ | _) := fn(left: Mask, right: Mask) -> Mask {
    return .{ bits = left.bits | right.bits };
};

const Mask.(_ ^ _) := fn(left: Mask, right: Mask) -> Mask {
    return .{ bits = left.bits ^ right.bits };
};

const Mask.(~_) := fn(mask: Mask) -> Mask {
    return .{ bits = ~mask.bits };
};

const combine := fn(left: Mask, right: Mask) -> Mask {
    let both := left & right;
    let either := left | right;
    let differ := both ^ either;
    let mut flipped := ~differ;
    flipped &= left;
    return flipped | both & right;
};

const built := fn() -> u32 {
    let table: u32[3] = .{ 1, 2, 3 };
    let view: Slice(*u32) = .{ 4, 5, 6 };
    return table[0] + view[2];
};
";

#[test]
fn r249_bitwise_operators_attach_to_a_type_like_the_rest() {
    assert_project_clean(
        &[(MAIN, R249_MASKS)],
        "a type attaching `& | ^ ~` takes them and `&=`, and `Array` and `Slice` build from `.{ }` literals",
    );
    let unattached = "scope main;\n\nconst Bare := struct {\n    bits: u32;\n};\n\nconst merge := fn(left: Bare, right: Bare) -> Bare {\n    return left | right;\n};\n";
    let files = [(MAIN, unattached)];
    assert_project_one_error(&files, MAIN, "left | right", "a type attaching no `|` has none");
}

/// The message a phase's not yet supported construct reports, which a type error never carries.
const NOT_SUPPORTED: &str = "not supported yet";

#[test]
fn r101_boolean_operators_take_b8_only() {
    let platform = platform_with_std(Seed(0));
    let clean = function_source("first: b8, second: b8, third: b8", "b8", "(first and not second) or third");
    let (_, code, diagnostics) = check_run(&platform, clean.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "`and`, `or` and `not` over `b8` check: {diagnostics:?}");
    let wrong: &[(&str, &str)] = &[
        ("count: u32, flag: b8", "count and flag"),
        ("count: u32, flag: b8", "flag and count"),
        ("count: u32, flag: b8", "count or flag"),
        ("count: u32, flag: b8", "flag or count"),
        ("count: u32, flag: b8", "not count"),
        ("count: u64, flag: b8", "flag and count == count and not count"),
    ];
    for (parameters, expression) in wrong {
        let source = function_source(parameters, "b8", expression);
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "`{expression}` is one error: {diagnostics:?}");
        let operand = expression.rfind("count").expect("the expression names `count`") as u64;
        let span = primary_span(&diagnostics[0]);
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64()),
            (Some(4), Some(BODY_EXPRESSION_COLUMN + operand)),
            "the error on `{expression}` is at its operand that is no `b8`: {span}"
        );
        let message = diagnostics[0]["message"].as_str().expect("a message");
        assert!(!message.contains(NOT_SUPPORTED), "`{expression}` is a type error: {message}");
    }
}

#[test]
fn r101_and_or_and_not_are_never_redefined() {
    let platform = platform_with_std(Seed(0));
    let redefined: &[(&str, &str)] = &[
        ("(_ and _)", "fn(left: b8, right: b8) -> b8 {\n    return left;\n}"),
        ("(_ or _)", "fn(left: b8, right: b8) -> b8 {\n    return right;\n}"),
        ("(not _)", "fn(value: b8) -> b8 {\n    return value;\n}"),
        ("(_ and _)", "fn(left: u32, right: u32) -> u32 {\n    return left;\n}"),
        ("(_ or _)", "fn(left: u32, right: u32) -> u32 {\n    return right;\n}"),
        ("(not _)", "fn(value: u32) -> u32 {\n    return value;\n}"),
    ];
    for (name, function) in redefined {
        let source = format!("scope main;\n\nconst {name} := {function};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(
            (code, diagnostics.len()),
            (1, 1),
            "declaring `{name}` as `{function}` is one error: {diagnostics:?}"
        );
        let span = primary_span(&diagnostics[0]);
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64()),
            (Some(3), Some(7)),
            "the error is at the name `{name}` of the declaration: {span}"
        );
        let message = diagnostics[0]["message"].as_str().expect("a message");
        assert!(!message.contains(NOT_SUPPORTED), "declaring `{name}` is refused, not deferred: {message}");
    }
}

const OWN_TYPE_OPERATOR: &str = r#"scope main;

const io := scope "std/io";

const Checked := union(T: type) {
    @implicit fine: T;
    rejected;
};

const type.(~_) := fn(T: type) -> type {
    return Checked(T);
};

const as_shorthand := fn(pointer: *Checked(s32)) -> *(~s32) {
    return pointer;
};

const positive := fn(value: s32) -> ~s32 {
    if value < 0 {
        return .rejected;
    }
    return value;
};

const report := fn(checked: ~s32) {
    switch checked {
        case .fine(value): {
            if value == 4 {
                io.println("fine 4");
            } else {
                io.println("wrong");
            }
        };
        case .rejected: {
            io.println("rejected");
        };
    }
};

const main := fn() {
    let held: Checked(s32) = 4;
    report(as_shorthand(&held));
    report(positive(4));
    report(positive(-3));
};
"#;

const OWN_TYPE_OPERATOR_OTHER: &str = r#"scope main;

const Checked := union(T: type) {
    @implicit fine: T;
    rejected;
};

const type.(~_) := fn(T: type) -> type {
    return Checked(T);
};

const as_shorthand := fn(pointer: *Checked(u64)) -> *(~s32) {
    return pointer;
};
"#;

/// A program writes its own prefix type operator as `language/core` writes `(?_)`: `type.(~_)` returning `Checked(T)`
/// makes `~T` that type itself, wrapped by its `@implicit` variant and read by pattern, and `~s32` is not
/// `Checked(u64)`, R-236.
#[test]
fn r236_a_program_declares_its_own_prefix_type_operator() {
    errors_run_prints("r236_type_operator", OWN_TYPE_OPERATOR, "fine 4\nfine 4\nrejected\n");
    errors_one_error_at(OWN_TYPE_OPERATOR_OTHER, "return pointer;", &[], "`*Checked(u64)` is not `*(~s32)`");
}
