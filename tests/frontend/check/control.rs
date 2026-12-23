//! Blocks and their ends: which body returns on every path, and which statement ends one.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{STD_PATH, check_error_text, check_run, codes_and_lines, platform_with_std};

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
        let brace = 4 + body.lines().count() as u64;
        assert_eq!(codes_and_lines(&diagnostics), [("N0016".to_owned(), brace)], "at the closing brace: {body}");
    }
}

/// A prelude without the mark a block's type needs is an error at the block, never a function that is not lowered.
#[test]
fn a_block_without_its_language_item_is_one_error() {
    let core_path = Path::new(STD_PATH).join("core.nl");
    for (item, body) in [("noreturn", "{ return 1; }"), ("void", "{ let x := value; } return 1;")] {
        let platform = platform_with_std(Seed(0));
        let core = String::from_utf8(platform.files.read(&core_path).expect("std/core.nl reads")).expect("it is UTF-8");
        let unmarked = core.replacen(&format!("@lang(.{item})\n"), "\n", 1);
        assert_ne!(core, unmarked, "std/core.nl marks `{item}`");
        platform.files.write(&core_path, unmarked.as_bytes()).expect("the simulated file system writes");
        let source = format!("scope main;\n\nconst f := fn(value: u8) -> u8 {{\n    {body}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0014".to_owned(), 4)]), "{item}");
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
