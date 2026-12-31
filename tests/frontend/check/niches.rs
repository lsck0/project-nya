//! `@niche`, R-330: what the mark takes, and which constants a type with one refuses.

use harness::sim::Seed;

use super::super::check::{check_run, platform_with_std};

/// The exit code and the messages of a file with these declarations.
fn declarations_run(declarations: &str) -> (u8, Vec<String>) {
    let source = format!("scope main;\n\n{declarations}\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let messages = diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default().to_owned());
    (code, messages.collect())
}

#[test]
fn an_integer_type_or_a_struct_that_starts_with_one_takes_a_niche() {
    for declarations in [
        "@niche(255) const Slot := distinct u8;\n\nconst FIRST: Slot = 3;",
        "@niche(0) const Handle := struct { index: u32; generation: u32; };",
        "@niche(-1) const Offset := distinct s64;",
    ] {
        assert_eq!(declarations_run(declarations), (0, Vec::new()), "{declarations}");
    }
}

#[test]
fn a_niche_that_no_value_can_hold_is_refused() {
    let unfit_type = "`@niche` marks a distinct integer or a struct whose first field is an integer";
    for (declarations, expected) in [
        ("@niche(256) const Slot := distinct u8;", "the niche 256 is out of the range of `u8`, 0 to 255"),
        ("@niche(0) const Ratio := distinct f32;", unfit_type),
        ("@niche(0) const Named := struct { name: String; };", unfit_type),
        (
            "@niche(3) const Slot := distinct u8;\n\nconst BAD: Slot = 3;",
            "3 is the `@niche` of `Slot` and no value of it",
        ),
    ] {
        assert_eq!(declarations_run(declarations), (1, vec![expected.to_owned()]), "{declarations}");
    }
}
