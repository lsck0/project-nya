//! Names in a body: a block's names end with it, and the innermost of one name is found.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

#[test]
fn a_block_s_names_end_with_it() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    { let inner := value; }\n    return inner;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0008".to_owned(), 5)], "`inner` is the block's alone");
}

#[test]
fn a_mutable_local_is_read_as_its_type() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    let mut next: u8 = value + 1;\n    return next;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// The names item's errors, R-210, until it lands: none of these programs passes as if it were right.
#[test]
fn what_r210_refuses_of_a_let_never_checks_clean() {
    let platform = platform_with_std(Seed(0));
    let refused = [
        ("untyped", "    let mut frames := 0;\n"),
        ("untyped negated", "    let mut frames := -1;\n"),
        ("untyped constant", "    let mut frames := LIMIT;\n"),
        ("folded literals", "    let mut frames := 2 + 3;\n"),
        ("folded constant", "    let mut frames := LIMIT + 1;\n"),
        ("folded in parentheses", "    let mut frames := (2 + (LIMIT * 3)) + 1;\n"),
        ("over a `let mut`", "    let mut total: u8 = 1;\n    { let total: u8 = 2; }\n"),
        ("twice in one block", "    let total: u8 = 1;\n    let total: u8 = 2;\n"),
        ("twice in an inner block", "    { let total: u8 = 1; { } let total: u8 = 2; }\n"),
        ("over a parameter in its block", "    let value: u8 = 1;\n"),
        ("over a constant", "    let LIMIT: u8 = 1;\n"),
    ];
    for (what, body) in refused {
        let source = format!("scope main;\n\nconst LIMIT := 5;\n\nconst f := fn(value: u8) {{\n{body}}};\n");
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P1a\n"), "{what}");
    }
    let parameters = [
        ("a parameter over a constant", "LIMIT: u8", "LIMIT"),
        ("a parameter over the function itself", "f: u8", "f"),
        ("one name for two parameters", "a: u8, a: u8", "a"),
    ];
    for (what, parameters, value) in parameters {
        let source = format!(
            "scope main;\n\nconst LIMIT := 5;\n\nconst f := fn({parameters}) -> u8 {{\n    return {value};\n}};\n"
        );
        let (code, errors) = check_error_text(&platform, source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P1a\n"), "{what}");
    }
}

#[test]
fn a_mutable_local_of_a_typed_expression_states_no_type() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    let mut next := (value + 1) + 2;\n    \
        return next;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-210: {diagnostics:?}");
}

#[test]
fn an_inner_let_shadows_a_parameter_and_a_read_only_local() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    let base: u8 = 1;\n    \
        { let value: u8 = 2; { let base: u8 = 3; } let base: u8 = value; }\n    return value + base;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-210: {diagnostics:?}");
}
