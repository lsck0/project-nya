//! Operator declarations and their precedence groups.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};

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
