//! Operator declarations and their precedence groups.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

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
    for (value, symbol, edits) in [("!ready", "!", 1), ("~ready", "~", 0), ("!ready and ready", "!", 1)] {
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
