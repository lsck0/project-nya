//! `crates/frontend/src/check/entry.rs`: the `main` a program starts with, R-242. `tests/cli/commands.rs` holds what
//! `nya build` and `nya run` say of one.

use harness::sim::Seed;

use super::super::check::{check_run, platform_with_std};

/// The messages of a file that declares `main` as `written`.
fn main_check(written: &str) -> Vec<String> {
    let source = format!("scope main;\n\nconst main := {written};\n");
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default().to_owned()).collect()
}

/// A `main` that no program starts with is one error in every file that is checked, and one that a later phase starts,
/// or whose type is an error of its own, is none.
#[test]
fn a_main_of_another_type_is_one_error() {
    let wrong = [
        ("fn(count: u32) {}", "`main` takes no parameters and returns nothing, and this one is `fn(u32) -> void`"),
        ("fn() -> u32 { return 1; }", "`main` takes no parameters and returns nothing, and this one is `fn() -> u32`"),
        ("fn(T: type) {}", "`main` takes no parameters, and this one takes some at compile time"),
    ];
    for (written, message) in wrong {
        assert_eq!(main_check(written), [message], "{written}");
    }
    assert_eq!(main_check("fn() {}"), Vec::<String>::new());
    let told = main_check("fn(count: Gone) {}");
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("`Gone`"), "{told:?}");
}
