//! `crates/frontend/src/summary.rs`: what a scope provides. The `:` form alone declares ahead, R-210; a scope's
//! header block of forward declarations, each defined further down with exactly its type, R-256; and the header
//! block, the one place position counts, changing no resolution, R-198.

use crate::build_loop::{message, primary_place, project_check};
use crate::check::edits_apply;
use crate::lines::line_of;

const MAIN_PATH: &str = "/project/main.nl";

/// A header block declaring a type, a member, a constant and the entry ahead, each defined below its first use.
const HEADER: &str = r#"scope main;

const Entity: type;
const Entity.alive: fn(entity: *Entity) -> b8;
const LIMIT: u32;
const main: fn();

const main := fn() {
    let entity: Entity = .{ health = LIMIT };
    let living := Entity.alive(&entity);
};

const Entity := struct {
    health: u32;
};

const Entity.alive := fn(entity: *Entity) -> b8 {
    return entity.health > 0;
};

const LIMIT: u32 = 8;
"#;

/// The lines `HEADER`'s header block takes, the blank line after it included.
const HEADER_BLOCK: &str = "const Entity: type;
const Entity.alive: fn(entity: *Entity) -> b8;
const LIMIT: u32;
const main: fn();

";

fn check_main(source: &str) -> (u8, Vec<serde_json::Value>) {
    project_check(&[("main.nl", source)])
}

