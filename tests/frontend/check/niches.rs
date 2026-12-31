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
    for declarations in [
        "@niche(256) const Slot := distinct u8;",
        "@niche(0) const Ratio := distinct f32;",
        "@niche(0) const Named := struct { name: String; };",
        "@niche(3) const Slot := distinct u8;\n\nconst BAD: Slot = 3;",
    ] {
        let (code, messages) = declarations_run(declarations);
        assert_eq!((code, messages.len()), (1, 1), "{declarations}: {messages:?}");
    }
}
