//! Interface files, whose source comes with P5: a `.ni` file, a nya interface of foreign code, declares types and no
//! code, opens with its scope line and stands only where no `.nl` does, R-086.

use std::path::Path;

use fuzz::differential::{clang_link, process_run};
use harness::sim::Platform;

use crate::build_loop::{nya_json, primary_place, project_check, real_project};
use crate::lines::line_of;

const PHYSICS_NI_PATH: &str = "physics.ni";

/// An interface to a C library: a struct, a constant without a value and a `@c_import` declaration without one. Its
/// enums arrive with R-037 at P6 and its `@c_layout` structs with R-058 at P8, the Plan's split of R-086.
const PHYSICS_NI: &str = r#"//! physics.h's interface.
scope physics;

pub const Body := struct {
    position: f32[3];
    velocity: f32[3];
};

pub const GRAVITY: f32;

@c_import(.{ library = "physics", symbol = "physics_step" })
pub const step: fn(body: *mut Body, seconds: f32);
"#;

const PHYSICS_MAIN: &str = r#"scope main;

const physics := scope "physics";

const advance := fn(body: *mut physics.Body) {
    physics.step(body, physics.GRAVITY);
};
"#;

#[test]
fn r086_ni_declares_foreign_code_its_importers_check_against() {
    let (code, diagnostics) = project_check(&[(PHYSICS_NI_PATH, PHYSICS_NI), ("main.nl", PHYSICS_MAIN)]);
    assert_eq!((code, diagnostics.len()), (0, 0), "`scope \"physics\"` reads physics.ni: {diagnostics:?}");
    let mistyped = PHYSICS_MAIN.replace("physics.step(body, physics.GRAVITY)", "physics.step(body, \"half\")");
    let (code, diagnostics) = project_check(&[(PHYSICS_NI_PATH, PHYSICS_NI), ("main.nl", &mistyped)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a String for the declared f32 is one error: {diagnostics:?}");
    let line = line_of(mistyped.as_bytes(), "physics.step(");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/main.nl".to_owned(), line), "at the call");
}

#[test]
fn r086_ni_opens_with_its_scope_line() {
    let unscoped = PHYSICS_NI.replacen("scope physics;\n\n", "", 1);
    let (code, diagnostics) = project_check(&[(PHYSICS_NI_PATH, &unscoped), ("main.nl", PHYSICS_MAIN)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a .ni without its scope line is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0001");
    let line = line_of(unscoped.as_bytes(), "pub const Body");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/physics.ni".to_owned(), line), "at its first declaration");
    let edits = diagnostics[0]["edits"].as_array().expect("a diagnostic carries its edits");
    assert_eq!(edits.len(), 1, "one fix: {edits:?}");
    assert_eq!(edits[0]["text"], "scope physics;\n\n", "the fix inserts `scope physics;`");
    let below_documentation = "//! physics.h's interface.\n".len() as u64;
    let span = &edits[0]["span"];
    assert_eq!(
        (span["byte_start"].as_u64(), span["byte_end"].as_u64()),
        (Some(below_documentation), Some(below_documentation)),
        "the scope line goes right below the `//!` line, which stands above it: {edits:?}"
    );
}

#[test]
fn r086_ni_beside_an_nl_is_an_error() {
    let source = PHYSICS_NI
        .replacen("//! physics.h's interface.\n", "", 1)
        .replace("pub const GRAVITY: f32;", "pub const GRAVITY: f32 = 9.8;");
    let files = [(PHYSICS_NI_PATH, PHYSICS_NI), ("physics.nl", source.as_str()), ("main.nl", PHYSICS_MAIN)];
    let (code, diagnostics) = project_check(&files);
    assert_eq!((code, diagnostics.len()), (1, 1), "a .ni beside physics.nl is one error: {diagnostics:?}");
    assert_eq!(primary_place(&diagnostics[0]).0, "/project/physics.ni", "the error is at the .ni: {diagnostics:?}");
}

#[test]
fn r086_ni_holds_no_code() {
    let with_body = format!(
        "{PHYSICS_NI}\npub const seconds_scaled := fn(seconds: f32) -> f32 {{\n    return seconds * 2.0;\n}};\n"
    );
    let (code, diagnostics) = project_check(&[(PHYSICS_NI_PATH, &with_body), ("main.nl", PHYSICS_MAIN)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a function body in a .ni is one error: {diagnostics:?}");
    let line = line_of(with_body.as_bytes(), "pub const seconds_scaled");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/physics.ni".to_owned(), line), "at the function");
}

// ------------------------------------------------------------------------------------------- R-086 at P6 and P8

/// An interface's enum, C's `enum physics_mode`, R-037.
const MODE_NI: &str = r#"scope physics;

pub const Mode := enum u8 {
    idle;
    running;
};
"#;

const MODE_MAIN: &str = r#"scope main;

const physics := scope "physics";

const start := fn() -> physics.Mode {
    return .running;
};
"#;

#[test]
fn r086_ni_declares_an_enum_its_importers_check_against() {
    let (code, diagnostics) = project_check(&[(PHYSICS_NI_PATH, MODE_NI), ("main.nl", MODE_MAIN)]);
    assert_eq!((code, diagnostics.len()), (0, 0), "the .ni's enum serves its importer: {diagnostics:?}");
    let absent = MODE_MAIN.replace(".running", ".flying");
    let (code, diagnostics) = project_check(&[(PHYSICS_NI_PATH, MODE_NI), ("main.nl", &absent)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a case the enum lacks is one error: {diagnostics:?}");
    let line = line_of(absent.as_bytes(), ".flying");
    assert_eq!(primary_place(&diagnostics[0]), ("/project/main.nl".to_owned(), line), "at the case");
}

/// An interface's `@c_layout` struct, R-058: a `u128` after a `u8` and before a `u16`, so its size is clang's 48 only
/// where the `u128` takes clang's 16-byte alignment and the tail its padding.
const LAYOUT_NI: &str = r#"scope physics;

@c_layout
pub const Body := struct {
    tag: u8;
    wide: u128;
    small: u16;
};
"#;

/// Exits with the size of the `.ni`'s struct.
const LAYOUT_MAIN: &str = r#"scope main;

const physics := scope "src/physics";
const meta := scope "std/meta";

@c_import(.{ library = "c" })
const exit: fn(status: s32);

const main := fn() {
    exit(s32.(meta.size_of(physics.Body)));
};
"#;

const LAYOUT_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    build.grant(builder, "src/main.nl", .{ "c/c" });
};
"#;

/// The same struct in C, exiting with its size.
const LAYOUT_C: &str = "#include <stdint.h>\n\nstruct body {\n    uint8_t tag;\n    unsigned __int128 wide;\n    uint16_t small;\n};\n\nint main(void) {\n    return (int)sizeof(struct body);\n}\n";

#[test]
fn r086_ni_declares_a_c_layout_struct_under_c_s_rules() {
    let platform = Platform::real();
    let files = [("build.nl", LAYOUT_BUILD), ("src/main.nl", LAYOUT_MAIN), ("src/physics.ni", LAYOUT_NI)];
    let root = real_project(&platform, "r086_c_layout", &files);
    let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
    assert_eq!((code, diagnostics.len()), (0, 0), "the .ni's `@c_layout` struct serves its importer: {diagnostics:?}");
    let source = root.join("body.c");
    platform.files.write(&source, LAYOUT_C.as_bytes()).expect("the C source writes");
    let reference = root.join("body");
    clang_link(&platform, &[&source], &reference, &root).expect("clang builds the C struct's size");
    let size = |program: &Path| process_run(&platform, program, &[], &root).expect("the program runs").exit_code;
    let clang_size = size(&reference);
    assert_eq!(clang_size, Some(48), "clang lays the struct out in 48 bytes");
    assert_eq!(size(&root.join("out").join("bin").join("game")), clang_size, "the .ni's struct has clang's layout");
}
