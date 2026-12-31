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
        (
            "@niche(97) const Slot := distinct u8;\n\nconst BAD: Slot = 'a';",
            "97 is the `@niche` of `Slot` and no value of it",
        ),
        ("@niche(0) @niche(1) const Slot := distinct u8;", "a type has one `@niche`, and this is a second"),
    ] {
        assert_eq!(declarations_run(declarations), (1, vec![expected.to_owned()]), "{declarations}");
    }
}

/// The types and functions the statements below use.
const HOLDERS: &str = "@niche(0) const Slot := distinct u8;\n@niche(0) const Key := struct { index: u32; generation: u32; };\n\
    const Holder := struct { key: Key; };\nconst ZERO := 0;\nconst taken := fn(slot: Slot) {};\n\
    const stop := fn() -> noreturn { loop limit none {} };\n";

fn statement_run(statement: &str) -> (u8, Vec<String>) {
    declarations_run(&format!(
        "{HOLDERS}const f := fn(slot: Slot, count: u32, held: *mut Key) {{\n    {statement}\n}};"
    ))
}

/// R-330: a literal is refused wherever it takes the type, or gives the field that holds the niche its value.
#[test]
fn the_niche_as_a_literal_is_refused_wherever_it_takes_the_type() {
    let of_slot = "0 is the `@niche` of `Slot` and no value of it";
    let of_key = "0 is the `@niche` of `Key` and no value of it";
    for (statement, expected) in [
        ("let a: Slot = 0;", of_slot),
        ("let a: Slot = ZERO;", of_slot),
        ("let a: Slot = 1 - 1;", of_slot),
        ("let a: Slot = '\\0';", of_slot),
        ("let a := Slot.(0);", of_slot),
        ("let a: ?Slot = .some(0);", of_slot),
        ("let a := Slot[2].{ 1, 0 };", of_slot),
        ("let mut a: Slot = 1; a = 0;", of_slot),
        ("taken(0);", of_slot),
        ("let a := Key.{ index = 0, generation = 1 };", of_key),
        ("let a := Key.{ index = ZERO, generation = 1 };", of_key),
        ("let mut key := Key.{ index = 1, generation = 1 }; key.index = 0;", of_key),
        ("held.index = 0;", of_key),
        ("let mut holder := Holder.{ key = .{ index = 1, generation = 1 } }; holder.key.index = 1 - 1;", of_key),
    ] {
        assert_eq!(statement_run(statement), (1, vec![expected.to_owned()]), "{statement}");
    }
    for (declaration, expected) in [
        ("const given := fn() -> Slot { return 0; };", of_slot),
        ("const Row := struct { slot: Slot = 0; };", of_slot),
        (
            "@niche(0) const Id := struct { index: u32 = 0; };\nconst f := fn() { let id: Id = .{}; };",
            "0 is the `@niche` of `Id` and no value of it",
        ),
    ] {
        assert_eq!(
            declarations_run(&format!("{HOLDERS}{declaration}")),
            (1, vec![expected.to_owned()]),
            "{declaration}"
        );
    }
}

#[test]
fn what_is_no_niche_is_written_as_before() {
    for statement in [
        "let a: Slot = 1; let b: ?Slot = .some(255);",
        "let mut key := Key.{ index = 1, generation = 0 }; key.generation = 0; key.index = count; key.index -= 1;",
        "held.index = count; held.generation = 0;",
        "held.index = stop();",
        "let key := Key.{ index = stop(), generation = 0 };",
    ] {
        assert_eq!(statement_run(statement), (0, Vec::new()), "{statement}");
    }
}