/// Checks `source` and returns the line of its one error, which must be in `main.nl`.
fn one_error_line(source: &str, why: &str) -> u64 {
    let (code, diagnostics) = check_main(source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{why}: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{why}: {diagnostics:?}");
    let (file, line) = primary_place(&diagnostics[0]);
    assert_eq!(file, MAIN_PATH, "{why}: {diagnostics:?}");
    line
}

#[test]
fn r210_colon_form_alone_declares_ahead() {
    let (code, diagnostics) = check_main(HEADER);
    assert_eq!((code, diagnostics.len()), (0, 0), "a type, a member, a constant and a function ahead: {diagnostics:?}");
    let restated = HEADER.replace("const LIMIT: u32 = 8;", "const LIMIT: u16 = 8;");
    let line = one_error_line(&restated, "a definition of another type than its declaration is one error");
    assert_eq!(line, line_of(restated.as_bytes(), "const LIMIT: u16"), "the error is at the definition");
}

#[test]
fn r256_forward_declaration_without_its_definition_is_an_error_naming_it() {
    let undefined = HEADER.replace("const LIMIT: u32 = 8;\n", "").replace("health = LIMIT", "health = 8");
    let line = one_error_line(&undefined, "a forward declaration nothing defines is one error");
    assert_eq!(line, line_of(undefined.as_bytes(), "const LIMIT: u32;"), "the error is at the forward declaration");
    let (_, diagnostics) = check_main(&undefined);
    assert!(message(&diagnostics[0]).contains("LIMIT"), "the error names it: {diagnostics:?}");
}

#[test]
fn r256_forward_declaration_after_the_first_definition_is_moved_by_its_fix() {
    let late = HEADER
        .replace("const LIMIT: u32;\n", "")
        .replace("const Entity := struct {", "const LIMIT: u32;\n\nconst Entity := struct {");
    let line = one_error_line(&late, "a forward declaration below a definition is one error");
    assert_eq!(line, line_of(late.as_bytes(), "const LIMIT: u32;"), "the error is at the late forward declaration");
    let (_, diagnostics) = check_main(&late);
    assert_eq!(diagnostics[0]["edits"].as_array().map(Vec::len), Some(1), "one fix: {diagnostics:?}");
    let fixed = String::from_utf8(edits_apply(late.as_bytes(), &diagnostics[0])).expect("the fixed source is UTF-8");
    let block_end = fixed.find("const main := fn()").expect("the first definition stays");
    assert!(fixed[..block_end].contains("const LIMIT: u32;"), "the fix moves it into the header block: {fixed}");
    assert_eq!(fixed.matches("const LIMIT: u32;").count(), 1, "the fix moves it, never copies it: {fixed}");
    let (code, diagnostics) = check_main(&fixed);
    assert_eq!((code, diagnostics.len()), (0, 0), "the fixed file checks: {diagnostics:?}");
}

#[test]
fn r256_function_body_has_no_header_block() {
    let in_body = HEADER.replace("    let entity: Entity", "    const local: u32;\n    let entity: Entity");
    let line = one_error_line(&in_body, "a forward declaration in a body is one error");
    assert_eq!(line, line_of(in_body.as_bytes(), "const local: u32;"), "the error is at the declaration in the body");
}

const DEFAULTS: &str = r#"scope main;

const area: fn(width: u32, height: u32) -> u32;

const area := fn(width: u32, height: u32 = 1) -> u32 {
    return width * height;
};

const run := fn() -> u32 {
    return area(3);
};
"#;

#[test]
fn r256_defaults_stand_only_on_the_definition() {
    let (code, diagnostics) = check_main(DEFAULTS);
    assert_eq!((code, diagnostics.len()), (0, 0), "the definition's default serves the call: {diagnostics:?}");
    let declared =
        DEFAULTS.replace("const area: fn(width: u32, height: u32)", "const area: fn(width: u32, height: u32 = 1)");
    let line = one_error_line(&declared, "a default on a forward declaration is one error");
    assert_eq!(line, line_of(declared.as_bytes(), "const area: fn"), "the error is at the forward declaration");
}

const OVERLOADS: &str = r#"scope main;

const scale: fn(value: u32) -> u32;
const scale: fn(value: f32) -> f32;

const scale := fn(value: u32) -> u32 {
    return value * 2;
};

const scale := fn(value: f32) -> f32 {
    return value * 2.0;
};
"#;

#[test]
fn r256_header_naming_a_function_names_every_overload() {
    let (code, diagnostics) = check_main(OVERLOADS);
    assert_eq!((code, diagnostics.len()), (0, 0), "both overloads declared ahead: {diagnostics:?}");
    let partial = OVERLOADS.replace("const scale: fn(value: f32) -> f32;\n", "");
    let line = one_error_line(&partial, "a definition no header line matches is one error");
    assert_eq!(
        line,
        line_of(partial.as_bytes(), "const scale := fn(value: f32)"),
        "the error is at the unlisted overload"
    );
    let (_, diagnostics) = check_main(&partial);
    let closest = line_of(partial.as_bytes(), "const scale: fn(value: u32) -> u32;");
    let spans = diagnostics[0]["spans"].as_array().expect("a diagnostic carries its spans");
    let at_closest = spans
        .iter()
        .any(|span| span["primary"] == false && span["file"] == MAIN_PATH && span["line"].as_u64() == Some(closest));
    assert!(at_closest, "the error's secondary span is the closest header line, {closest}: {diagnostics:?}");
}

#[test]
fn r256_requires_and_limit_stay_with_the_definition() {
    for clause in ["requires value > 0", "limit depth 4"] {
        let declared = OVERLOADS
            .replace("const scale: fn(value: u32) -> u32;", &format!("const scale: fn(value: u32) -> u32\n{clause};"));
        let line = one_error_line(&declared, &format!("`{clause}` on a forward declaration is one error"));
        assert_eq!(line, line_of(declared.as_bytes(), "const scale: fn(value: u32)"), "at the forward declaration");
    }
    let defined = OVERLOADS.replace(
        "const scale := fn(value: u32) -> u32 {",
        "const scale := fn(value: u32) -> u32\nrequires value > 0\nlimit depth 4\n{",
    );
    let (code, diagnostics) = check_main(&defined);
    assert_eq!((code, diagnostics.len()), (0, 0), "both clauses stand on the definition: {diagnostics:?}");
}

/// A header block, then a value-less `@c_import` below the first definition: an import, never a late forward
/// declaration.
const IMPORT_BELOW: &str = r#"scope main;

const main: fn();

const main := fn() {
    let written := write(1, "hi\n", 3);
};

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
"#;

#[test]
fn r256_c_import_without_a_value_is_no_forward_declaration_wherever_it_stands() {
    let (code, diagnostics) = check_main(IMPORT_BELOW);
    assert_eq!((code, diagnostics.len()), (0, 0), "an @c_import below a definition checks: {diagnostics:?}");
    let forward =
        format!("{IMPORT_BELOW}\nconst helper: fn() -> u32;\n\nconst helper := fn() -> u32 {{\n    return 1;\n}};\n");
    let line = one_error_line(&forward, "the same place without `@c_import` is a late forward declaration");
    assert_eq!(line, line_of(forward.as_bytes(), "const helper: fn() -> u32;"), "the error is at the late declaration");
}

/// A scope literal opening with its header block.
const SCOPE_HEADER: &str = r#"scope main;

const geometry := scope {
    const unit: fn() -> u32;

    pub const area := fn(width: u32, height: u32) -> u32 {
        return width * height * unit();
    };

    const unit := fn() -> u32 {
        return 1;
    };
};

const main := fn() {
    let size := geometry.area(2, 3);
};
"#;

#[test]
fn r256_header_block_stands_at_the_top_of_a_scope_literal() {
    let (code, diagnostics) = check_main(SCOPE_HEADER);
    assert_eq!((code, diagnostics.len()), (0, 0), "a scope literal opens with its header block: {diagnostics:?}");
    let late = SCOPE_HEADER
        .replace("    const unit: fn() -> u32;\n\n", "")
        .replace("    const unit := fn() -> u32 {", "    const unit: fn() -> u32;\n\n    const unit := fn() -> u32 {");
    let line = one_error_line(&late, "a forward declaration below the literal's first definition is one error");
    assert_eq!(
        line,
        line_of(late.as_bytes(), "const unit: fn() -> u32;"),
        "the error is at the late forward declaration"
    );
}

#[test]
fn r198_header_block_changes_no_resolution() {
    let with_header = HEADER.replace("health = LIMIT", "health = \"full\"");
    let without_header = with_header.replacen(HEADER_BLOCK, "", 1);
    assert_ne!(with_header, without_header, "the header block is removed");
    let (code_with, with) = check_main(&with_header);
    let (code_without, without) = check_main(&without_header);
    assert_eq!((code_with, with.len()), (1, 1), "one error with the header block: {with:?}");
    assert_eq!((code_without, without.len()), (1, 1), "one error without it: {without:?}");
    assert_eq!(with[0]["code"], without[0]["code"], "the same error either way");
    assert_eq!(message(&with[0]), message(&without[0]), "the same error either way");
    let shift = HEADER_BLOCK.matches('\n').count() as u64;
    assert_eq!(primary_place(&with[0]).1, line_of(with_header.as_bytes(), "health = \"full\""));
    assert_eq!(primary_place(&without[0]).1 + shift, primary_place(&with[0]).1, "at the same use");
}

// ---------------------------------------------------------------------------------------- R-256 at P6, shapes

/// `Shelf.put` mentions `Self`, so it is a shape requirement, R-223, never a forward declaration wanting a body; its
/// `requires` clause binds what a member may demand of `T`.
const SHELF: &str = r#"scope main;

const Named := struct {
    name: String;
};

const Aged := struct {
    age: u32;
};

const Shelf := struct {};
const Shelf.put: fn(shelf: *mut Self, item: $T) requires T: Named;

const Box := struct {
    count: u32;
};

const Box.put := fn(shelf: *mut Box, item: $T) {
    shelf.count += 1;
};

const store := fn(shelf: *mut $S, item: $T)
requires S: Shelf and T: Named
{
    shelf.put(item);
};

const Person := struct {
    name: String;
};

const main := fn() {
    let mut box: Box = .{ count = 0 };
    store(&mut box, Person.{ name = "ada" });
};
"#;

#[test]
fn r256_value_less_attachment_is_a_shape_requirement_exactly_when_r223_says() {
    let (code, diagnostics) = check_main(SHELF);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Shelf.put` mentions `Self`: a requirement: {diagnostics:?}");
    let forward = SHELF.replacen(
        "const Named := struct {",
        "const Shelf.count: fn(shelf: *mut Shelf) -> u32;\n\nconst Named := struct {",
        1,
    );
    let line = one_error_line(&forward, "a value-less attachment without `Self` is a forward declaration");
    assert_eq!(line, line_of(forward.as_bytes(), "const Shelf.count:"), "the error is at the forward declaration");
    let (_, diagnostics) = check_main(&forward);
    assert!(message(&diagnostics[0]).contains("Shelf.count"), "the error names it: {diagnostics:?}");
}

#[test]
fn r256_shape_requirement_clause_may_be_weakened_never_strengthened() {
    let stronger = SHELF.replace(
        "const Box.put := fn(shelf: *mut Box, item: $T) {",
        "const Box.put := fn(shelf: *mut Box, item: $T)\nrequires T: Named and T: Aged\n{",
    );
    let line = one_error_line(&stronger, "a member demanding more of `T` than the requirement is one error");
    assert_eq!(line, line_of(stronger.as_bytes(), "store(&mut box"), "at the use needing `Box` to meet `Shelf`");
    let (_, diagnostics) = check_main(&stronger);
    assert!(message(&diagnostics[0]).contains("Aged"), "the error names the stronger entry: {diagnostics:?}");
}
