//! The capture list of a block, R-066: which locals the block sees, which it writes and what is wrong with a list.

use frontend::diagnostic::Code;

use super::calls::checked;

/// Checks a statement at line 11 of a body with a parameter, a `let`, a `let mut` and constants around it.
fn statement_checked(statement: &str) -> Vec<(String, u64)> {
    let source = format!(
        "scope main;

const bound: u32 = 9;

const Pair := struct {{ left: u32; }};

const double := fn(value: u32) -> u32 {{ return value * 2; }};

const f := fn(count: u32, pair: Pair, writing: *mut Pair) -> u32 {{
    let step: u32 = 2; let mut total: u32 = 0; const local_bound: u32 = 5; let function := double;
    {statement}
    return total + step;
}};
"
    );
    checked(&source)
}

#[test]
fn a_capture_block_sees_its_list_and_constants() {
    for statement in [
        "[count, mut total] { total = count + bound + local_bound; }",
        "[] { let own: u32 = bound; double(own); }",
        "[total] { let read: u32 = total; }",
        "[pair, function] { function(pair.left); }",
        "[writing] { writing.left = 1; }",
        "[mut total] { [mut total] { total = 1; } [total] { let read: u32 = total; } }",
        "[count] { let mut inner: u32 = count; { inner = 3; } [mut inner] { inner = 4; } }",
        // What the block does not see it does not shadow, R-210.
        "[] { let mut total: u32 = 1; total = 2; let step: u32 = 3; }",
        "[] { const step: u32 = 3; let read: u32 = step; }",
        "{ total = count; }",
        "let summed: u32 = [count, step] { count + step };",
        "total = [count] { double(count) };",
        "[count] { return count; }",
        "defer [mut total] { total = 1; }",
    ] {
        assert_eq!(statement_checked(statement), [], "{statement}");
    }
    assert_eq!(statement_checked("[count] { } total = count + step;"), [], "the names around it are back after it");
}

/// Each mistake is one error, at its line.
#[test]
fn a_capture_block_that_reaches_past_its_list_is_one_error() {
    for (statement, code) in [
        ("[count] { let read: u32 = step; }", Code::NameUnknown),
        ("[count] { total = count; }", Code::NameUnknown),
        ("[] { let read: u32 = pair.left; }", Code::NameUnknown),
        ("[] { function(bound); }", Code::NameUnknown),
        ("[count] { [step] { let read: u32 = step; } }", Code::NameUnknown),
        ("[total] { total = 1; }", Code::PlaceInvalid),
        ("[total] { let pointer := &mut total; }", Code::PlaceInvalid),
        ("[total] { [mut total] { total = 1; } }", Code::PlaceInvalid),
        ("[mut step] { step = 1; }", Code::PlaceInvalid),
        ("[mut count] { count = 1; }", Code::PlaceInvalid),
        ("[missing] { let read: u32 = missing; }", Code::NameUnknown),
        ("[bound] { let read: u32 = 1; }", Code::NameUnknown),
        ("[count, count] { let read: u32 = count; }", Code::NameTaken),
        ("[mut total] { let total: u32 = 1; }", Code::NameTaken),
        ("let read: u32 = [count] { double(count); };", Code::BlockValueInvalid),
    ] {
        assert_eq!(statement_checked(statement), [(code.to_string(), 11)], "{statement}");
    }
}
