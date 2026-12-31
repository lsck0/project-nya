//! `crates/frontend/src/loader.rs`: a file is a scope, and an import's path names the file without its extension,
//! R-026; import paths and the scopes they name, R-021: the toolchain's `std/`, the project root and directories,
//! and from P5 a dotted path under `vendor/` or, outside a git repository, the user's cache, and several declarations
//! of a scope bound in one line, renamed and nested; the import graph, cycles allowed, R-024, and every edge a real
//! one, R-124; scopes as values, R-238: a scope declared in place, its exports, a scope as a compile time argument, a
//! file's own scope, the stated name's check, and a file scope with parameters as a function from them; a library
//! configured by them, data the linker drops behind an `if`, R-229; `file.embed` reads a file relative to its caller,
//! confined to the project after symlinks resolve, and the file becomes an input of its constant, R-105; git imports
//! through a seeded remote, R-286, R-291, R-306: what the loader fetches, refuses and reports; and the loader's
//! public API: where `std/` and the project root are, and the fixpoint over imports, under seeded schedules and
//! failing reads.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use backend::lower::spirv_compile;
use frontend::database::SourceText;
use frontend::diagnostic::Code;
use frontend::loader::{LIBRARY_VARIABLE, Layout, Library, Loaded, RefusedImport, library_directory, load};
use frontend::project::{FilePlace, Projects};
use harness::jobs::{Executor, SimulatedExecutor, ThreadExecutor};
use harness::log::Level;
use harness::sim::{
    DirectoryEntry, EntryKind, FaultKind, Faults, FileSystem, GitCommit, GitEntry, GitFailure, GitFaults, Platform,
    ProcessCommand, ProcessOutput, Processes, Random, Seed, SeededTest, SimulatedConsole, SimulatedEnvironment,
    SimulatedGitRemote, Submodule, directory_files, git_repository_write, seeded_run, seeds_pick,
};
use harness::trace::{EventKind, FaultProbe, SessionOptions, session_begin};

use crate::build_loop::{nya_json, primary_place, real_project};
use crate::check::{
    GEOMETRY_PATH, LIBRARY_PATH, MAIN, MERGING, MONEY, SCALE, STD_PATH, assert_project_clean, assert_project_one_error,
    check_one_error, check_path, check_run, edits_apply, line_in, platform_with_std, position, project_check,
    span_places,
};
use crate::lines::line_of;
use crate::{case_write, check, nya, run_source};

const NESTED_PATH: &str = "/project/shapes/geometry.nl";

const GEOMETRY: &[u8] = br"scope geometry;

pub const area := fn(width: u32, height: u32) -> u32 {
    return width * height;
};
";

#[test]
fn r026_file_is_a_scope_named_by_its_path_without_extension() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(GEOMETRY_PATH), GEOMETRY).expect("the simulated file system writes");
    let imported = br#"scope main;

const geometry := scope "geometry";

const main := fn() {
    let size := geometry.area(3, 4);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, imported);
    assert_eq!((code, diagnostics.len()), (0, 0), "`scope \"geometry\"` reads geometry.nl: {diagnostics:?}");
    let extension = br#"scope main;

const geometry := scope "geometry.nl";

const main := fn() {};
"#;
    check_one_error(&platform, extension, "scope \"geometry.nl\"", "a path names its file without the extension");
    let absent = br#"scope main;

const geometry := scope "geometry";

const main := fn() {
    let size := geometry.volume(3, 4);
};
"#;
    check_one_error(&platform, absent, "geometry.volume", "the file's scope holds only the file's declarations");
    platform.files.write(Path::new(NESTED_PATH), GEOMETRY).expect("the simulated file system writes");
    let nested = br#"scope main;

const geometry := scope "shapes/geometry";

const main := fn() {
    let size := geometry.area(3, 4);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, nested);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`scope \"shapes/geometry\"` reads shapes/geometry.nl: {diagnostics:?}"
    );
}

/// A shipped library's binding is imported by its name alone, and a name the project's root has too is refused.
#[test]
fn a_shipped_binding_is_imported_by_its_name_alone() {
    let platform = platform_with_std(Seed(0));
    let write = |path: &Path, bytes: &[u8]| {
        platform.files.write(path, bytes).expect("the simulated file system writes");
    };
    let binding = Path::new(STD_PATH).with_file_name("bindings").join("geometry.ni");
    write(&binding, GEOMETRY);
    let main = br#"scope main;

const geometry := scope "geometry";

const main := fn() {
    let size := geometry.area(3, 4);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!((code, diagnostics.len()), (0, 0), "the binding is a scope: {diagnostics:?}");
    let nested = br#"scope main;

const geometry := scope "bindings/geometry";

const main := fn() {};
"#;
    let (_, code, _) = check_run(&platform, nested);
    assert_eq!(code, 1, "a path of two segments names no binding");
    for own in ["/project/geometry.nl", "/project/geometry/area.nl"] {
        write(Path::new(own), b"scope area;\n");
        let (_, code, diagnostics) = check_run(&platform, main);
        assert_eq!(code, 1, "{own}: {diagnostics:?}");
        let at_import = on_line(&diagnostics, 3);
        assert_eq!(at_import.len(), 1, "{own}: {diagnostics:?}");
        assert_eq!(at_import[0]["code"], "N0030", "{own}: {diagnostics:?}");
        platform.files.remove_file(Path::new(own)).expect("the file is removed");
    }
}

/// A path under `engine/` is the toolchain's, as one under `std/` is, and a project's own `engine` is refused, R-021.
#[test]
fn a_path_under_engine_names_the_toolchains_file() {
    let platform = platform_with_std(Seed(0));
    let write = |path: &Path, bytes: &[u8]| {
        platform.files.write(path, bytes).expect("the simulated file system writes");
    };
    let engine = Path::new(STD_PATH).with_file_name("engine");
    write(&engine.join("geometry.nl"), GEOMETRY);
    write(&engine.join("shapes.nl"), b"scope shapes;\n\nconst geometry := scope \"engine/geometry\";\n\npub const square := fn(side: u32) -> u32 {\n    return geometry.area(side, side);\n};\n");
    let main = br#"scope main;

const shapes := scope "engine/shapes";

const main := fn() {
    let size := shapes.square(3);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!((code, diagnostics.len()), (0, 0), "a file of the engine and the one it imports: {diagnostics:?}");
    let directory = br#"scope main;

const engine := scope "engine";

const main := fn() {
    let size := engine.shapes.square(3);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, directory);
    assert_eq!((code, diagnostics.len()), (0, 0), "the engine's directory is a scope: {diagnostics:?}");
    let missing = String::from_utf8_lossy(main).replace("engine/shapes", "engine/absent");
    let (_, code, diagnostics) = check_run(&platform, missing.as_bytes());
    let at_import = on_line(&diagnostics, 3);
    assert_eq!((code, at_import.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(at_import[0]["code"], "N0007", "{diagnostics:?}");
    for own in ["/project/engine.nl", "/project/engine/shapes.nl"] {
        write(Path::new(own), b"scope shapes;\n");
        let (_, code, diagnostics) = check_run(&platform, main);
        let at_import = on_line(&diagnostics, 3);
        assert_eq!((code, at_import.len()), (1, 1), "{own}: {diagnostics:?}");
        assert_eq!(at_import[0]["code"], "N0030", "{own}: {diagnostics:?}");
        platform.files.remove_file(Path::new(own)).expect("the file is removed");
    }
    write(Path::new("/project/src/engine/shapes.nl"), b"scope shapes;\n");
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!((code, diagnostics.len()), (0, 0), "one further down has another path: {diagnostics:?}");
}

/// A new folder of `lib/` is a scope by its name alone, with no rule for it, and one the project has too is refused.
#[test]
fn a_new_folder_of_lib_is_a_scope_by_its_name() {
    let platform = platform_with_std(Seed(0));
    let write = |path: &Path, bytes: &[u8]| {
        platform.files.write(path, bytes).expect("the simulated file system writes");
    };
    write(&Path::new(LIBRARY_PATH).join("tools/geometry.nl"), GEOMETRY);
    let main = br#"scope main;

const geometry := scope "tools/geometry";

const main := fn() {
    let size := geometry.area(3, 4);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!((code, diagnostics.len()), (0, 0), "a folder of `lib/` is a scope: {diagnostics:?}");
    write(Path::new("/project/tools/own.nl"), b"scope own;\n");
    let (_, code, diagnostics) = check_run(&platform, main);
    let at_import = on_line(&diagnostics, 3);
    assert_eq!((code, at_import.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(at_import[0]["code"], "N0030", "{diagnostics:?}");
}

const SHAPES_PATH: &str = "/project/geometry/shapes.nl";
const SHAPES: &[u8] = b"scope shapes;\n\nconst units := scope \"geometry/units\";\n\npub const area := fn(width: u32, height: u32) -> u32 {\n    return units.scale(width * height);\n};\n";
const UNITS_PATH: &str = "/project/geometry/units.nl";
const UNITS: &[u8] = b"scope units;\n\npub const scale := fn(value: u32) -> u32 {\n    return value * 100;\n};\n";
const CUBE_PATH: &str = "/project/geometry/solid/cube.nl";
const CUBE: &[u8] =
    b"scope cube;\n\npub const volume := fn(edge: u32) -> u32 {\n    return edge * (edge * edge);\n};\n";
/// A file whose first line states a name other than its own, reached in its directory under the stated one, R-238.
const BOX_PATH: &str = "/project/geometry/box.nl";
const BOX: &[u8] =
    b"scope cube_box;\n\npub const volume := fn(edge: u32) -> u32 {\n    return edge * (edge * edge);\n};\n";

/// The diagnostics whose primary span starts on `line`.
fn on_line(diagnostics: &[serde_json::Value], line: u64) -> Vec<&serde_json::Value> {
    diagnostics.iter().filter(|diagnostic| diagnostic["spans"][0]["line"].as_u64() == Some(line)).collect()
}

#[test]
fn r021_std_and_project_root_paths_resolve() {
    let platform = platform_with_std(Seed(0));
    for (path, bytes) in [(SHAPES_PATH, SHAPES), (UNITS_PATH, UNITS)] {
        platform.files.write(Path::new(path), bytes).expect("the simulated file system writes");
    }
    let main = b"scope main;\n\nconst say := scope \"std/io\";\nconst shapes := scope \"geometry/shapes\";\n\nconst main := fn() {\n    let area := shapes.area(2, 3);\n    say.println(\"resolved\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!((code, diagnostics.len()), (0, 0), "std/io under std/, geometry/ from the root: {diagnostics:?}");
    let wrong = b"scope main;\n\nconst say := scope \"std/io\";\nconst shapes := scope \"geometry/shapes\";\n\nconst work := fn(text: String, count: u32) {\n    let area := shapes.area(text, 3);\n    say.println(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, wrong);
    assert_eq!(code, 1, "{diagnostics:?}");
    let lines: Vec<Option<u64>> =
        diagnostics.iter().map(|diagnostic| diagnostic["spans"][0]["line"].as_u64()).collect();
    assert_eq!(lines, [Some(7), Some(8)], "each resolved function checks its argument: {diagnostics:?}");
}

#[test]
fn r021_missing_import_is_one_error_at_its_path() {
    let platform = platform_with_std(Seed(0));
    let main = b"scope main;\n\nconst gone := scope \"geometry/missing\";\n\nconst main := fn() {\n    let area := gone.area(2, 3);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!(code, 1, "{diagnostics:?}");
    let (line, column) = position(main, "\"geometry/missing\"");
    let at_import = on_line(&diagnostics, line);
    assert_eq!(at_import.len(), 1, "one error at the import: {diagnostics:?}");
    assert_eq!(at_import[0]["severity"], "error");
    assert_eq!(at_import[0]["spans"][0]["column"].as_u64(), Some(column), "the error is at the path");
    let message = at_import[0]["message"].as_str().expect("a message");
    assert!(message.contains("geometry/missing"), "the error names the path: {message}");
}

#[test]
fn r021_import_path_is_a_string_literal() {
    let platform = platform_with_std(Seed(0));
    let main = b"scope main;\n\nconst path := \"std/io\";\nconst say := scope path;\n\nconst main := fn() {\n    say.println(\"computed\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!(code, 1, "{diagnostics:?}");
    let (line, _) = position(main, "scope path");
    let at_import = on_line(&diagnostics, line);
    assert_eq!(at_import.len(), 1, "one error at the computed path: {diagnostics:?}");
    assert_eq!(at_import[0]["severity"], "error");
}

#[test]
fn r021_directory_scope_reads_index_or_its_files() {
    let platform = platform_with_std(Seed(0));
    let index = b"scope index;\n\npub const meter := fn() -> u32 {\n    return 100;\n};\n";
    for (path, bytes) in [
        (SHAPES_PATH, SHAPES),
        (UNITS_PATH, UNITS),
        (CUBE_PATH, CUBE),
        (BOX_PATH, BOX),
        ("/project/units/index.nl", index),
    ] {
        platform.files.write(Path::new(path), bytes).expect("the simulated file system writes");
    }
    let main = b"scope main;\n\nconst geometry := scope \"geometry\";\nconst units := scope \"units\";\n\nconst main := fn() {\n    let area := geometry.shapes.area(2, 3);\n    let volume := geometry.solid.cube.volume(2);\n    let boxed := geometry.cube_box.volume(2);\n    let meter := units.meter();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a directory's files under their stated names, its subdirectory and an index.nl: {diagnostics:?}"
    );
    let by_file_name = b"scope main;\n\nconst geometry := scope \"geometry\";\n\nconst main := fn() {\n    let boxed := geometry.box.volume(2);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, by_file_name);
    assert_eq!((code, diagnostics.len()), (1, 1), "box.nl stands under `cube_box`, never `box`: {diagnostics:?}");
    let (line, column) = position(by_file_name, "box.volume");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(line), Some(column)), "at `box`: {span}");
    assert_eq!(span["text"], "box");
}

/// `forms.nl` beside `shapes.nl`, both stating `shapes`.
const FORMS_PATH: &str = "/project/geometry/forms.nl";
const FORMS: &[u8] = b"scope shapes;\n\npub const perimeter := fn(width: u32, height: u32) -> u32 {\n    return 2 * (width + height);\n};\n";
const SOLID_PATH: &str = "/project/geometry/solid.nl";
const SOLID: &[u8] = b"scope solid;\n\npub const sides := fn() -> u32 {\n    return 6;\n};\n";
const GEOMETRY_MAIN: &[u8] = b"scope main;\n\nconst geometry := scope \"geometry\";\n\nconst main := fn() {\n    let area := geometry.shapes.area(2, 3);\n};\n";

/// Checks `GEOMETRY_MAIN` over `geometry/` holding `files`; returns the exit code and the diagnostics.
fn geometry_check(files: &[(&str, &[u8])]) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    for (path, bytes) in files {
        platform.files.write(Path::new(path), bytes).expect("the simulated file system writes");
    }
    let (_, code, diagnostics) = check_run(&platform, GEOMETRY_MAIN);
    (code, diagnostics)
}

#[test]
fn r021_two_files_stating_one_name_is_one_error_at_both() {
    let (code, diagnostics) = geometry_check(&[(SHAPES_PATH, SHAPES), (UNITS_PATH, UNITS), (FORMS_PATH, FORMS)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "shapes.nl and forms.nl both state `shapes`: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    let mut files: Vec<&str> = spans.iter().map(|span| span["file"].as_str().expect("a span names its file")).collect();
    files.sort_unstable();
    assert_eq!(files, [FORMS_PATH, SHAPES_PATH], "one span in each file: {spans:?}");
    let (line, column) = position(SHAPES, "shapes");
    for span in spans {
        assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(line), Some(column)), "{span}");
        assert_eq!(span["text"], "shapes", "each span is the stated name: {span}");
    }
    assert_eq!(spans.iter().filter(|span| span["primary"] == true).count(), 1, "one primary span: {spans:?}");
}

#[test]
fn r021_file_and_subdirectory_of_one_name_is_an_error() {
    let (_, two_files) = geometry_check(&[(SHAPES_PATH, SHAPES), (UNITS_PATH, UNITS), (FORMS_PATH, FORMS)]);
    assert_eq!(two_files.len(), 1, "the two-files error: {two_files:?}");
    let (code, diagnostics) =
        geometry_check(&[(SHAPES_PATH, SHAPES), (UNITS_PATH, UNITS), (CUBE_PATH, CUBE), (SOLID_PATH, SOLID)]);
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "geometry/solid.nl and geometry/solid/ are one error: {diagnostics:?}"
    );
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["code"], two_files[0]["code"], "the same error as two files stating one name");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    let in_solid: Vec<&serde_json::Value> = spans.iter().filter(|span| span["file"] == SOLID_PATH).collect();
    assert_eq!(in_solid.len(), 1, "one span in solid.nl: {spans:?}");
    let (line, column) = position(SOLID, "solid");
    assert_eq!((line, column), (1, 7));
    assert_eq!((in_solid[0]["line"].as_u64(), in_solid[0]["column"].as_u64()), (Some(line), Some(column)));
    assert_eq!(in_solid[0]["text"], "solid", "the span is solid.nl's stated name: {}", in_solid[0]);
}

const SERVE: &str = r#"scope serve;

const answer := scope "answer";

pub const serve := fn(count: u32) -> u32 {
    if count == 0 {
        return 0;
    }
    return answer.answer(count - 1);
};
"#;

const ANSWER: &str = r#"scope answer;

const serve := scope "serve";
const root := scope "main";

pub const answer := fn(count: u32) -> u32 {
    if count == root.LAST {
        return count;
    }
    return serve.serve(count);
};
"#;

const LEFT: &str = "scope left;\n\nconst right := scope \"right\";\n\npub const SIZE := right.SIZE;\n";
const RIGHT: &str = "scope right;\n\nconst left := scope \"left\";\n\npub const SIZE := left.SIZE;\n";

const LEFT_NODE: &str = "scope left;\n\nconst right := scope \"right\";\n\npub const LIMIT: u32 = 1;\n\npub const Node := struct {\n    next: right.Node;\n};\n";
const RIGHT_NODE: &str =
    "scope right;\n\nconst left := scope \"left\";\n\npub const Node := struct {\n    previous: left.Node;\n};\n";

#[test]
fn r024_imports_cycle_freely_and_only_a_declaration_needing_itself_errs() {
    let calling = r#"scope main;

const serve := scope "serve";

pub const LAST: u32 = 1;

const main := fn() {
    let served := serve.serve(4);
};
"#;
    assert_project_clean(
        &[(MAIN, calling), ("serve.nl", SERVE), ("answer.nl", ANSWER)],
        "files importing each other and the root, calling back and forth",
    );
    let needing =
        "scope main;\n\nconst left := scope \"left\";\n\nconst main := fn() {\n    let size := left.SIZE;\n};\n";
    let files = [(MAIN, needing), ("left.nl", LEFT), ("right.nl", RIGHT)];
    let (code, diagnostics) = project_check(&files);
    assert_eq!((code, diagnostics.len()), (1, 1), "a constant needing itself is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    let places = span_places(&diagnostics[0]);
    for file in ["left.nl", "right.nl"] {
        let place = (file.to_owned(), line_in(&files, file, "pub const SIZE"));
        assert!(places.contains(&place), "the error names the declaration in {file}: {places:?}");
    }
    let containing =
        "scope main;\n\nconst left := scope \"left\";\n\nconst main := fn() {\n    let bound := left.LIMIT;\n};\n";
    let files = [(MAIN, containing), ("left.nl", LEFT_NODE), ("right.nl", RIGHT_NODE)];
    let (code, diagnostics) = project_check(&files);
    assert_eq!((code, diagnostics.len()), (1, 1), "a type holding itself by value is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    let places = span_places(&diagnostics[0]);
    for file in ["left.nl", "right.nl"] {
        let place = (file.to_owned(), line_in(&files, file, "pub const Node"));
        assert!(places.contains(&place), "the error names the type in {file}: {places:?}");
    }
}

const LABEL: &str = r#"scope label;

const money := scope "money";
const Price := money.Price;

pub const Price.label := fn(price: *Price) -> s64 {
    return price.cents;
};
"#;

#[test]
fn r124_unused_import_is_an_error_and_operators_attachments_and_groups_use_one() {
    let used = r#"scope main;

const money := scope "money";
const scale := scope "scale";
const label := scope "label";
const merging := scope "merging";

@precedence(merging.merge) const (_ <|> _) := fn(left: b8, right: s64) -> b8 {
    return left;
};

const main := fn() {
    let price := 3 * money.unit();
    let cents := price.label();
    let flag := true <|> cents;
};
"#;
    let files = [(MAIN, used), ("money.nl", MONEY), ("scale.nl", SCALE), ("label.nl", LABEL), ("merging.nl", MERGING)];
    assert_project_clean(&files, "imports used only for a free operator, a foreign attachment or a group count");
    let unused = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {};\n";
    assert_project_one_error(&[(MAIN, unused)], MAIN, "const io", "an import nothing uses");
    let stale = used.replace("    let cents := price.label();\n", "    let cents: s64 = 1;\n");
    let files = [
        (MAIN, stale.as_str()),
        ("money.nl", MONEY),
        ("scale.nl", SCALE),
        ("label.nl", LABEL),
        ("merging.nl", MERGING),
    ];
    assert_project_one_error(&files, MAIN, "const label", "an import whose attachment goes unused");
    let converting = r#"scope main;

const money := scope "money";
const cents := scope "cents";

const spend := fn(amount: s64) -> s64 {
    return amount;
};

const main := fn() {
    let paid := spend(money.unit());
};
"#;
    let files = [(MAIN, converting), ("money.nl", MONEY), ("cents.nl", CENTS)];
    assert_project_clean(&files, "an import used only for the `@implicit` conversion it makes visible");
}

/// A library declaring an `@implicit` conversion from `money.Price` to its cents, R-279.
const CENTS: &str = r#"scope cents;

const money := scope "money";

@implicit pub const cents := fn(price: money.Price) -> s64 {
    return price.cents;
};
"#;
const PROJECT_ROOT: &str = "/project";
/// The one package the simulated project pins, its checkout under the root's `vendor/`.
const PACKAGE_PATH: &str = "vendor/codeberg.org/someone/thing";

/// Writes each file, a path relative to `/project`, then makes `/project` a git repository recording `PACKAGE_PATH`
/// as a submodule, so the files under it are a checked-out package the loader reads without fetching, R-286, R-291.
fn project_pinned(platform: &Platform, files: &[(&str, &[u8])]) {
    for (path, bytes) in files {
        platform.files.write(&Path::new(PROJECT_ROOT).join(path), bytes).expect("the simulated file system writes");
    }
    let package = Submodule {
        path: PathBuf::from(PACKAGE_PATH),
        url: "https://codeberg.org/someone/thing".to_owned(),
        commit: [0x5a; 20],
    };
    git_repository_write(&*platform.files, Path::new(PROJECT_ROOT), &[package]).expect("the repository is written");
}

#[test]
fn r105_embed_returns_the_bytes_of_a_file_relative_to_the_caller_and_follows_its_edits() {
    let source = b"scope main;

const .{ io } := scope \"std\";
const assets := scope \"src/assets\";

const main := fn() {
    io.println(f\"{assets.greeting.count} {assets.greeting[0]}\");
};
";
    let assets = b"scope assets;

const .{ file } := scope \"std\";

pub const greeting := file.embed(\"data/greeting.txt\");
";
    let platform = Platform::real();
    case_write(
        &platform,
        "r105_embed",
        &[
            ("src/assets.nl", assets),
            ("src/data/greeting.txt", b"embedded"),
            ("data/greeting.txt", b"the root's decoy"),
        ],
    );
    let first = run_source("r105_embed", source, &[]);
    assert_eq!((first.code, first.stdout.as_str()), (0, "8 101\n"), "src/data/greeting.txt: {:?}", first.errors());
    case_write(&platform, "r105_embed", &[("src/data/greeting.txt", b"other")]);
    let edited = run_source("r105_embed", source, &[]);
    assert_eq!((edited.code, edited.stdout.as_str()), (0, "5 111\n"), "the edited file reaches the constant");
}

#[test]
fn r105_the_toolchains_std_embeds_only_from_std() {
    let source = b"scope main;

const .{ io } := scope \"std\";
const leak := scope \"std/leak\";

const main := fn() {
    io.println(f\"{leak.leaked.count}\");
};
";
    let leak = b"scope leak;

const file := scope \"std/file\";

pub const leaked := file.embed(\"../../project/data/inside.txt\");
";
    let platform = check::platform_with_std(Seed(0));
    let std_file = Path::new(check::STD_PATH).join("leak.nl");
    platform.files.write(&std_file, leak).expect("the simulated file system writes");
    project_pinned(&platform, &[("main.nl", source), ("data/inside.txt", b"the project's own file")]);
    let outcome = nya(&platform, &["check", "/project/main.nl"]);
    let errors = outcome.errors();
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![5]), "{errors:?}");
    assert!(errors[0].0.contains("inside.txt"), "the escape out of std names its path: {errors:?}");
}

#[test]
fn r105_embed_through_dotdot_or_of_a_vendored_package_file_is_an_error_naming_the_path() {
    let source = b"scope main;

const .{ file, io } := scope \"std\";

const inside := file.embed(\"data/inside.txt\");
const outside := file.embed(\"../secret.txt\");
const vendored := file.embed(\"vendor/codeberg.org/someone/thing/key.txt\");

const main := fn() {
    io.println(f\"{inside.count} {outside.count} {vendored.count}\");
};
";
    let platform = check::platform_with_std(Seed(0));
    platform
        .files
        .write(Path::new("/secret.txt"), b"a secret of the machine")
        .expect("the simulated file system writes");
    project_pinned(
        &platform,
        &[
            ("main.nl", source),
            ("data/inside.txt", b"inside"),
            ("vendor/codeberg.org/someone/thing/key.txt", b"the package's key"),
        ],
    );
    let outcome = nya(&platform, &["check", "/project/main.nl"]);
    let errors = outcome.errors();
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![6, 7]), "{errors:?}");
    assert!(errors[0].0.contains("secret.txt"), "the escape names its path: {errors:?}");
    assert!(errors[1].0.contains("codeberg.org/someone/thing/key.txt"), "the package's file is named: {errors:?}");
}

#[test]
fn r105_embed_through_a_symlink_out_of_the_project_is_an_error_naming_the_path() {
    let source = b"scope main;

const .{ file, io } := scope \"std\";

const licence := file.embed(\"data/licence.txt\");

const main := fn() {
    io.println(f\"{licence.count}\");
};
";
    let platform = check::platform_with_std(Seed(0));
    platform.files.write(Path::new("/outside/licence.txt"), b"a file in no repository").expect("the file writes");
    platform
        .files
        .symlink(Path::new("/outside/licence.txt"), Path::new("/project/data/licence.txt"))
        .expect("the simulated link is made");
    project_pinned(&platform, &[("main.nl", source), ("data/kept.txt", b"kept")]);
    let outcome = nya(&platform, &["check", "/project/main.nl"]);
    let errors = outcome.errors();
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![5]), "{errors:?}");
    assert!(errors[0].0.contains("licence.txt"), "the escape names its path: {errors:?}");
}

#[test]
fn r105_a_vendored_package_embedding_a_file_of_the_root_is_an_error_naming_the_path_in_the_package() {
    let source = b"scope main;

const io := scope \"std/io\";
const thing := scope \"codeberg.org/someone/thing/lib\";

const main := fn() {
    io.println(f\"{thing.baked.count}\");
};
";
    let package = b"scope lib;

const file := scope \"std/file\";

pub const baked := file.embed(\"../../../../secret.txt\");
";
    let package_path = "/project/vendor/codeberg.org/someone/thing/lib.nl";
    let platform = check::platform_with_std(Seed(0));
    project_pinned(
        &platform,
        &[
            ("main.nl", source),
            ("secret.txt", b"a secret of the root"),
            ("vendor/codeberg.org/someone/thing/lib.nl", package),
        ],
    );
    let outcome = nya(&platform, &["check", "/project/main.nl"]);
    let errors = outcome.errors();
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![5]), "{errors:?}");
    assert!(errors[0].0.contains("secret.txt"), "the escape names its path: {errors:?}");
    let error_files: Vec<&str> = outcome
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["severity"] == "error")
        .filter_map(|diagnostic| diagnostic["spans"].as_array())
        .filter_map(|spans| spans.iter().find(|span| span["primary"] == true))
        .filter_map(|span| span["file"].as_str())
        .collect();
    assert_eq!(error_files, vec![package_path], "the error stands in the package's file: {errors:?}");
}

// ------------------------------------------------------------------------------------------------------- P5

const SCOPE_MAIN_PATH: &str = "/project/main.nl";

/// Checks `files` and returns the line of the one error, which must be in `main.nl`.
fn scope_error_line(files: &[(&str, &str)], why: &str) -> u64 {
    let (code, diagnostics) = project_check(files);
    assert_eq!((code, diagnostics.len()), (1, 1), "{why}: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{why}: {diagnostics:?}");
    let (file, line) = primary_place(&diagnostics[0]);
    assert_eq!(file, SCOPE_MAIN_PATH, "{why}: {diagnostics:?}");
    line
}

fn scope_checks_clean(files: &[(&str, &str)], why: &str) {
    let (code, diagnostics) = project_check(files);
    assert_eq!((code, diagnostics.len()), (0, 0), "{why}: {diagnostics:?}");
}

// --------------------------------------------------------------------------------------------------------- R-021

const PATTERNS: &str = r#"scope main;

const .{ io, text } := scope "std";
const .{ println as say } := scope "std/io";
const .{ io = .{ println } } := scope "std";

const main := fn() {
    say("renamed");
    println("nested");
    io.println("bound");
    let ends := text.ends_with("renamed", "med");
};
"#;

#[test]
fn r021_scope_pattern_binds_several_renames_and_nests() {
    scope_checks_clean(&[("main.nl", PATTERNS)], "a directory's modules, a renamed and a nested symbol bind");
    let missing = "scope main;\n\nconst .{ printlns } := scope \"std/io\";\n\nconst main := fn() {\n    printlns(\"absent\");\n};\n";
    let line = scope_error_line(&[("main.nl", missing)], "a name the scope does not declare is one error");
    assert_eq!(line, line_of(missing.as_bytes(), "printlns }"), "the error is at the pattern");
}

/// A file of a vendored repository, checked out under `vendor/` as a submodule of the project's repository, R-286.
const VENDORED_PHYSICS_PATH: &str = "vendor/example.com/someone/engine/physics.nl";
const VENDORED_PHYSICS: &str = r#"scope physics;

pub const gravity := fn() -> u32 {
    return 10;
};
"#;
const GITMODULES: &str = "[submodule \"vendor/example.com/someone/engine\"]\n\tpath = vendor/example.com/someone/engine\n\turl = https://example.com/someone/engine\n";

const VENDOR_MAIN: &str = r#"scope main;

const physics := scope "example.com/someone/engine/physics";

const fall := fn() -> u32 {
    return physics.gravity();
};
"#;

#[test]
fn r021_dotted_path_resolves_under_vendor() {
    let repository = |main: &str| {
        project_check(&[
            (".git/HEAD", "ref: refs/heads/master\n"),
            (".gitmodules", GITMODULES),
            (VENDORED_PHYSICS_PATH, VENDORED_PHYSICS),
            ("main.nl", main),
        ])
    };
    let (code, diagnostics) = repository(VENDOR_MAIN);
    assert_eq!((code, diagnostics.len()), (0, 0), "the dotted path reads vendor/'s physics.nl: {diagnostics:?}");
    let mistyped = VENDOR_MAIN
        .replace("    return physics.gravity();", "    let word: String = physics.gravity();\n    return 0;");
    let (code, diagnostics) = repository(&mistyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "the vendored u32 for a String is one error: {diagnostics:?}");
    let line = line_of(mistyped.as_bytes(), "physics.gravity()");
    assert_eq!(primary_place(&diagnostics[0]), (SCOPE_MAIN_PATH.to_owned(), line), "the vendored symbol is checked");
}

#[test]
fn r021_dotted_path_outside_a_repository_resolves_in_the_user_cache_never_vendor() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let pinned = VENDOR_MAIN.replace("someone/engine/physics", &format!("someone/engine@{commit}/physics"));
    let (code, diagnostics) = project_check(&[(VENDORED_PHYSICS_PATH, VENDORED_PHYSICS), ("main.nl", &pinned)]);
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "outside a git repository vendor/ is never read, and the empty cache with no remote is one error: {diagnostics:?}"
    );
    let line = line_of(pinned.as_bytes(), "scope \"example.com");
    assert_eq!(primary_place(&diagnostics[0]), (SCOPE_MAIN_PATH.to_owned(), line), "at the import: {diagnostics:?}");
    assert!(
        message(&diagnostics[0]).contains("example.com/someone/engine"),
        "it names the repository: {diagnostics:?}"
    );
}

// --------------------------------------------------------------------------------------------------------- R-238

const SCOPE_LITERALS: &str = r#"scope main;

const geometry := scope {
    pub const area := fn(width: u32, height: u32) -> u32 {
        return width * height * unit();
    };

    const unit := fn() -> u32 {
        return 1;
    };

    pub const inner := scope {
        pub const one := fn() -> u32 {
            return unit();
        };
    };
};

const measure := fn() -> u32 {
    const local := scope {
        pub const double := fn(value: u32) -> u32 {
            return value * 2;
        };
    };
    const .{ area } := geometry;
    return local.double(area(2, 3)) + geometry.inner.one();
};
"#;

#[test]
fn r238_scope_declared_in_place_in_a_file_or_a_body() {
    scope_checks_clean(
        &[("main.nl", SCOPE_LITERALS)],
        "scope literals in the file and in a body, an export and a nested use",
    );
    let outside = SCOPE_LITERALS.replace("geometry.inner.one()", "geometry.unit()");
    let line = scope_error_line(&[("main.nl", &outside)], "an unexported declaration outside its scope is one error");
    assert_eq!(line, line_of(outside.as_bytes(), "geometry.unit()"), "the error is at the use");
}

const DECLARATION_COUNT: &str = r#"scope main;

const meta := scope "std/meta";

const geometry := scope {
    pub const area := fn(width: u32, height: u32) -> u32 {
        return width * height;
    };

    pub const perimeter := fn(width: u32, height: u32) -> u32 {
        return 2 * (width + height);
    };
};

const declaration_count := fn($s: scope) -> u64 {
    return meta.declarations(s).count;
};

const COUNT := declaration_count(geometry);

const pair := fn(values: *u32[2]) -> u32 {
    return 0;
};

const counted := fn(values: *u32[COUNT]) -> u32 {
    return pair(values);
};
"#;

#[test]
fn r238_no_scope_pattern_takes_every_declaration() {
    let every = SCOPE_LITERALS.replace("const .{ area } := geometry;", "const .{ area, .. } := geometry;");
    let line = scope_error_line(&[("main.nl", &every)], "`..` in a scope pattern is one error");
    assert_eq!(line, line_of(every.as_bytes(), "const .{ area, .. }"), "the error is at the pattern");
}

#[test]
fn r238_scope_passes_as_a_compile_time_argument_and_declarations_walk_it() {
    scope_checks_clean(&[("main.nl", DECLARATION_COUNT)], "`meta.declarations(geometry)` counts its two declarations");
    let triple = DECLARATION_COUNT.replace("*u32[2]", "*u32[3]");
    let line = scope_error_line(&[("main.nl", &triple)], "a count of 2 is no array length 3");
    assert_eq!(line, line_of(triple.as_bytes(), "pair(values)"), "the error is at the call");
}

/// A library whose file scope takes a parameter, with a default and a condition.
const POOL: &str = r#"scope pool(workers_max: u64 = 8) requires workers_max > 0;

pub const Pool := struct {
    workers: u32[workers_max];
};
"#;

const POOL_INSTANCES: &str = r#"scope main;

const wide := scope "pool"(.{ workers_max = 32 });
const same := scope "pool"(.{ workers_max = 32 });
const narrow := scope "pool"(.{ workers_max = 16 });

const take := fn(pool: *wide.Pool) -> u32 {
    return 0;
};

const run := fn(first: *same.Pool, second: *narrow.Pool) -> u32 {
    let equal := take(first);
    let other := take(second);
    return equal + other;
};
"#;

#[test]
fn r238_scope_with_parameters_is_a_function_equal_arguments_one_scope() {
    let line = scope_error_line(&[("pool.nl", POOL), ("main.nl", POOL_INSTANCES)], "16 workers are another scope");
    assert_eq!(
        line,
        line_of(POOL_INSTANCES.as_bytes(), "take(second)"),
        "equal arguments gave one scope, unequal another"
    );
    let zero = "scope main;\n\nconst idle := scope \"pool\"(.{ workers_max = 0 });\n\nconst take := fn(pool: *idle.Pool) -> u32 {\n    return 0;\n};\n";
    let line = scope_error_line(&[("pool.nl", POOL), ("main.nl", zero)], "arguments breaking the scope's requires");
    assert_eq!(line, line_of(zero.as_bytes(), "scope \"pool\""), "the error is at the import");
}

/// A file exporting its own scope, `meta.module()`, from the file and from a scope literal inside it.
const OWN_GEOMETRY: &[u8] = br#"scope geometry;

const meta := scope "std/meta";

pub const area := fn(width: u32, height: u32) -> u32 {
    return width * height;
};

pub const own := meta.module();

pub const inner := scope {
    pub const own := meta.module();
};
"#;

const OWN_MAIN: &[u8] = br#"scope main;

const geometry := scope "geometry";
const .{ area } := geometry.own;
const .{ area as inner_area } := geometry.inner.own;

const main := fn() {
    let size := area(2, 3) + inner_area(4, 5);
};
"#;

#[test]
fn r238_meta_module_names_the_file_s_own_scope() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(GEOMETRY_PATH), OWN_GEOMETRY).expect("the simulated file system writes");
    let (_, code, diagnostics) = check_run(&platform, OWN_MAIN);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "both `own`s are geometry.nl's scope, holding `area`: {diagnostics:?}"
    );
    let text =
        std::str::from_utf8(OWN_MAIN).expect("UTF-8").replace("const .{ area as inner_area }", "const .{ volume }");
    let absent = text.replace("inner_area(4, 5)", "volume(4)");
    check_one_error(&platform, absent.as_bytes(), "const .{ volume }", "the file's scope declares no `volume`");
}

/// A file whose stated name, `cube_box`, is not its file's name, `box`.
const MISNAMED_PATH: &str = "/project/geometry/box.nl";
const MISNAMED: &[u8] = br"scope cube_box;

pub const volume := fn(edge: u32) -> u32 {
    return edge * (edge * edge);
};
";

#[test]
fn r238_stated_name_differing_from_the_file_name_is_a_check_error_with_a_fix() {
    let platform = platform_with_std(Seed(0));
    let (code, diagnostics) = check_path(&platform, MISNAMED_PATH, MISNAMED);
    assert_eq!((code, diagnostics.len()), (1, 1), "`cube_box` in box.nl is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "an error, never a warning: {diagnostics:?}");
    assert_eq!(primary_place(&diagnostics[0]), (MISNAMED_PATH.to_owned(), 1), "at the scope line: {diagnostics:?}");
    let edits = diagnostics[0]["edits"].as_array().expect("a diagnostic carries its edits");
    assert_eq!(edits.len(), 1, "one fix: {edits:?}");
    assert_eq!(edits[0]["text"], "box", "the fix writes the file's name: {edits:?}");
    let fixed = edits_apply(MISNAMED, &diagnostics[0]);
    let renamed = std::str::from_utf8(MISNAMED).expect("the file is UTF-8").replacen("cube_box", "box", 1);
    assert_eq!(fixed, renamed.as_bytes(), "the fix replaces the stated name alone");
}

// --------------------------------------------------------------------------------------------------------- R-229

const POOL_DEFAULTS: &str = r#"scope main;

const fixed := scope "pool";
const empty := scope "pool"(.{});
const eight := scope "pool"(.{ workers_max = 8 });
const many := scope "pool"(.{ workers_max = 32 });

const take := fn(pool: *fixed.Pool) -> u32 {
    return 0;
};

const run := fn(first: *empty.Pool, second: *eight.Pool, third: *many.Pool) -> u32 {
    let unset := take(first);
    let defaulted := take(second);
    let set := take(third);
    return unset + defaulted + set;
};
"#;

#[test]
fn r229_unset_parameters_take_their_defaults() {
    let line = scope_error_line(&[("pool.nl", POOL), ("main.nl", POOL_DEFAULTS)], "32 workers are another instance");
    assert_eq!(
        line,
        line_of(POOL_DEFAULTS.as_bytes(), "take(third)"),
        "no arguments, `.{{}}` and the default are one instance"
    );
}

/// An engine singleton: one set of arguments per program.
const ENGINE: &str = r#"scope render(frames_max: u32 = 2);
@single

pub const Frames := struct {
    slots: u32[frames_max];
};
"#;

const ENGINE_IMPORTS: &str = r#"scope main;

const first := scope "render"(.{ frames_max = 3 });
const second := scope "render"(.{ frames_max = 3 });

const run := fn(left: *first.Frames, right: *second.Frames) -> u32 {
    return 0;
};
"#;

#[test]
fn r229_single_scope_refuses_a_second_argument_set_naming_both_imports() {
    scope_checks_clean(&[("render.nl", ENGINE), ("main.nl", ENGINE_IMPORTS)], "one set of arguments, imported twice");
    let two_sets = ENGINE_IMPORTS
        .replace("const second := scope \"render\"(.{ frames_max = 3 });", "const second := scope \"render\";");
    let (code, diagnostics) = project_check(&[("render.nl", ENGINE), ("main.nl", &two_sets)]);
    assert_eq!((code, diagnostics.len()), (1, 1), "a second set of arguments is one error: {diagnostics:?}");
    let spans = diagnostics[0]["spans"].as_array().expect("a diagnostic carries its spans");
    let main_lines: BTreeSet<u64> = spans
        .iter()
        .filter(|span| span["file"] == SCOPE_MAIN_PATH)
        .map(|span| span["line"].as_u64().expect("a span has its line"))
        .collect();
    let imports =
        BTreeSet::from([line_of(two_sets.as_bytes(), "const first"), line_of(two_sets.as_bytes(), "const second")]);
    assert_eq!(main_lines, imports, "the error names both imports: {spans:?}");
}

/// A library whose `profiling` parameter guards, with `if`, the one call of a function only profiling needs.
const PROFILED_POOL: &str = r#"scope pool(profiling: b8 = false);

pub const sample := fn() -> u32 {
    if profiling {
        return profiling_counter_read();
    }
    return 0;
};

const profiling_counter_read := fn() -> u32 {
    return 7;
};
"#;

const PROFILED_MAIN: &str = r#"scope main;

const pool := scope "src/pool";

const main := fn() {
    let value := pool.sample();
};
"#;

const PROFILED_BUILD: &str = r#"scope build;

const build := scope "std/build";

const main := fn(builder: *mut build.Builder) {
    _ = build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
};
"#;

/// Whether `bytes` holds `name`.
fn holds(bytes: &[u8], name: &str) -> bool {
    bytes.windows(name.len()).any(|window| window == name.as_bytes())
}

#[test]
fn r229_a_parameter_is_data_and_the_linker_drops_what_its_if_makes_unreachable() {
    let platform = Platform::real();
    for (case, import, kept) in [
        ("r229_default", "scope \"src/pool\"", false),
        ("r229_profiling", "scope \"src/pool\"(.{ profiling = true })", true),
    ] {
        let main = PROFILED_MAIN.replace("scope \"src/pool\"", import);
        let files = [("build.nl", PROFILED_BUILD), ("src/main.nl", main.as_str()), ("src/pool.nl", PROFILED_POOL)];
        let root = real_project(&platform, case, &files);
        let (code, diagnostics) = nya_json(&platform, &["build", root.to_str().expect("the path is UTF-8")]);
        assert_eq!((code, diagnostics.len()), (0, 0), "{case} builds: {diagnostics:?}");
        let executable = platform.files.read(&root.join("out").join("bin").join("game")).expect("the executable");
        assert_eq!(
            holds(&executable, "profiling_counter_read"),
            kept,
            "{case}: the profiling-only function is linked only where `profiling` is true"
        );
    }
}

// --------------------------------------------------------------------------------------------- git imports

pub const ROOT_SOURCE: &str = "/project/main.nl";
pub const VENDOR: &str = "/project/vendor";
pub const ENGINE_URL: &str = "https://example.com/someone/engine";
pub const ENGINE_SOURCE: &str = "scope engine;\n\npub const value := fn() -> u64 {\n    return 1;\n};\n";
pub const ROOT_IMPORTING_ENGINE: &str = "scope main;\n\nconst engine := scope \"example.com/someone/engine@v1.0.0/engine\";\n\nconst main := fn() {\n    _ = engine.value();\n};\n";
/// The 1-based line of the root's import.
pub const IMPORT_LINE: u64 = 3;

pub fn tree(files: &[(&str, &str)]) -> Vec<(Vec<u8>, GitEntry)> {
    files
        .iter()
        .map(|(path, text)| {
            (path.as_bytes().to_vec(), GitEntry::File { bytes: text.as_bytes().to_vec(), executable: false })
        })
        .collect()
}

/// The hex digits of a SHA-1 commit id.
const SHA1_LENGTH: usize = 40;

pub fn commit_hex(commit: GitCommit) -> String {
    commit.0.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A simulated git repository at `/project`, `std/` in place, fetching through `remote`.
pub fn platform_with_remote(seed: Seed, remote: Arc<SimulatedGitRemote>) -> Platform {
    let platform = Platform { git: remote, ..platform_with_std(seed) };
    platform
        .files
        .write(Path::new("/project/.git/HEAD"), b"ref: refs/heads/master\n")
        .expect("the simulated file system writes");
    platform
}

/// `nya check <path> -format json`: the exit code and the diagnostic events.
pub fn check_at(platform: &Platform, path: &str) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments = ["check", path, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

pub fn message(diagnostic: &serde_json::Value) -> &str {
    diagnostic["message"].as_str().unwrap_or_default()
}

/// One rule of R-306 broken by one file the remote serves beside a valid `engine.nl`, and the names its error gives.
struct NameViolation {
    rule: &'static str,
    path: String,
    named: Vec<String>,
}

fn name_violations() -> Vec<NameViolation> {
    // 201 bytes on its own, so it is over 200 from any root the path is measured from.
    let long = format!("{}.nl", "a".repeat(198));
    let violation = |rule, path: &str, named: &[&str]| NameViolation {
        rule,
        path: path.to_owned(),
        named: named.iter().map(|name| (*name).to_owned()).collect(),
    };
    vec![
        violation("an uppercase letter", "Physics.nl", &["Physics.nl"]),
        violation("a character outside a-z, 0-9, _, . and -", "phys ics.nl", &["phys ics.nl"]),
        violation("a directory name outside the alphabet", "módulo/body.nl", &["módulo"]),
        violation("a path over 200 bytes", &long, &[&long]),
        violation("a reserved name with the extension .nl", "con.nl", &["con.nl"]),
        violation("a reserved name for a C source", "aux.c", &["aux.c"]),
        violation("a reserved name without extension", "nul", &["nul"]),
        violation("a numbered reserved name", "lpt1.h", &["lpt1.h"]),
        violation("two names differing only in case", "README.md", &["README.md", "readme.md"]),
    ]
}

/// Every rule of R-306 a seeded remote breaks, a file name, a directory name, the path length, each kind of reserved
/// name and a case-only pair, is refused by the loader with one error naming the file.
#[test]
fn r306_every_file_name_rule_a_remote_breaks_is_refused_naming_the_file() {
    for (index, violation) in name_violations().into_iter().enumerate() {
        let remote = Arc::new(SimulatedGitRemote::new(Seed(index as u64), GitFaults::NONE));
        let mut files = vec![("engine.nl", ENGINE_SOURCE), ("readme.md", "the engine\n")];
        files.push((violation.path.as_str(), "scope broken;\n"));
        let commit = remote.commit_add(ENGINE_URL, tree(&files));
        remote.tag_set(ENGINE_URL, "v1.0.0", commit);
        let platform = platform_with_remote(Seed(index as u64), remote);
        platform
            .files
            .write(Path::new(ROOT_SOURCE), ROOT_IMPORTING_ENGINE.as_bytes())
            .expect("the simulated file system writes");
        let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
        assert_eq!((code, diagnostics.len()), (1, 1), "{}: one error: {diagnostics:?}", violation.rule);
        assert_eq!(diagnostics[0]["severity"], "error", "{}", violation.rule);
        for name in &violation.named {
            assert!(
                message(&diagnostics[0]).contains(name.as_str()),
                "{}: the error names {name}: {diagnostics:?}",
                violation.rule
            );
        }
    }
}

/// A tag the remote moves between two builds never changes the checkout: the next build with the repository in place
/// reads the recorded commit without the network, and a fresh clone, `.gitmodules` and the gitlink kept and `vendor/`
/// gone, never fetches or checks out the moved commit, R-286. Whether that fresh clone fails naming both commits is
/// TODO.md, Questions, and its assertion is added once the designer answers.
#[test]
fn r286_a_tag_moved_upstream_never_changes_the_checkout() {
    let remote = Arc::new(SimulatedGitRemote::new(Seed(1), GitFaults::NONE));
    let first = remote.commit_add(ENGINE_URL, tree(&[("engine.nl", ENGINE_SOURCE)]));
    remote.tag_set(ENGINE_URL, "v1.0.0", first);
    let platform = platform_with_remote(Seed(1), remote.clone());
    platform
        .files
        .write(Path::new(ROOT_SOURCE), ROOT_IMPORTING_ENGINE.as_bytes())
        .expect("the simulated file system writes");
    let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the first build fetches v1.0.0: {diagnostics:?}");
    let checked_out = Path::new(VENDOR).join("example.com/someone/engine/engine.nl");
    assert_eq!(platform.files.read(&checked_out).ok().as_deref(), Some(ENGINE_SOURCE.as_bytes()));
    assert_eq!(remote.fetches(), vec![(ENGINE_URL.to_owned(), first)], "one fetch of the tagged commit");
    let moved_source = ENGINE_SOURCE.replace("return 1;", "return 2;");
    let moved = remote.commit_add(ENGINE_URL, tree(&[("engine.nl", &moved_source)]));
    remote.tag_set(ENGINE_URL, "v1.0.0", moved);
    let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "in place, the recorded commit holds: {diagnostics:?}");
    assert_eq!(platform.files.read(&checked_out).ok().as_deref(), Some(ENGINE_SOURCE.as_bytes()), "never changed");
    assert_eq!(remote.fetches().len(), 1, "a load with the repository in place uses no network");
    for file in files_under(&platform, Path::new(VENDOR)) {
        platform.files.remove_file(&file).expect("the checkout's file is removed");
    }
    let (_, diagnostics) = check_at(&platform, ROOT_SOURCE);
    let checked_out_now = platform.files.read(&checked_out).ok();
    assert!(checked_out_now.as_deref() != Some(moved_source.as_bytes()), "the moved commit is never checked out");
    let fetched: Vec<GitCommit> = remote.fetches().into_iter().map(|(_, commit)| commit).collect();
    assert!(!fetched.contains(&moved), "the fresh clone never fetches the moved commit: {fetched:?} {diagnostics:?}");
}

/// A tag the remote moves between two builds makes the second fail, never change: the second build, from a fresh
/// clone, `.gitmodules` and the gitlink kept and `vendor/` gone, fails with one error at the import naming both commits
/// and saying that `v1.0.0` moved upstream, and never checks out the moved commit, R-286, COMPILER_SPEC, Failure
/// modes, moved tag.
#[test]
fn r286_a_tag_moved_upstream_fails_the_next_build_naming_both_commits() {
    let remote = Arc::new(SimulatedGitRemote::new(Seed(1), GitFaults::NONE));
    let first = remote.commit_add(ENGINE_URL, tree(&[("engine.nl", ENGINE_SOURCE)]));
    remote.tag_set(ENGINE_URL, "v1.0.0", first);
    let platform = platform_with_remote(Seed(1), remote.clone());
    platform
        .files
        .write(Path::new(ROOT_SOURCE), ROOT_IMPORTING_ENGINE.as_bytes())
        .expect("the simulated file system writes");
    let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the first build fetches v1.0.0: {diagnostics:?}");
    let checked_out = Path::new(VENDOR).join("example.com/someone/engine/engine.nl");
    assert_eq!(platform.files.read(&checked_out).ok().as_deref(), Some(ENGINE_SOURCE.as_bytes()));
    let moved_source = ENGINE_SOURCE.replace("return 1;", "return 2;");
    let moved = remote.commit_add(ENGINE_URL, tree(&[("engine.nl", &moved_source)]));
    remote.tag_set(ENGINE_URL, "v1.0.0", moved);
    for file in directory_files(platform.files.as_ref(), Path::new(VENDOR)).expect("vendor/ lists") {
        platform.files.remove_file(&file).expect("the checkout's file is removed");
    }
    let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "the fresh clone fails: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(IMPORT_LINE), "at the import");
    let (first_hex, moved_hex) = (commit_hex(first), commit_hex(moved));
    assert_eq!((first_hex.len(), moved_hex.len()), (SHA1_LENGTH, SHA1_LENGTH));
    for named in [first_hex.as_str(), moved_hex.as_str(), "v1.0.0", "moved"] {
        assert!(message(&diagnostics[0]).contains(named), "the error names {named}: {diagnostics:?}");
    }
    let checked_out_now = platform.files.read(&checked_out).ok();
    assert!(checked_out_now.as_deref() != Some(moved_source.as_bytes()), "the moved commit is never checked out");
}

/// One seeded compile: its platform, exit code, diagnostics and every file under `vendor/` with its bytes.
struct SeededCompile {
    platform: Platform,
    code: u8,
    diagnostics: Vec<serde_json::Value>,
    vendored: Vec<(PathBuf, Vec<u8>)>,
}

/// Under the seeded remote's failures, a host refusing to connect and a fetch cut at a seeded byte, a build either
/// succeeds with the tag's tree checked out or fails with one error at the import naming the host, keeping no
/// partial clone; both happen over the seeds, each seed's compile replays from it, and a name the remote lacks is one
/// error naming the `@`, R-286.
#[test]
fn r286_seeded_remote_failures_are_diagnostics_at_the_import() {
    let test = SeededTest::new("frontend", "loader::r286_seeded_remote_failures_are_diagnostics_at_the_import", 100);
    let outcomes = std::sync::Mutex::new((0u64, 0u64));
    seeded_run(&test, |seed| {
        let compile = || -> Result<SeededCompile, String> {
            let remote = Arc::new(SimulatedGitRemote::new(seed, GitFaults::STANDARD));
            let commit = remote.commit_add(ENGINE_URL, tree(&[("engine.nl", ENGINE_SOURCE)]));
            remote.tag_set(ENGINE_URL, "v1.0.0", commit);
            let platform = platform_with_remote(seed, remote);
            platform
                .files
                .write(Path::new(ROOT_SOURCE), ROOT_IMPORTING_ENGINE.as_bytes())
                .map_err(|error| error.to_string())?;
            let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
            let vendored = files_under(&platform, Path::new(VENDOR))
                .into_iter()
                .map(|path| {
                    let bytes = platform.files.read(&path).unwrap_or_default();
                    (path, bytes)
                })
                .collect();
            Ok(SeededCompile { platform, code, diagnostics, vendored })
        };
        let SeededCompile { platform, code, diagnostics, vendored } = compile()?;
        let SeededCompile {
            code: replayed_code, diagnostics: replayed_diagnostics, vendored: replayed_vendored, ..
        } = compile()?;
        if (replayed_code, &replayed_diagnostics, &replayed_vendored) != (code, &diagnostics, &vendored) {
            return Err(format!(
                "the replay differs: exit {code} {diagnostics:?} {vendored:?} against exit {replayed_code} \
                 {replayed_diagnostics:?} {replayed_vendored:?}"
            ));
        }
        let mut counts = outcomes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match (code, diagnostics.as_slice()) {
            (0, []) => {
                let checked_out = Path::new(VENDOR).join("example.com/someone/engine/engine.nl");
                if platform.files.read(&checked_out).ok().as_deref() != Some(ENGINE_SOURCE.as_bytes()) {
                    return Err(format!("a successful fetch left {vendored:?}"));
                }
                counts.0 += 1;
            }
            (1, [diagnostic]) => {
                if diagnostic["spans"][0]["line"].as_u64() != Some(IMPORT_LINE)
                    || !message(diagnostic).contains("example.com")
                {
                    return Err(format!("a failed fetch gave {diagnostic}"));
                }
                if !vendored.is_empty() {
                    return Err(format!("a failed fetch left a partial clone {vendored:?}"));
                }
                counts.1 += 1;
            }
            _ => return Err(format!("exit {code} with {diagnostics:?}")),
        }
        Ok(())
    });
    let (succeeded, failed) = *outcomes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(succeeded > 0 && failed > 0, "{succeeded} fetches succeeded and {failed} failed over the seeds");
    let remote = Arc::new(SimulatedGitRemote::new(Seed(0), GitFaults::NONE));
    let commit = remote.commit_add(ENGINE_URL, tree(&[("engine.nl", ENGINE_SOURCE)]));
    remote.tag_set(ENGINE_URL, "v1.0.0", commit);
    let platform = platform_with_remote(Seed(0), remote);
    let missing = ROOT_IMPORTING_ENGINE.replace("@v1.0.0", "@v9.9.9");
    platform.files.write(Path::new(ROOT_SOURCE), missing.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "a missing tag is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(IMPORT_LINE), "at the import");
    assert!(message(&diagnostics[0]).contains("v9.9.9"), "the error names the `@`: {diagnostics:?}");
}

const A_URL: &str = "https://example.com/team/a";
const B_URL: &str = "https://example.com/team/b";
const C_URL: &str = "https://example.com/team/c";
const C_SOURCE: &str = "scope c;\n\npub const value := fn() -> u64 {\n    return 1;\n};\n";

/// Package `name`'s source, importing `c` through `c_import` and adding one to its value, or returning 1 without `c`.
fn package_source(name: &str, c_import: Option<&str>) -> String {
    match c_import {
        Some(path) => format!(
            "scope {name};\n\nconst c := scope \"{path}\";\n\npub const value := fn() -> u64 {{\n    return c.value() + 1;\n}};\n"
        ),
        None => format!("scope {name};\n\npub const value := fn() -> u64 {{\n    return 1;\n}};\n"),
    }
}

/// One diamond: the `@` each of `a` and `b` names for `c`, `None` where `b` imports no `c`, the root's own import of `c` if any, the exit code and
/// each diagnostic's severity with the texts its message names.
struct Diamond {
    name: &'static str,
    a_imports: &'static str,
    b_imports: Option<&'static str>,
    root_imports_c: Option<&'static str>,
    code: u8,
    diagnostics: &'static [(&'static str, &'static [&'static str])],
}

const DIAMONDS: &[Diamond] = &[
    Diamond {
        name: "agreed",
        a_imports: "example.com/team/c@v1/c",
        b_imports: Some("example.com/team/c@v1/c"),
        root_imports_c: None,
        code: 0,
        diagnostics: &[],
    },
    Diamond {
        name: "the root overrides",
        a_imports: "example.com/team/c@v1/c",
        b_imports: Some("example.com/team/c@v2/c"),
        root_imports_c: Some("example.com/team/c@v2/c"),
        code: 0,
        diagnostics: &[("warning", &["example.com/team/a"])],
    },
    Diamond {
        name: "in error",
        a_imports: "example.com/team/c@v1/c",
        b_imports: Some("example.com/team/c@v2/c"),
        root_imports_c: None,
        code: 1,
        diagnostics: &[("error", &["example.com/team/a", "example.com/team/b"])],
    },
    Diamond {
        name: "a package import without @",
        a_imports: "example.com/team/c/c",
        b_imports: None,
        root_imports_c: None,
        code: 1,
        diagnostics: &[("error", &["example.com/team/c/c"])],
    },
];

/// The diamonds of R-291 over one seeded remote: two packages agreeing on `c`, the root overriding a package's `@`
/// with a warning naming the chain, two packages disagreeing with an error naming both chains, and a package's import
/// without `@`, an error.
#[test]
fn r291_diamond_fixtures_agreed_overridden_in_error_and_without_at() {
    for diamond in DIAMONDS {
        let remote = Arc::new(SimulatedGitRemote::new(Seed(2), GitFaults::NONE));
        for tag in ["v1", "v2"] {
            let source = C_SOURCE.replace("return 1;", if tag == "v1" { "return 1;" } else { "return 2;" });
            let commit = remote.commit_add(C_URL, tree(&[("c.nl", &source)]));
            remote.tag_set(C_URL, tag, commit);
        }
        for (url, name, import) in [(A_URL, "a", Some(diamond.a_imports)), (B_URL, "b", diamond.b_imports)] {
            let commit = remote.commit_add(url, tree(&[(&format!("{name}.nl"), &package_source(name, import))]));
            remote.tag_set(url, "v1", commit);
        }
        let platform = platform_with_remote(Seed(2), remote);
        let (c_import, c_use) = match diamond.root_imports_c {
            Some(path) => (format!("const c := scope \"{path}\";\n"), " + c.value()"),
            None => (String::new(), ""),
        };
        let root = format!(
            "scope main;\n\nconst a := scope \"example.com/team/a@v1/a\";\nconst b := scope \"example.com/team/b@v1/b\";\n{c_import}\nconst main := fn() {{\n    _ = a.value() + b.value(){c_use};\n}};\n"
        );
        platform.files.write(Path::new(ROOT_SOURCE), root.as_bytes()).expect("the simulated file system writes");
        let (code, diagnostics) = check_at(&platform, ROOT_SOURCE);
        assert_eq!(
            (code, diagnostics.len()),
            (diamond.code, diamond.diagnostics.len()),
            "{}: {diagnostics:?}",
            diamond.name
        );
        for (diagnostic, (severity, named)) in diagnostics.iter().zip(diamond.diagnostics) {
            assert_eq!(diagnostic["severity"], *severity, "{}", diamond.name);
            for text in *named {
                assert!(message(diagnostic).contains(text), "{}: the message names {text}: {diagnostic}", diamond.name);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------- one project per test

pub const PROJECT_PATH: &str = "/project";
pub const PHYSICS_PATH: &str = "/project/vendor/example.com/someone/engine/physics.nl";
pub const PHYSICS_FIRST: &str = "scope physics;\n\npub const gravity := fn() -> u32 {\n    return 10;\n};\n";
const PHYSICS_SECOND: &str = "scope physics;\n\npub const gravity := fn() -> u32 {\n    return 11;\n};\n";
const ENGINE_VENDOR: &str = "/project/vendor/example.com/someone/engine";
const GITMODULES_PATH: &str = "/project/.gitmodules";
const HOME_PATH: &str = "/home/user";
const GITCONFIG_PATH: &str = "/home/user/.gitconfig";
const MIRROR_URL: &str = "https://mirror.example.org/example/someone/engine";
const GITLAB_URL: &str = "https://gitlab.com/group/sub/engine";
const OLD_ENGINE_URL: &str = "https://example.com/someone/old-engine";
const FORK_URL: &str = "https://example.com/someone/fork";
const GAME_URL: &str = "https://example.com/someone/game";
const ALPHA_URL: &str = "https://example.com/someone/alpha";
const BETA_URL: &str = "https://example.com/someone/beta";
const SHARED_URL: &str = "https://example.com/someone/shared";
const SHARED_VALUE_PATH: &str = "/project/vendor/example.com/someone/shared/value.nl";
const SHARED_FIRST: &str = "scope value;\n\npub const value := fn() -> u32 {\n    return 1;\n};\n";
const SHARED_SECOND: &str = "scope value;\n\npub const value := fn() -> u32 {\n    return 2;\n};\n";
const PATH_LENGTH_MAX: usize = 200;

/// Processes that record every program asked for and start none, each answered as exiting 0 with no output, so a test
/// sees whether anything ran and a granted run succeeds.
#[derive(Default)]
pub struct RecordingProcesses {
    pub asked: Mutex<Vec<PathBuf>>,
}

impl Processes for RecordingProcesses {
    fn run(&self, command: &ProcessCommand) -> std::io::Result<ProcessOutput> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).push(command.program.clone());
        Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() })
    }
}

/// A simulated project at `/project` with `std`, a seeded remote, a home directory and recording processes.
pub struct Project {
    pub platform: Platform,
    pub remote: Arc<SimulatedGitRemote>,
    pub processes: Arc<RecordingProcesses>,
}

/// A project over `remote`; `repository` makes `/project` a git repository with no commit yet, so git imports become
/// its submodules.
pub fn project_over(remote: &Arc<SimulatedGitRemote>, seed: Seed, repository: bool) -> Project {
    let processes = Arc::new(RecordingProcesses::default());
    let variables = vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned()), ("HOME".to_owned(), HOME_PATH.to_owned())];
    let base = match repository {
        true => platform_with_remote(seed, remote.clone()),
        false => Platform { git: remote.clone(), ..platform_with_std(seed) },
    };
    let platform = Platform {
        environment: Arc::new(SimulatedEnvironment::new(Vec::new(), variables, 1)),
        processes: processes.clone(),
        ..base
    };
    if repository {
        write(&platform, "/project/.git/config", "[core]\n\trepositoryformatversion = 0\n\tbare = false\n");
    }
    Project { platform, remote: remote.clone(), processes }
}

pub fn project(seed: Seed, repository: bool) -> Project {
    project_over(&Arc::new(SimulatedGitRemote::new(seed, GitFaults::NONE)), seed, repository)
}

pub fn write(platform: &Platform, path: &str, text: &str) {
    platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
}

pub fn read(platform: &Platform, path: &str) -> Option<String> {
    platform.files.read(Path::new(path)).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

pub fn vendored(platform: &Platform) -> Vec<PathBuf> {
    files_under(platform, Path::new(VENDOR))
}

/// Removes every file under `directory`, as a fresh clone of the root without its submodules lacks them.
fn remove_under(platform: &Platform, directory: &str) {
    for path in files_under(platform, Path::new(directory)) {
        platform.files.remove_file(&path).expect("a listed file is removed");
    }
}

/// A root file importing `import` as `physics` and calling it, the import on `IMPORT_LINE`.
pub fn root_importing(import: &str) -> String {
    format!(
        "scope main;\n\nconst physics := scope \"{import}\";\n\nconst main := fn() {{\n    let gravity := physics.gravity();\n}};\n"
    )
}

/// Every file under `directory` on `platform`, none where it does not exist.
pub fn files_under(platform: &Platform, directory: &Path) -> Vec<PathBuf> {
    directory_files(platform.files.as_ref(), directory).unwrap_or_default()
}

/// Everything a diagnostic says: its message, its notes and its span labels, one line each.
pub fn diagnostic_text(diagnostic: &serde_json::Value) -> String {
    let mut text = message(diagnostic).to_owned();
    for note in diagnostic["notes"].as_array().into_iter().flatten() {
        text.push('\n');
        text.push_str(note["text"].as_str().unwrap_or_default());
    }
    for span in diagnostic["spans"].as_array().into_iter().flatten() {
        text.push('\n');
        text.push_str(span["label"].as_str().unwrap_or_default());
    }
    text
}

pub fn of_severity(diagnostics: &[serde_json::Value], severity: &str) -> Vec<serde_json::Value> {
    diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == severity).cloned().collect()
}

/// The diagnostics whose text holds every one of `words`.
pub fn naming<'a>(diagnostics: &'a [serde_json::Value], words: &[&str]) -> Vec<&'a serde_json::Value> {
    diagnostics
        .iter()
        .filter(|diagnostic| words.iter().all(|word| diagnostic_text(diagnostic).contains(word)))
        .collect()
}

/// The engine's repository with a commit holding `physics`, tagged `tag`; returns the commit.
pub fn engine_tagged(remote: &SimulatedGitRemote, physics: &str, tag: &str) -> GitCommit {
    let commit = remote.commit_add(ENGINE_URL, tree(&[("physics.nl", physics), ("readme.md", "# engine\n")]));
    remote.tag_set(ENGINE_URL, tag, commit);
    commit
}

fn shared_tagged(remote: &SimulatedGitRemote, value: &str, tag: &str) -> GitCommit {
    let commit = remote.commit_add(SHARED_URL, tree(&[("value.nl", value)]));
    remote.tag_set(SHARED_URL, tag, commit);
    commit
}

/// A package at `url`, tagged `v1.0.0`, whose file `<name>.nl` imports `import` as `shared` and exports `get`.
fn package_importing(remote: &SimulatedGitRemote, url: &str, name: &str, import: &str) {
    let source = format!(
        "scope {name};\n\nconst shared := scope \"{import}\";\n\npub const get := fn() -> u32 {{\n    return shared.value();\n}};\n"
    );
    let commit = remote.commit_add(url, tree(&[(&format!("{name}.nl"), &source)]));
    remote.tag_set(url, "v1.0.0", commit);
}

/// A root importing each of `packages` under its own name, then `shared` if given, and calling each.
fn root_of_packages(packages: &[(&str, &str)], shared: Option<&str>) -> String {
    let mut source = "scope main;\n\n".to_owned();
    for (name, import) in packages {
        source.push_str(&format!("const {name} := scope \"{import}\";\n"));
    }
    if let Some(import) = shared {
        source.push_str(&format!("const shared := scope \"{import}\";\n"));
    }
    source.push_str("\nconst main := fn() {\n");
    for (name, _) in packages {
        source.push_str(&format!("    let {name}_value := {name}.get();\n"));
    }
    if shared.is_some() {
        source.push_str("    let shared_value := shared.value();\n");
    }
    source.push_str("};\n");
    source
}

fn fetches_of(remote: &SimulatedGitRemote, url: &str) -> Vec<GitCommit> {
    remote.fetches().into_iter().filter(|(fetched, _)| fetched == url).map(|(_, commit)| commit).collect()
}

/// Every host the tests' remote serves, made unreachable, so a load that passes afterwards used no network.
fn offline(remote: &SimulatedGitRemote) {
    for host in ["example.com", "gitlab.com", "mirror.example.org"] {
        remote.host_failure(host, Some(GitFailure::Unreachable));
    }
}

// -------------------------------------------------------------------------------------------------------------- R-286

#[test]
fn r286_tag_import_is_fetched_once_into_vendor_as_a_submodule_without_the_at() {
    let project = project(Seed(0), true);
    let commit = engine_tagged(&project.remote, PHYSICS_FIRST, "v2.1.0");
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v2.1.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the tag is fetched and the import checks: {diagnostics:?}");
    assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_FIRST), "the tag's tree is in vendor/");
    let vendored = vendored(&project.platform);
    assert!(vendored.iter().all(|path| !path.to_string_lossy().contains('@')), "no @ under vendor/: {vendored:?}");
    let gitmodules = read(&project.platform, GITMODULES_PATH).expect("the submodule is listed in .gitmodules");
    assert!(gitmodules.contains("\tpath = vendor/example.com/someone/engine\n"), "the submodule path: {gitmodules}");
    assert!(gitmodules.contains("\turl = https://example.com/someone/engine\n"), "the submodule URL: {gitmodules}");
    assert_eq!(project.remote.fetches(), vec![(ENGINE_URL.to_owned(), commit)], "one shallow fetch of the commit");
    offline(&project.remote);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "a load with every repository in place is offline: {diagnostics:?}");
    assert_eq!(project.remote.fetches().len(), 1, "the second load fetched nothing");
}

/// `build`, `run` and `test` load the import graph as `check` does, so each fetches a missing checkout, R-286.
#[test]
fn r286_build_run_and_test_fetch_a_missing_checkout_as_check_does() {
    for command in ["build", "run", "test"] {
        let project = project(Seed(0), true);
        let commit = engine_tagged(&project.remote, PHYSICS_FIRST, "v1.0.0");
        write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
        let (_, diagnostics) = nya_json(&project.platform, &[command, ROOT_SOURCE]);
        assert_eq!(
            project.remote.fetches(),
            vec![(ENGINE_URL.to_owned(), commit)],
            "nya {command} fetches the missing checkout: {diagnostics:?}"
        );
        assert_eq!(
            read(&project.platform, PHYSICS_PATH).as_deref(),
            Some(PHYSICS_FIRST),
            "nya {command} checks it out"
        );
        assert_eq!(naming(&diagnostics, &["example.com/someone/engine"]), Vec::<&serde_json::Value>::new());
    }
}

#[test]
fn r286_at_names_a_tag_or_a_full_commit_and_never_a_branch() {
    let remote = Arc::new(SimulatedGitRemote::new(Seed(0), GitFaults::NONE));
    let first = remote.commit_add(ENGINE_URL, tree(&[("physics.nl", PHYSICS_FIRST)]));
    let second = remote.commit_add(ENGINE_URL, tree(&[("physics.nl", PHYSICS_SECOND)]));
    remote.tag_set(ENGINE_URL, "release", first);
    remote.branch_set(ENGINE_URL, "release", second);
    remote.branch_set(ENGINE_URL, "develop", second);
    let first_hex = commit_hex(first);
    for (at, why) in
        [("release", "a tag and a branch of one name resolve to the tag"), (first_hex.as_str(), "a commit")]
    {
        let project = project_over(&remote, Seed(0), true);
        write(&project.platform, ROOT_SOURCE, &root_importing(&format!("example.com/someone/engine@{at}/physics")));
        let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
        assert_eq!((code, diagnostics.len()), (0, 0), "{why}: {diagnostics:?}");
        assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_FIRST), "{why} picks the tag's tree");
    }
    for at in ["develop", &first_hex[..12]] {
        let project = project_over(&remote, Seed(0), true);
        write(&project.platform, ROOT_SOURCE, &root_importing(&format!("example.com/someone/engine@{at}/physics")));
        let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
        assert_eq!((code, diagnostics.len()), (1, 1), "@{at} is one error: {diagnostics:?}");
        let named = naming(&diagnostics, &[&format!("@{at}"), "example.com/someone/engine"]);
        assert_eq!(named.len(), 1, "the error names the @ and the repository: {diagnostics:?}");
        assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(IMPORT_LINE), "the error is at the import");
        assert_eq!(vendored(&project.platform), Vec::<PathBuf>::new(), "@{at} leaves nothing under vendor/");
    }
}

#[test]
fn r286_without_at_the_default_branch_commit_is_pinned_at_the_first_fetch() {
    let project = project(Seed(0), true);
    let first = project.remote.commit_add(ENGINE_URL, tree(&[("physics.nl", PHYSICS_FIRST)]));
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the default branch is fetched: {diagnostics:?}");
    let second = project.remote.commit_add(ENGINE_URL, tree(&[("physics.nl", PHYSICS_SECOND)]));
    project.remote.branch_set(ENGINE_URL, "main", second);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the moved branch changes nothing: {diagnostics:?}");
    assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_FIRST), "the submodule keeps its commit");
    remove_under(&project.platform, ENGINE_VENDOR);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "a clone without its submodules fetches it: {diagnostics:?}");
    assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_FIRST), "at the recorded commit");
    assert_eq!(fetches_of(&project.remote, ENGINE_URL), vec![first, first], "one fetch per missing checkout");
}

/// Editing the `@` text is an edit followed by `nya update`: until it runs, the build fails naming the recorded commit
/// and the new `@`, and only `nya update` moves the submodule, R-286, R-001.
#[test]
fn r286_changing_the_at_text_fails_until_nya_update_moves_the_submodule() {
    let project = project(Seed(0), true);
    let first = engine_tagged(&project.remote, PHYSICS_FIRST, "v1.0.0");
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "v1.0.0 is fetched: {diagnostics:?}");
    let second = engine_tagged(&project.remote, PHYSICS_SECOND, "v2.0.0");
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v2.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "the edited @ disagrees with the submodule: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(IMPORT_LINE), "at the import");
    let named = naming(&diagnostics, &[&commit_hex(first), &commit_hex(second), "@v2.0.0"]);
    assert_eq!(named.len(), 1, "the error names both commits and the new @: {diagnostics:?}");
    assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_FIRST), "the edit alone moves nothing");
    let (code, diagnostics) = nya_json(&project.platform, &["update", "example.com/someone/engine"]);
    assert_eq!((code, diagnostics.len()), (0, 0), "nya update moves the submodule: {diagnostics:?}");
    assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_SECOND), "to what the @ names now");
    assert_eq!(fetches_of(&project.remote, ENGINE_URL), vec![first, second], "update fetched the new commit once");
    offline(&project.remote);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the updated submodule agrees with its @: {diagnostics:?}");
}

#[test]
fn r286_a_refused_login_names_the_host_and_the_credential_helper() {
    let project = project(Seed(0), true);
    engine_tagged(&project.remote, PHYSICS_FIRST, "v1.0.0");
    project.remote.host_failure("example.com", Some(GitFailure::LoginRefused));
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "a refused login is one error: {diagnostics:?}");
    assert_eq!(naming(&diagnostics, &["example.com", "credential helper"]).len(), 1, "names the host and the helper");
    assert_eq!(vendored(&project.platform), Vec::<PathBuf>::new(), "a refused login keeps nothing");
}

/// The files under the user's home holding exactly `text`.
fn cached_holding(platform: &Platform, text: &str) -> Vec<PathBuf> {
    files_under(platform, Path::new(HOME_PATH))
        .into_iter()
        .filter(|path| read(platform, &path.to_string_lossy()).as_deref() == Some(text))
        .collect()
}

/// Every host the tests' remote serves, reachable again.
fn online(remote: &SimulatedGitRemote) {
    for host in ["example.com", "gitlab.com", "mirror.example.org"] {
        remote.host_failure(host, None);
    }
}

/// Outside a git repository a git import is fetched into a per-user cache keyed by repository and commit, so two
/// commits of one repository and one tree in two repositories are three checkouts, each read-only, and an import
/// without a full commit hash warns that the program is unpinned, R-286.
#[test]
fn r286_outside_a_git_repository_the_import_is_cached_per_user_and_warns_when_unpinned() {
    let remote = Arc::new(SimulatedGitRemote::new(Seed(0), GitFaults::NONE));
    let commit = engine_tagged(&remote, PHYSICS_FIRST, "v1.0.0");
    let project = project_over(&remote, Seed(0), false);
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 1),
        "a tag outside a repository checks with one warning: {diagnostics:?}"
    );
    let warnings = of_severity(&diagnostics, "warning");
    assert_eq!(naming(&warnings, &["unpinned"]).len(), 1, "the warning says the program is unpinned: {diagnostics:?}");
    assert_eq!(vendored(&project.platform), Vec::<PathBuf>::new(), "nothing is cloned under the project's vendor/");
    assert_eq!(read(&project.platform, GITMODULES_PATH), None, "no .gitmodules outside a repository");
    let cached = cached_holding(&project.platform, PHYSICS_FIRST);
    assert_eq!(cached.len(), 1, "the checkout is in the user's cache: {cached:?}");
    assert_eq!(remote.fetches(), vec![(ENGINE_URL.to_owned(), commit)], "one fetch of the commit");
    offline(&remote);
    let pinned_path = "/project/pinned.nl";
    let pinned = root_importing(&format!("example.com/someone/engine@{}/physics", commit_hex(commit)));
    write(&project.platform, pinned_path, &pinned);
    let (code, diagnostics) = check_at(&project.platform, pinned_path);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a full commit hash is pinned and read from the cache: {diagnostics:?}"
    );
    assert_eq!(remote.fetches().len(), 1, "the cached commit is never fetched again");
    online(&remote);
    let second = engine_tagged(&remote, PHYSICS_SECOND, "v2.0.0");
    let fork = remote.commit_add(FORK_URL, tree(&[("physics.nl", PHYSICS_FIRST), ("readme.md", "# engine\n")]));
    for (path, import) in [
        ("/project/second.nl", format!("example.com/someone/engine@{}/physics", commit_hex(second))),
        ("/project/fork.nl", format!("example.com/someone/fork@{}/physics", commit_hex(fork))),
    ] {
        write(&project.platform, path, &root_importing(&import));
        let (code, diagnostics) = check_at(&project.platform, path);
        assert_eq!((code, diagnostics.len()), (0, 0), "{import} is fetched into the cache: {diagnostics:?}");
    }
    let mut checkouts = cached_holding(&project.platform, PHYSICS_FIRST);
    checkouts.extend(cached_holding(&project.platform, PHYSICS_SECOND));
    assert_eq!(checkouts.len(), 3, "one checkout per repository and commit: {checkouts:?}");
    assert!(checkouts.contains(&cached[0]), "the first checkout is kept: {checkouts:?}");
    for path in &checkouts {
        let before = project.platform.files.read(path).expect("a cached checkout reads");
        let refused = project.platform.files.write(path, b"scope changed;\n").map_err(|error| error.kind());
        assert_eq!(refused, Err(std::io::ErrorKind::PermissionDenied), "{path:?} is read-only");
        assert_eq!(project.platform.files.read(path).ok(), Some(before), "{path:?} is unchanged");
    }
}

#[test]
fn r286_offline_a_missing_pinned_submodule_names_the_repository_and_the_recorded_commit() {
    let project = project(Seed(0), true);
    let commit = engine_tagged(&project.remote, PHYSICS_FIRST, "v1.0.0");
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the tag is fetched and recorded: {diagnostics:?}");
    remove_under(&project.platform, ENGINE_VENDOR);
    offline(&project.remote);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "offline, the missing submodule is one error: {diagnostics:?}");
    let named = naming(&diagnostics, &["example.com/someone/engine", &commit_hex(commit)]);
    assert_eq!(named.len(), 1, "the error names the repository and the recorded commit: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(IMPORT_LINE), "the error is at the import");
    assert_eq!(vendored(&project.platform), Vec::<PathBuf>::new(), "no partial clone is kept");
}

#[test]
fn r286_without_at_the_repository_is_the_shortest_prefix_git_accepts_found_at_the_first_clone() {
    let project = project(Seed(0), true);
    let commit = project.remote.commit_add(GITLAB_URL, tree(&[("physics.nl", PHYSICS_FIRST)]));
    project.remote.commit_add("https://gitlab.com/group/sub/engine/physics", tree(&[("physics.nl", PHYSICS_SECOND)]));
    write(&project.platform, ROOT_SOURCE, &root_importing("gitlab.com/group/sub/engine/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "a GitLab subgroup repository resolves: {diagnostics:?}");
    let physics = "/project/vendor/gitlab.com/group/sub/engine/physics.nl";
    assert_eq!(
        read(&project.platform, physics).as_deref(),
        Some(PHYSICS_FIRST),
        "the shortest prefix is the repository"
    );
    assert_eq!(project.remote.fetches(), vec![(GITLAB_URL.to_owned(), commit)], "only that repository is fetched");
    offline(&project.remote);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the prefix is found once, at the first clone: {diagnostics:?}");
    assert_eq!(project.remote.fetches().len(), 1, "the next load fetched nothing");
}

#[test]
fn r286_an_ssh_remote_is_an_error_saying_to_use_https_with_a_helper() {
    let project = project(Seed(0), true);
    engine_tagged(&project.remote, PHYSICS_FIRST, "v1.0.0");
    write(&project.platform, GITCONFIG_PATH, "[url \"git@example.com:\"]\n\tinsteadOf = https://example.com/\n");
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "an SSH remote is one error: {diagnostics:?}");
    let named = naming(&diagnostics, &["example.com", "HTTPS", "credential helper"]);
    assert_eq!(named.len(), 1, "the error says to use HTTPS with a credential helper: {diagnostics:?}");
    assert_eq!(project.remote.fetches(), Vec::<(String, GitCommit)>::new(), "nothing is fetched over SSH");
    assert_eq!(vendored(&project.platform), Vec::<PathBuf>::new(), "nothing is kept under vendor/");
}

#[test]
fn r286_git_s_url_instead_of_fetches_every_dependency_from_a_mirror() {
    let project = project(Seed(0), true);
    let commit = project.remote.commit_add(MIRROR_URL, tree(&[("physics.nl", PHYSICS_FIRST)]));
    project.remote.tag_set(MIRROR_URL, "v1.0.0", commit);
    let mirror = "[url \"https://mirror.example.org/example/\"]\n\tinsteadOf = https://example.com/\n";
    write(&project.platform, GITCONFIG_PATH, mirror);
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the mirror serves the import: {diagnostics:?}");
    assert_eq!(project.remote.fetches(), vec![(MIRROR_URL.to_owned(), commit)], "fetched from the mirror alone");
    assert_eq!(read(&project.platform, PHYSICS_PATH).as_deref(), Some(PHYSICS_FIRST), "under the import's own path");
}

// -------------------------------------------------------------------------------------------------------------- R-291

/// A package's own `vendor/` and `.gitmodules` are ignored: its import resolves against the root's one checkout.
#[test]
fn r291_a_package_s_own_vendor_and_gitmodules_are_ignored() {
    let project = project(Seed(0), true);
    let remote = &project.remote;
    let shared = shared_tagged(remote, SHARED_FIRST, "v1.0.0");
    let broken = "scope value;\n\npub const value := fn() -> u32 {\n    return true;\n};\n";
    let alpha = "scope alpha;\n\nconst shared := scope \"example.com/someone/shared@v1.0.0/value\";\n\npub const get := fn() -> u32 {\n    return shared.value();\n};\n";
    let gitmodules = "[submodule \"vendor/example.com/someone/shared\"]\n\tpath = vendor/example.com/someone/shared\n\turl = https://example.com/someone/shared\n";
    let commit = remote.commit_add(
        ALPHA_URL,
        tree(&[
            ("alpha.nl", alpha),
            (".gitmodules", gitmodules),
            ("vendor/example.com/someone/shared/value.nl", broken),
        ]),
    );
    remote.tag_set(ALPHA_URL, "v1.0.0", commit);
    package_importing(remote, BETA_URL, "beta", "example.com/someone/shared@v1.0.0/value");
    let packages =
        [("alpha", "example.com/someone/alpha@v1.0.0/alpha"), ("beta", "example.com/someone/beta@v1.0.0/beta")];
    write(&project.platform, ROOT_SOURCE, &root_of_packages(&packages, None));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the package's broken vendor/ copy is never read: {diagnostics:?}");
    assert_eq!(read(&project.platform, SHARED_VALUE_PATH).as_deref(), Some(SHARED_FIRST), "at the root's vendor/");
    assert_eq!(fetches_of(remote, SHARED_URL), vec![shared], "the shared repository is fetched once");
}

/// Two packages naming different `@`s of a repository the root does not import: the error's one fix inserts the root
/// import, R-291, R-141.
#[test]
fn r291_a_disagreement_s_fix_inserts_the_root_import() {
    let project = project(Seed(0), true);
    let remote = &project.remote;
    shared_tagged(remote, SHARED_FIRST, "v1.0.0");
    shared_tagged(remote, SHARED_SECOND, "v2.0.0");
    package_importing(remote, ALPHA_URL, "alpha", "example.com/someone/shared@v1.0.0/value");
    package_importing(remote, BETA_URL, "beta", "example.com/someone/shared@v2.0.0/value");
    let packages =
        [("alpha", "example.com/someone/alpha@v1.0.0/alpha"), ("beta", "example.com/someone/beta@v1.0.0/beta")];
    write(&project.platform, ROOT_SOURCE, &root_of_packages(&packages, None));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "the disagreement is one error: {diagnostics:?}");
    let edits = diagnostics[0]["edits"].as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "one fix: {diagnostics:?}");
    let inserted = edits[0]["text"].as_str().unwrap_or_default();
    assert!(inserted.contains("scope \"example.com/someone/shared@"), "the fix inserts the root import: {inserted}");
    assert_eq!(edits[0]["span"]["file"].as_str(), Some(ROOT_SOURCE), "into the root file");
}

#[test]
fn r291_the_repository_key_is_the_lowercased_host_and_the_path_the_remote_reports() {
    let project = project(Seed(0), true);
    let remote = &project.remote;
    shared_tagged(remote, SHARED_FIRST, "v1.0.0");
    remote.redirect("https://example.com/SomeOne/shared", SHARED_URL);
    remote.redirect("https://example.com/someone/shared.git", SHARED_URL);
    package_importing(remote, ALPHA_URL, "alpha", "Example.com/SomeOne/shared@v1.0.0/value");
    package_importing(remote, BETA_URL, "beta", "example.com/someone/shared.git@v1.0.0/value");
    let packages =
        [("alpha", "example.com/someone/alpha@v1.0.0/alpha"), ("beta", "example.com/someone/beta@v1.0.0/beta")];
    write(
        &project.platform,
        ROOT_SOURCE,
        &root_of_packages(&packages, Some("example.com/someone/shared@v1.0.0/value")),
    );
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 2), "one repository, a warning per other spelling: {diagnostics:?}");
    assert_eq!(of_severity(&diagnostics, "warning").len(), 2, "both are warnings: {diagnostics:?}");
    assert_eq!(naming(&diagnostics, &["Example.com/SomeOne/shared"]).len(), 1, "the case spelling is named");
    assert_eq!(naming(&diagnostics, &["example.com/someone/shared.git"]).len(), 1, "the .git spelling is named");
    assert_eq!(read(&project.platform, SHARED_VALUE_PATH).as_deref(), Some(SHARED_FIRST), "under the key");
    let checkouts =
        project.platform.files.read_dir(Path::new("/project/vendor/example.com/someone")).unwrap_or_default();
    let expected: Vec<PathBuf> = ["alpha", "beta", "shared"]
        .iter()
        .map(|name| Path::new("/project/vendor/example.com/someone").join(name))
        .collect();
    assert_eq!(checkouts, expected, "one checkout per repository");
    let gitmodules = read(&project.platform, GITMODULES_PATH).expect("the submodules are listed");
    assert_eq!(
        gitmodules.matches("\turl = https://example.com/someone/shared\n").count(),
        1,
        "the key's URL: {gitmodules}"
    );
    assert!(!gitmodules.contains("SomeOne") && !gitmodules.contains("shared.git"), "no other spelling: {gitmodules}");
}

#[test]
fn r291_a_renamed_upstream_is_followed_once_and_the_submodule_records_the_new_url() {
    let project = project(Seed(0), true);
    let commit = engine_tagged(&project.remote, PHYSICS_FIRST, "v1.0.0");
    project.remote.redirect(OLD_ENGINE_URL, ENGINE_URL);
    write(&project.platform, ROOT_SOURCE, &root_importing("example.com/someone/old-engine@v1.0.0/physics"));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 1), "the redirect is followed with one warning: {diagnostics:?}");
    assert_eq!(naming(&diagnostics, &["example.com/someone/old-engine"]).len(), 1, "naming the old import text");
    let gitmodules = read(&project.platform, GITMODULES_PATH).expect("the submodule is listed");
    assert!(gitmodules.contains("\turl = https://example.com/someone/engine\n"), "the new URL: {gitmodules}");
    let fetched: Vec<GitCommit> = project.remote.fetches().into_iter().map(|(_, fetched)| fetched).collect();
    assert_eq!(fetched, vec![commit], "one fetch through the redirect");
    offline(&project.remote);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 1), "the next load warns again offline: {diagnostics:?}");
    assert_eq!(project.remote.fetches().len(), 1, "the redirect was followed once");
}

#[test]
fn r291_a_root_import_without_at_holds_its_recorded_commit_for_every_package() {
    let project = project(Seed(0), true);
    let remote = &project.remote;
    let recorded = remote.commit_add(SHARED_URL, tree(&[("value.nl", SHARED_FIRST)]));
    shared_tagged(remote, SHARED_SECOND, "v2.0.0");
    package_importing(remote, ALPHA_URL, "alpha", "example.com/someone/shared@v2.0.0/value");
    let packages = [("alpha", "example.com/someone/alpha@v1.0.0/alpha")];
    write(&project.platform, ROOT_SOURCE, &root_of_packages(&packages, Some("example.com/someone/shared/value")));
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 1), "the root's recorded commit holds with one warning: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "warning");
    let warned = naming(&diagnostics, &["example.com/someone/alpha", "@v2.0.0"]);
    assert_eq!(warned.len(), 1, "the warning names the import chain and the other @: {diagnostics:?}");
    assert_eq!(
        read(&project.platform, SHARED_VALUE_PATH).as_deref(),
        Some(SHARED_FIRST),
        "the default branch's commit"
    );
    assert_eq!(fetches_of(remote, SHARED_URL), vec![recorded], "fetched once, at the commit the submodule records");
}

#[test]
fn r291_a_package_importing_the_root_back_is_a_cycle_through_the_root_s_checkout() {
    let project = project(Seed(0), true);
    let config =
        format!("[core]\n\trepositoryformatversion = 0\n\tbare = false\n[remote \"origin\"]\n\turl = {GAME_URL}\n");
    write(&project.platform, "/project/.git/config", &config);
    let alpha = "scope alpha;\n\nconst game := scope \"example.com/someone/game@v1.0.0/lib\";\n\npub const get := fn() -> u32 {\n    return game.base();\n};\n";
    let commit = project.remote.commit_add(ALPHA_URL, tree(&[("alpha.nl", alpha)]));
    project.remote.tag_set(ALPHA_URL, "v1.0.0", commit);
    let lib = "scope lib;\n\nconst alpha := scope \"example.com/someone/alpha@v1.0.0/alpha\";\n\npub const base := fn() -> u32 {\n    return 3;\n};\n\npub const doubled := fn() -> u32 {\n    return alpha.get() * 2;\n};\n";
    write(&project.platform, "/project/lib.nl", lib);
    let root =
        "scope main;\n\nconst lib := scope \"lib\";\n\nconst main := fn() {\n    let doubled := lib.doubled();\n};\n";
    write(&project.platform, ROOT_SOURCE, root);
    let (code, diagnostics) = check_at(&project.platform, ROOT_SOURCE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the cycle back into the root checks: {diagnostics:?}");
    assert_eq!(project.remote.fetches(), vec![(ALPHA_URL.to_owned(), commit)], "only the package is fetched");
    let second_clone = files_under(&project.platform, Path::new("/project/vendor/example.com/someone/game"));
    assert_eq!(second_clone, Vec::<PathBuf>::new(), "no second clone of the root");
}

// -------------------------------------------------------------------------------------------------------------- R-306

/// `nya <command>` over a root importing the file at `relative` under `/project`, or under the toolchain's `std/` when
/// it starts with `std/`, and calling its `draw`.
fn import_run(command: &str, relative: &str) -> (u8, Vec<serde_json::Value>) {
    let project = project(Seed(0), true);
    let directory =
        if relative.starts_with("std/") { STD_PATH.strip_suffix("/std").unwrap_or(STD_PATH) } else { PROJECT_PATH };
    let stem = relative.strip_suffix(".nl").expect("a source file");
    let name = Path::new(stem).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    write(
        &project.platform,
        &format!("{directory}/{relative}"),
        &format!("scope {name};\n\npub const draw := fn() {{}};\n"),
    );
    let root = format!(
        "scope main;\n\nconst drawing := scope \"{stem}\";\n\nconst main := fn() {{\n    drawing.draw();\n}};\n"
    );
    write(&project.platform, ROOT_SOURCE, &root);
    nya_json(&project.platform, &[command, ROOT_SOURCE])
}

/// `src/<directory>/f.nl` with the directory's name filling the path from the project root to `length` bytes.
fn path_of_length(length: usize) -> String {
    format!("src/{}/f.nl", "d".repeat(length - "src//f.nl".len()))
}

#[test]
fn r306_a_project_file_breaking_a_name_rule_is_refused_naming_it() {
    let longest = path_of_length(PATH_LENGTH_MAX);
    let too_long = path_of_length(PATH_LENGTH_MAX + 1);
    assert_eq!((longest.len(), too_long.len()), (PATH_LENGTH_MAX, PATH_LENGTH_MAX + 1));
    for accepted in ["src/render_2d.nl", longest.as_str()] {
        let (code, diagnostics) = import_run("check", accepted);
        assert_eq!((code, diagnostics.len()), (0, 0), "{accepted} keeps every rule: {diagnostics:?}");
    }
    for refused in ["src/Render.nl", "src/café.nl", "src/Physics/world.nl", "src/con.nl", "src/com7.nl", &too_long] {
        let (code, diagnostics) = import_run("check", refused);
        let errors = of_severity(&diagnostics, "error");
        assert_eq!((code, naming(&errors, &[refused]).len()), (1, 1), "one error names {refused}: {diagnostics:?}");
    }
}

#[test]
fn r306_the_toolchain_s_std_and_nya_build_refuse_a_name_as_the_project_s_check_does() {
    for (command, refused) in [
        ("check", "std/Render.nl"),
        ("check", "std/con.nl"),
        ("check", "std/Gpu/shader.nl"),
        ("build", "src/Render.nl"),
        ("build", "std/Render.nl"),
    ] {
        let (code, diagnostics) = import_run(command, refused);
        let errors = of_severity(&diagnostics, "error");
        assert_eq!(
            (code, naming(&errors, &[refused]).len()),
            (1, 1),
            "nya {command}: one error names {refused}: {diagnostics:?}"
        );
    }
}

fn layout() -> Layout {
    Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") }
}

fn platform(files: &[(&str, &str)]) -> Platform {
    platform_faulted(files, Faults::NONE)
}

fn platform_faulted(files: &[(&str, &str)], faults: Faults) -> Platform {
    let platform = Platform::simulated(Seed(3), faults);
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

#[test]
fn the_library_is_the_variable_then_beside_the_executable_then_the_checkout() {
    let checkout = Path::new("/checkout/lib");
    let simulated = |variables: Vec<(String, String)>| Platform {
        environment: Arc::new(SimulatedEnvironment::new(Vec::new(), variables, 1)),
        ..Platform::simulated(Seed(0), Faults::NONE)
    };
    let platform = simulated(Vec::new());
    assert_eq!(library_directory(&platform, checkout), checkout);
    platform.files.write(Path::new("/nya/lib/other.so"), b"").expect("the simulated file system writes");
    assert_eq!(library_directory(&platform, checkout), checkout, "a system's `lib/` holds no `std/`");
    platform.files.write(Path::new("/nya/lib/std/io.nl"), b"scope io;\n").expect("the simulated file system writes");
    assert_eq!(library_directory(&platform, checkout), Path::new("/nya/lib"));
    let platform = simulated(vec![(LIBRARY_VARIABLE.to_owned(), "/tests/lib".to_owned())]);
    platform.files.write(Path::new("/nya/lib/std/io.nl"), b"scope io;\n").expect("the simulated file system writes");
    assert_eq!(library_directory(&platform, checkout), Path::new("/tests/lib"));
    let relative = simulated(vec![(LIBRARY_VARIABLE.to_owned(), "tests/lib".to_owned())]);
    let current = relative.environment.current_directory().expect("the simulated current directory");
    let library = library_directory(&relative, checkout);
    let place =
        Projects::new(relative.files.as_ref(), &library).file_place(Path::new("tests/lib/language/core.nl"), &current);
    let FilePlace { directory: project, file: root, .. } = place;
    assert_eq!(
        library.join("language"),
        project,
        "a relative NYA_LIB joins onto the current directory, as a project root does"
    );
    relative.files.write(&root, b"scope core;\n").expect("the simulated file system writes");
    let loaded = load(
        &relative,
        &SimulatedExecutor::new(Seed(9)),
        Layout { library: Library::of_scopes(library, &["std"]), project },
        &root,
        spirv_compile,
    );
    assert_eq!(loaded.files.len(), 1, "the prelude given as the root loads once");
}

#[test]
fn a_file_outside_any_project_resolves_from_its_own_directory() {
    let platform = platform(&[]);
    let root = |file: &str, current: &str| {
        let place = Projects::new(platform.files.as_ref(), Path::new("/toolchain"))
            .file_place(Path::new(file), Path::new(current));
        assert!(!place.is_in_project, "{file}");
        (place.directory, place.file)
    };
    assert_eq!(root("/project/main.nl", "/elsewhere"), (PathBuf::from("/project"), PathBuf::from("/project/main.nl")));
    assert_eq!(root("main.nl", "/current"), (PathBuf::from("/current"), PathBuf::from("/current/main.nl")));
    let nested = (PathBuf::from("/current/game"), PathBuf::from("/current/game/main.nl"));
    assert_eq!(root("game/main.nl", "/current"), nested, "a relative directory joins onto the current one");
    for around in ["./game/main.nl", "../current/game/main.nl", "game/./deep/../main.nl", "/../current/game/main.nl"] {
        assert_eq!(root(around, "/current"), nested, "{around} is the same file by one path");
    }
}

#[test]
fn a_std_file_reached_through_dots_loads_once() {
    let checkout = Path::new("/checkout/crates/../lib");
    let cases = [
        ("../lib3", "../lib3/language/core.nl"),
        ("..", "../language/core.nl"),
        ("", "../checkout/./lib/language/core.nl"),
    ];
    for (variable, named) in cases {
        let variables = vec![(LIBRARY_VARIABLE.to_owned(), variable.to_owned())];
        let environment = Arc::new(SimulatedEnvironment::new(Vec::new(), variables, 1));
        let platform = Platform { environment, ..platform(&[]) };
        let current = platform.environment.current_directory().expect("the simulated current directory");
        let library = library_directory(&platform, checkout);
        let place = Projects::new(platform.files.as_ref(), &library).file_place(Path::new(named), &current);
        let FilePlace { directory: project, file: root, .. } = place;
        platform.files.write(&root, b"scope core;\n").expect("the simulated file system writes");
        assert_eq!(library.join("language"), project, "NYA_LIB={variable:?} and {named} name one directory");
        let loaded = load(
            &platform,
            &SimulatedExecutor::new(Seed(12)),
            Layout { library: Library::of_scopes(library, &["std"]), project },
            &root,
            spirv_compile,
        );
        assert_eq!(loaded.files.len(), 1, "{named} under NYA_LIB={variable:?} loads once");
    }
}

/// A file system where `/current/link` leads to `/real/directory` and `/current/dangling` to nothing.
struct Linked(Arc<dyn FileSystem>);

impl FileSystem for Linked {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        self.0.read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.0.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.0.entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        let is_link = [Path::new("/current/link"), Path::new("/current/dangling")].contains(&path);
        if is_link { Some(EntryKind::Symlink) } else { self.0.entry_kind(path) }
    }

    fn exists(&self, path: &Path) -> bool {
        self.0.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.0.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.0.rename(from, to)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        match path.to_str() {
            Some("/current/link") => Ok(PathBuf::from("/real/directory")),
            _ => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    }
}

/// `..` after a symbolic link is the parent of the directory the link leads to, as the operating system reads it.
#[test]
fn a_parent_of_a_linked_directory_is_its_target_s() {
    let files = Linked(platform(&[]).files);
    let projects = Projects::new(&files, Path::new("/toolchain"));
    let root = |file: &str| projects.file_place(Path::new(file), Path::new("/current")).file;
    assert_eq!(root("link/../main.nl"), Path::new("/real/main.nl"));
    assert_eq!(root("link/deep/../main.nl"), Path::new("/current/link/main.nl"), "a link passed through stays");
    assert_eq!(root("dangling/../main.nl"), Path::new("/current/main.nl"), "a link to nothing has no other parent");
}

#[test]
fn a_bare_root_named_back_by_an_import_loads_once() {
    let platform = platform(&[
        ("/current/main.nl", "const a := scope \"a\";\n"),
        ("/current/a.nl", "scope a;\nconst main := scope \"main\";\n"),
    ]);
    let place = Projects::new(platform.files.as_ref(), Path::new("/toolchain"))
        .file_place(Path::new("main.nl"), Path::new("/current"));
    let FilePlace { directory: project, file: root, .. } = place;
    let layout = Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project };
    let loaded = load(&platform, &SimulatedExecutor::new(Seed(4)), layout, &root, spirv_compile);
    assert_eq!(loaded.files.len(), 2, "the cycle back to the root names the root's own path");
    let diagnostics: Vec<Code> = loaded
        .database
        .files()
        .iter()
        .flat_map(|&file| loaded.diagnostics(file))
        .map(|diagnostic| diagnostic.code)
        .collect();
    assert_eq!(diagnostics, [Code::MissingScopeLine], "the root's one mistake is reported once");
}

/// A held program that gains an import loads its files as a first load does: in the jobs of its batches, each parsed
/// once, and the hold after it reads no tree.
#[test]
fn a_held_program_loads_added_files_in_batches_and_parses_each_once() {
    const ADDED: usize = 10;
    let mut files: Vec<(String, String)> = (0..ADDED)
        .map(|index| (format!("/project/part_{index}.nl"), format!("scope part_{index};\nconst value := {index};\n")))
        .collect();
    let imports: String = (0..ADDED).map(|index| format!("const part_{index} := scope \"part_{index}\";\n")).collect();
    files.push(("/project/main.nl".to_owned(), "scope main;\n".to_owned()));
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let platform = platform(&borrowed);
    let executor = ThreadExecutor::new(3);
    let threads = executor.thread_count() as u64;
    let mut loaded = load(&platform, &executor, layout(), Path::new("/project/main.nl"), spirv_compile);
    loaded.database.precedence_hold();
    let edited = SourceText::read(format!("scope main;\n{imports}").into_bytes());
    loaded.database.apply_edit(&[PathBuf::from("/project/main.nl")], vec![edited]);
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    loaded.refresh(&platform, &executor);
    loaded.database.precedence_hold();
    let trace = session.end();
    assert_eq!(loaded.files.len(), ADDED + 1);
    let spans = trace.events.iter().filter(|event| event.kind == EventKind::SpanBegin);
    let parses = spans.filter(|event| trace.name(event) == "file_parse").count();
    assert_eq!(parses, ADDED, "each added file parses once");
    let peak = loaded.database.trees_peak();
    assert!(peak.trees <= 2 * threads, "{peak:?} at {threads} threads");
}

#[test]
fn a_load_holds_at_most_the_lru_and_one_batch_of_trees() {
    let mut files: Vec<(String, String)> = (0..10)
        .map(|index| (format!("/project/part_{index}.nl"), format!("scope part_{index};\nconst value := {index};\n")))
        .collect();
    let imports: String = (0..10).map(|index| format!("const part_{index} := scope \"part_{index}\";\n")).collect();
    files.push(("/project/main.nl".to_owned(), format!("scope main;\n{imports}")));
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let platform = platform(&borrowed);
    let executors: [Box<dyn Executor>; 2] =
        [Box::new(SimulatedExecutor::new(Seed(6))), Box::new(ThreadExecutor::new(3))];
    for executor in executors {
        let threads = executor.thread_count() as u64;
        let session =
            session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
        let loaded = load(&platform, executor.as_ref(), layout(), Path::new("/project/main.nl"), spirv_compile);
        let trace = session.end();
        assert_eq!(loaded.files.len(), 11);
        let held = loaded.database.trees_held();
        assert!(held.trees <= threads, "{held:?} after the load at {threads} threads");
        let peak = loaded.database.trees_peak();
        assert!(peak.trees <= 2 * threads && peak.trees >= threads.min(10), "{peak:?} at {threads} threads");
        assert!(peak.bytes >= held.bytes && held.bytes > 0, "{peak:?} against {held:?}");
        let parses = trace
            .events
            .iter()
            .filter(|event| event.kind == EventKind::SpanBegin && trace.name(event) == "file_parse")
            .count();
        assert_eq!(parses, loaded.files.len(), "each file parses once at {threads} threads");
        let counter = |name: &str| -> Vec<u64> {
            trace
                .events
                .iter()
                .filter(|event| event.kind == EventKind::Counter && trace.name(event) == name)
                .map(|event| event.arguments[0])
                .collect()
        };
        assert_eq!(counter("load.trees_peak"), [peak.trees]);
        assert_eq!(counter("load.tree_bytes_peak"), [peak.bytes]);
        assert_eq!(counter("load.cache_hits"), [0], "a load asks each query of a file once");
        loaded.database.file_diagnostics(loaded.files[0].file);
        assert_eq!(loaded.database.cache_hits(), 1, "a second ask is a memo hit");
    }
}

#[test]
fn load_follows_imports_to_a_fixpoint_once_each() {
    let platform = platform(&[
        ("/project/main.nl", "scope main;\nconst a := scope \"a\";\nconst io := scope \"std/io\";\n"),
        (
            "/project/a.nl",
            "scope a;\nconst main := scope \"main\";\nconst io := scope \"std/io\";\nconst gone := io.gone;\n",
        ),
        (
            "/toolchain/std/io.nl",
            "scope io;\npub const gone := scope \"std/gone\";\nconst again := scope \"std/gone\";\n",
        ),
    ]);
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(5)), layout(), Path::new("/project/main.nl"), spirv_compile);
    let order: Vec<(&Path, u32)> =
        loaded.files.iter().map(|loaded_file| (loaded.database.path(loaded_file.file), loaded_file.round)).collect();
    assert_eq!(
        order,
        [(Path::new("/project/main.nl"), 0), (Path::new("/project/a.nl"), 1), (Path::new("/toolchain/std/io.nl"), 1)]
    );
    assert_eq!(loaded.imports_refused.len(), 2, "each import of a missing path is refused");
    let [reported] = loaded.imports_reported()[..] else { panic!("a missing path is reported once") };
    assert_eq!(loaded.database.path(reported.file), Path::new("/toolchain/std/io.nl"));
    assert_eq!(reported.diagnostic.code, Code::ImportUnresolved);
    assert!(reported.diagnostic.message.contains("/toolchain/std/gone.nl"), "{}", reported.diagnostic.message);
    assert_eq!(loaded.diagnostics(reported.file).len(), 1);
}

/// A program followed again over the database it has equals a fresh load, whatever its files named before, and reads
/// only the files it does not hold.
#[test]
fn a_program_followed_again_equals_a_fresh_load() {
    let main = Path::new("/project/main.nl");
    let source = |imports: &[&str]| {
        let lines = imports.iter().enumerate();
        let lines = lines.map(|(index, path)| format!("const i{index} := scope \"{path}\";\n"));
        format!("scope main;\n{}", lines.collect::<String>())
    };
    let files = [
        ("/project/main.nl", "scope main;\n"),
        ("/project/a.nl", "scope a;\nconst b := scope \"b\";\n"),
        ("/project/b.nl", "scope b;\nconst main := scope \"main\";\nconst x := ;\n"),
        ("/project/c.nl", "scope c;\nconst gone := scope \"gone\";\n"),
    ];
    let executor = SimulatedExecutor::new(Seed(3));
    let shown = |loaded: &Loaded| {
        let files = loaded.files.iter().map(|each| (loaded.database.path(each.file).to_path_buf(), each.round));
        let held: Vec<PathBuf> =
            loaded.database.files().iter().map(|&file| loaded.database.path(file).to_path_buf()).collect();
        let diagnostics = loaded.database.files().iter().map(|&file| loaded.file_check(file).0);
        (files.collect::<Vec<_>>(), held, diagnostics.collect::<Vec<_>>())
    };
    let platform = platform(&files);
    let mut followed = load(&platform, &executor, layout(), main, spirv_compile);
    let held = followed.database.file(main);
    for imports in [&["a"][..], &["c", "a"], &["c"], &["gone", "a/../b"], &[], &["b", "c"], &["a"]] {
        let text = source(imports);
        platform.files.write(main, text.as_bytes()).expect("the simulated file system writes");
        followed.database.apply_edit(&[main.to_path_buf()], vec![SourceText::read(text.into_bytes())]);
        followed.refresh(&platform, &executor);
        assert_eq!(shown(&followed), shown(&load(&platform, &executor, layout(), main, spirv_compile)), "{imports:?}");
        assert_eq!(followed.database.file(main), held, "a file keeps its input");
    }
    platform.files.write(Path::new("/project/b.nl"), b"scope b;\n").expect("the simulated file system writes");
    let before = shown(&followed);
    followed.refresh(&platform, &executor);
    assert_eq!(shown(&followed), before, "a file it holds is not read again");
}

/// What the names of an outlined file have wrong is kept between edits, so an edit of each thing it is found from
/// leaves what a fresh load finds. In the first program only the cases of `held.nl` reach a kept answer, since an edit
/// of the toolchain's files forgets which names were clean: a field's wrong default reaches that of
/// `outlined_diagnostics`, and two functions of one signature that of `outlined_duplicate`. No edit can change that of
/// `name_diagnostics`: only a file whose scope path stands below that of `std` or `language`, R-025, takes the symbol
/// of a member, and a program that holds one forgets at every edit. The other programs hold one, and an edit there
/// brings such a mistake while it takes the program's last use of the name.
#[test]
fn names_of_std_kept_between_edits_equal_a_fresh_load() {
    const PARTS: &str = "/toolchain/std/parts.nl";
    const INNER: &str = "/toolchain/std/inner.nl";
    const PRELUDE: &str = "/toolchain/language/core.nl";
    const MAIN: &str = "/project/main.nl";
    const HELD: &str = "/project/held.nl";
    const BELOW_PARTS: &str = "/project/std.parts.Point.nl";
    const BELOW_PRELUDE: &str = "/project/language.core.RangeFrom.nl";
    let parts = "scope parts;\nconst inner := scope \"std/inner\";\nconst held := scope \"held\";\n\
                 pub const Point := struct { held: inner.Inner; };\n\
                 pub const Point.area := fn(point: *Point) -> u8 { return 1; };\n\
                 pub const Point.size := fn(point: *Point, count: u16) -> u8 { return 1; };\n\
                 pub const Box := struct { held: held.Held; count: u8 = held.START; };\n\
                 pub const read := fn(value: *held.Held) -> u8 { return 1; };\n\
                 pub const read := fn(count: *u16) -> u8 { return 2; };\n\
                 pub const grown := fn(count: u8) -> u8 { return count; };\n";
    let inner = "scope inner;\nconst parts := scope \"std/parts\";\npub const Inner := struct { count: u8; };\n";
    let held = "scope held;\nconst parts := scope \"std/parts\";\npub const Held := struct { count: u8; };\n\
                pub const Count := u8;\npub const START := 1;\n\
                pub const use_it := fn(point: *parts.Point) -> u8 { return point.size(1); };\n";
    let main = |number: usize| {
        format!(
            "scope main;\nconst parts := scope \"std/parts\";\n\
             pub const f := fn(point: *parts.Point, box: *parts.Box) -> u8 {{\n    \
             return parts.grown({number}) + point.area() + parts.read(&box.held);\n}};\n"
        )
    };
    let below_parts = "scope main;\nconst parts := scope \"std/parts\";\nconst held := scope \"held\";\n\
                       pub const size := fn(point: *parts.Point, count: held.Count) -> u8 { return 2; };\n\
                       pub const f := fn(point: *parts.Point) -> u8 { return held.use_it(point) + point.area(); };\n";
    let below_prelude = "scope main;\npub const f := fn() {\n    for _ in u8.(1).. {}\n};\n";
    let platform = platform_with_std(Seed(0));
    let write = |path: &str, text: &str| {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    };
    for (path, text) in [
        (PARTS, parts),
        (INNER, inner),
        (HELD, held),
        (MAIN, &main(0)),
        (BELOW_PARTS, below_parts),
        (BELOW_PRELUDE, below_prelude),
    ] {
        write(path, text);
    }
    let prelude = platform.files.read(Path::new(PRELUDE)).expect("the simulated file system reads");
    let prelude = String::from_utf8(prelude).expect("a source is text");

    // Two databases number the same files in the order that each met them, so a span is shown by its file's path.
    let shown = |loaded: &Loaded| -> Vec<String> {
        let mut shown = Vec::new();
        for &file in loaded.database.files() {
            for found in loaded.file_check(file).0 {
                let own = loaded.database.path(file).display();
                shown.push(format!("{own}: {} {}", found.code, found.message));
                for label in &found.labels {
                    let named = loaded.database.path(loaded.database.diagnostic_file(file, label.span.file)).display();
                    shown.push(format!("    {named} {}..{}: {}", label.span.start, label.span.end, label.text));
                }
            }
        }
        shown
    };
    let executor = SimulatedExecutor::new(Seed(3));
    let load_fresh = |root: &str| {
        let loaded = load(&platform, &executor, layout(), Path::new(root), spirv_compile);
        shown(&loaded)
    };
    let load_held = |root: &str| {
        let mut loaded = load(&platform, &executor, layout(), Path::new(root), spirv_compile);
        loaded.database.precedence_hold();
        loaded
    };
    let edit = |edited: &mut Loaded, path: &str, text: &str| {
        write(path, text);
        edited.database.apply_edit(&[PathBuf::from(path)], vec![SourceText::read(text.as_bytes().to_vec())]);
        edited.refresh(&platform, &executor);
        edited.database.precedence_hold();
        shown(edited)
    };

    let mut edited = load_held(MAIN);
    let grown = parts.lines().last().unwrap_or_default();
    let point = "pub const Point := struct { };\n";
    for (code, path, whole, broken) in [
        (Code::NeedsItself, INNER, inner, inner.replace("count: u8", "count: parts.Point")),
        (Code::NameTaken, PARTS, parts, format!("{parts}{grown}\n")),
        (Code::NameTaken, PARTS, parts, format!("{parts}{point}")),
        (Code::NeedsItself, HELD, held, held.replace("count: u8", "count: parts.Box")),
        (Code::TypeMismatch, HELD, held, held.replace("START := 1", "START := \"one\"")),
        (Code::NameTaken, HELD, held, held.replace("struct { count: u8; }", "u16")),
        (Code::NameTaken, PRELUDE, &prelude, format!("{prelude}\n{point}")),
    ] {
        for number in 1..4 {
            assert_eq!(edit(&mut edited, MAIN, &main(number)), Vec::<String>::new(), "before {broken}");
        }
        let found = edit(&mut edited, path, &broken);
        assert!(found.iter().any(|line| line.contains(&code.to_string())), "{code} in {broken}: {found:#?}");
        assert_eq!(found, load_fresh(MAIN), "{broken}");
        assert_eq!(edit(&mut edited, path, whole), load_fresh(MAIN), "after {broken}");
    }

    let area = "pub const area := fn(point: *parts.Point) -> u8 { return 2; };\n";
    let walk = "pub const walk := fn(range: RangeFrom($T)) -> RangeFrom(T) requires T: Integer { return range; };\n";
    let area_taken = format!("{below_parts}{area}");
    let area_unread = area_taken.replace(" + point.area()", "");
    let size_taken = held.replace("Count := u8", "Count := u16");
    let size_unread = size_taken.replace("point.size(1)", "1");
    let walk_taken = format!("{below_prelude}{walk}");
    let walk_unread = walk_taken.replace("for _ in u8.(1).. {}", "");
    for (root, path, whole, taken, unread) in [
        (BELOW_PARTS, BELOW_PARTS, below_parts, area_taken, area_unread),
        (BELOW_PARTS, HELD, held, size_taken, size_unread),
        (BELOW_PRELUDE, BELOW_PRELUDE, below_prelude, walk_taken, walk_unread),
    ] {
        let mut edited = load_held(root);
        assert_eq!(shown(&edited), Vec::<String>::new(), "{whole}");
        let found = edit(&mut edited, path, &taken);
        assert!(found.iter().any(|line| line.contains(&Code::SymbolTaken.to_string())), "{taken}: {found:#?}");
        assert_eq!(found, load_fresh(root), "{taken}");
        assert_eq!(edit(&mut edited, path, whole), Vec::<String>::new(), "after {taken}");
        assert_ne!(taken, unread, "the edit drops the use");
        assert_eq!(edit(&mut edited, path, &unread), Vec::<String>::new(), "{unread}");
        assert_eq!(load_fresh(root), Vec::<String>::new(), "{unread}");
        assert_eq!(edit(&mut edited, path, whole), Vec::<String>::new(), "after {unread}");
    }
}

#[test]
fn a_root_that_does_not_read_is_its_one_diagnostic() {
    let faults = Faults::NONE.with(FaultKind::ReadError, 1000);
    let platform = platform_faulted(&[("/project/main.nl", "scope main;\nconst a := scope \"a\";\n")], faults);
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(1)), layout(), Path::new("/project/main.nl"), spirv_compile);
    session.end();
    assert_eq!(loaded.files.len(), 1, "a file that did not read imports nothing");
    let root = loaded.files[0].file;
    assert!(matches!(loaded.database.text(root), SourceText::Failed(_)));
    let diagnostics = loaded.diagnostics(root);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, Code::ReadFailed);
    assert!(diagnostics[0].message.contains("/project/main.nl"), "{}", diagnostics[0].message);
}

/// A file system whose reads of one path fail with an OS error other than a missing file, and whose `exists` says no
/// for it, as a stat failing with that error does.
struct Refusing {
    files: Arc<dyn FileSystem>,
    refused: PathBuf,
}

impl FileSystem for Refusing {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        if path == self.refused {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        self.files.read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.files.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.files.entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.files.entry_kind(path)
    }

    fn exists(&self, path: &Path) -> bool {
        path != self.refused && self.files.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.files.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.files.rename(from, to)
    }
}

#[test]
fn an_import_that_does_not_read_carries_its_os_error() {
    let simulated = platform(&[
        (
            "/project/main.nl",
            "scope main;
const a := scope \"a\";
const b := scope \"b\";
",
        ),
        (
            "/project/a.nl",
            "scope a;
",
        ),
    ]);
    let refusing = Refusing { files: simulated.files.clone(), refused: PathBuf::from("/project/a.nl") };
    let platform = Platform { files: Arc::new(refusing), ..simulated };
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(7)), layout(), Path::new("/project/main.nl"), spirv_compile);
    let refused = loaded.database.file(Path::new("/project/a.nl")).expect("a file that exists is loaded");
    let diagnostics = loaded.diagnostics(refused);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, Code::ReadFailed);
    let denied = io::Error::from(io::ErrorKind::PermissionDenied).to_string();
    assert!(diagnostics[0].message.contains(&denied), "{} carries {denied:?}", diagnostics[0].message);
    assert_eq!(loaded.database.file(Path::new("/project/b.nl")), None, "a missing file is no input");
    let main = loaded.files[0].file;
    let codes: Vec<Code> = loaded.diagnostics(main).iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::ImportUnresolved], "a missing file is its import's diagnostic");
}

/// A file system whose first read of one path finds nothing, though `exists` said yes: the file vanished between.
struct Vanishing {
    files: Arc<dyn FileSystem>,
    path: PathBuf,
    vanished: AtomicUsize,
    times: usize,
}

impl FileSystem for Vanishing {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        if path == self.path && self.vanished.fetch_add(1, Ordering::Relaxed) < self.times {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        self.files.read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.files.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.files.entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.files.entry_kind(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.files.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.files.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.files.rename(from, to)
    }
}

#[test]
fn a_prelude_that_vanished_is_missed_where_it_is_imported() {
    const CORE: &str = "/toolchain/language/core.nl";
    let main = "scope main;\nconst core := scope \"language/core\";\nconst LIMIT := 2;\n";
    let load_after = |times: usize| {
        let simulated = platform(&[("/project/main.nl", main), (CORE, "scope core;\n")]);
        let path = PathBuf::from(CORE);
        let files = Vanishing { files: simulated.files.clone(), path, vanished: AtomicUsize::new(0), times };
        let platform = Platform { files: Arc::new(files), ..simulated };
        load(&platform, &SimulatedExecutor::new(Seed(10)), layout(), Path::new("/project/main.nl"), spirv_compile)
    };
    let gone = load_after(2);
    let diagnostics = gone.diagnostics(gone.files[0].file);
    let codes: Vec<Code> = diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::ImportUnresolved], "the import that names the vanished prelude is its one report, R-380");
    let back = load_after(1);
    assert_eq!(back.files.len(), 2, "a prelude back by the import's read loads");
    assert!(back.imports_refused.is_empty());
}

#[test]
fn a_prelude_that_vanished_as_the_root_is_a_failed_read() {
    const CORE: &str = "/toolchain/language/core.nl";
    let simulated = platform(&[(CORE, "scope core;\n")]);
    let path = PathBuf::from(CORE);
    let files = Vanishing { files: simulated.files.clone(), path, vanished: AtomicUsize::new(0), times: 1 };
    let platform = Platform { files: Arc::new(files), ..simulated };
    let layout = Layout {
        library: Library::of_scopes("/toolchain", &["engine", "std"]),
        project: PathBuf::from("/toolchain/std"),
    };
    let loaded = load(&platform, &SimulatedExecutor::new(Seed(11)), layout, Path::new(CORE), spirv_compile);
    assert_eq!(loaded.files.len(), 1, "the root stays in the program");
    let codes: Vec<Code> = loaded.diagnostics(loaded.files[0].file).iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::ReadFailed], "one diagnostic, R-380");
}

#[test]
fn a_directory_s_scope_loads_its_index_or_its_files() {
    let platform = platform(&[
        ("/project/main.nl", "scope main;\nconst game := scope \"game\";\n"),
        ("/project/game/world.nl", "scope world;\nconst shapes := scope \"game/shapes\";\n"),
        ("/project/game/shapes/index.nl", "scope shapes;\n"),
        ("/project/game/shapes/skipped.nl", "scope skipped;\n"),
        ("/project/game/deep/inner.nl", "scope inner;\n"),
        ("/project/game/.hidden/inner.nl", "scope inner;\n"),
        ("/project/game/notes.txt", "none"),
    ]);
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(8)), layout(), Path::new("/project/main.nl"), spirv_compile);
    assert!(loaded.imports_refused.is_empty(), "{:?}", loaded.imports_refused);
    let mut paths: Vec<String> =
        loaded.files.iter().map(|file| loaded.database.path(file.file).to_string_lossy().into_owned()).collect();
    paths.sort();
    let wanted = ["game/deep/inner.nl", "game/shapes/index.nl", "game/world.nl", "main.nl"]
        .map(|path| format!("/project/{path}"));
    assert_eq!(paths, wanted);
}

/// A file system on which the named paths are symbolic links, what they lead to written at both places, and which, as a
/// real one does, reads a path through a file as `NotADirectory`.
struct LinkedFiles {
    inner: Arc<dyn FileSystem>,
    links: Vec<PathBuf>,
}

impl FileSystem for LinkedFiles {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        match path.ancestors().skip(1).any(|parent| self.inner.read(parent).is_ok()) {
            true => Err(io::Error::from(io::ErrorKind::NotADirectory)),
            false => self.inner.read_into(path, bytes),
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let mut entries = self.inner.entries(path)?;
        entries
            .iter_mut()
            .filter(|entry| self.links.contains(&entry.path))
            .for_each(|link| link.kind = EntryKind::Symlink);
        Ok(entries)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        let is_link = self.links.iter().any(|link| link == path);
        if is_link { Some(EntryKind::Symlink) } else { self.inner.entry_kind(path) }
    }

    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.inner.rename(from, to)
    }
}

/// What a directory's scope holds is the directory's alone: a link in it is no part of it, whether or not an import
/// names the link by its own path, a linked `index.nl` among them.
#[test]
fn a_link_in_a_directory_is_no_part_of_its_scope_whatever_else_is_imported() {
    let real = "scope real;\npub const K: u32 = 1;\n";
    let index = "scope index;\npub const REAL: u32 = 2;\n";
    let files = [
        ("/project/d/real.nl", real),
        ("/project/d/link.nl", real),
        ("/project/d/linked/other.nl", "scope other;\npub const K: u32 = 1;\n"),
        ("/project/d/index.nl", index),
    ];
    let links = ["/project/d/link.nl", "/project/d/linked", "/project/d/index.nl"].map(PathBuf::from).to_vec();
    let run = |source: &str| {
        let platform = platform_with_std(Seed(0));
        for (path, text) in files.iter().copied().chain([("/project/main.nl", source)]) {
            platform.files.write(Path::new(path), text.as_bytes()).expect("a write");
        }
        let linked = Arc::new(LinkedFiles { inner: platform.files.clone(), links: links.clone() });
        nya_json(&Platform { files: linked, ..platform }, &["check", "/project/main.nl"])
    };
    let used = "const d := scope \"d\";\nconst f := fn() -> u32 { return d.real.K; };\n";
    let hidden = "const d := scope \"d\";\nconst f := fn() -> u32 { return d.linked.other.K; };\n";
    let imports = "const l := scope \"d/link\";\nconst e := scope \"d/linked\";\nconst i := scope \"d/index\";\n";
    for before in ["", imports] {
        let (code, diagnostics) = run(&format!("scope main;\n{before}{used}"));
        assert_eq!((code, diagnostics.len()), (0, 0), "{before}: {diagnostics:?}");
        let (code, diagnostics) = run(&format!("scope main;\n{before}{hidden}"));
        assert_eq!((code, diagnostics.len()), (1, 1), "{before}: {diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], "N0008");
    }
}

#[test]
fn a_path_through_a_file_is_an_error_at_its_import() {
    let platform =
        platform(&[("/project/main.nl", "scope main;\nconst g := scope \"a/b\";\n"), ("/project/a", "text")]);
    let files = Arc::new(LinkedFiles { inner: platform.files.clone(), links: Vec::new() });
    let platform = Platform { files, ..platform };
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(8)), layout(), Path::new("/project/main.nl"), spirv_compile);
    let [RefusedImport { diagnostic, .. }] = &loaded.imports_refused[..] else {
        panic!("{:?}", loaded.imports_refused)
    };
    assert_eq!(diagnostic.code, Code::ImportUnresolved);
    assert_eq!(loaded.files.len(), 1, "no file of the path is loaded");
}

/// `nya bind` writes interfaces, which P5 imports, R-086: the error of one names the file that stands there.
#[test]
fn an_import_of_an_interface_names_it_and_its_phase() {
    let main = "scope main;\nconst callee := scope \"vendor/callee\";\n";
    let platform = platform(&[("/project/main.nl", main), ("/project/vendor/callee.ni", "scope callee;\n")]);
    let loaded =
        load(&platform, &SimulatedExecutor::new(Seed(8)), layout(), Path::new("/project/main.nl"), spirv_compile);
    let [RefusedImport { diagnostic, .. }] = &loaded.imports_refused[..] else {
        panic!("{:?}", loaded.imports_refused)
    };
    assert_eq!(diagnostic.code, Code::ImportUnresolved);
    let told = "`vendor/callee` is the interface `/project/vendor/callee.ni`, whose import is not supported yet: P5";
    assert_eq!(diagnostic.message, told);
}

#[test]
fn a_directory_that_does_not_list_is_one_error_with_its_cause() {
    let sources = [
        ("/project/main.nl", "scope main;\nconst game := scope \"game\";\n"),
        ("/project/game/deep/inner.nl", "scope inner;\n"),
    ];
    for unread in ["/project/game", "/project/game/deep"] {
        let platform = platform(&sources);
        platform.faults.paths_fail(vec![PathBuf::from(unread)]);
        let loaded =
            load(&platform, &SimulatedExecutor::new(Seed(8)), layout(), Path::new("/project/main.nl"), spirv_compile);
        let [RefusedImport { diagnostic, .. }] = &loaded.imports_refused[..] else {
            panic!("{:?}", loaded.imports_refused)
        };
        assert_eq!(diagnostic.message, "`game` names a directory that does not read");
        assert!(format!("{:?}", diagnostic.notes).contains(&format!("`{unread}`: ")), "{:?}", diagnostic.notes);
    }
}

#[test]
fn a_library_that_does_not_list_is_an_error_at_each_import_but_stds() {
    let main = "scope main;\nconst io := scope \"std/io\";\nconst window := scope \"engine/window\";\n";
    let sources = [
        ("/project/main.nl", main),
        ("/toolchain/language/core.nl", "scope core;\n"),
        ("/toolchain/std/io.nl", "scope io;\n"),
        ("/toolchain/engine/window.nl", "scope window;\n"),
    ];
    let listed = |failing: Option<&str>, root: &str| {
        let platform = platform(&sources);
        platform.faults.paths_fail(failing.map(PathBuf::from).into_iter().collect());
        let library = Library::listed(platform.files.as_ref(), PathBuf::from(root));
        let layout = Layout { library: library.clone(), project: PathBuf::from("/project") };
        (
            library,
            load(&platform, &SimulatedExecutor::new(Seed(8)), layout, Path::new("/project/main.nl"), spirv_compile),
        )
    };
    let (library, loaded) = listed(None, "/toolchain");
    assert_eq!(library, Library::of_scopes("/toolchain", &["engine", "language", "std"]));
    assert!(loaded.imports_refused.is_empty(), "{:?}", loaded.imports_refused);
    for unread in ["/toolchain", "/toolchain/engine"] {
        let (_, loaded) = listed(Some(unread), "/toolchain");
        let [RefusedImport { diagnostic, .. }] = &loaded.imports_refused[..] else {
            panic!("{:?}", loaded.imports_refused)
        };
        assert_eq!(diagnostic.message, "`engine/window` names a directory that does not read");
        assert!(format!("{:?}", diagnostic.notes).contains(&format!("`{unread}`: ")), "{:?}", diagnostic.notes);
    }
    let (library, _) = listed(None, "/absent");
    assert_eq!(library, Library::of_scopes("/absent", &[]), "an absent `lib/` has no scopes and is no failed read");
}

#[test]
fn a_crashed_job_resumes_its_panic_after_the_round() {
    let platform = platform(&[("/project/main.nl", "scope main;\n")]);
    let session = session_begin(SessionOptions {
        clock: platform.clock.clone(),
        fault_probe: Some(FaultProbe::Panic("file_summary".to_owned())),
        log_level: Level::Error,
    });
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        load(&platform, &SimulatedExecutor::new(Seed(2)), layout(), Path::new("/project/main.nl"), spirv_compile)
    }));
    session.end();
    let payload = crashed.err().expect("the fault at file_summary ends the load");
    let message = harness::sim::panic_message(payload.as_ref()).unwrap_or_default();
    assert!(message.contains("fault injected at probe file_summary"), "{message:?}");
}

#[test]
fn every_schedule_loads_the_same_files_in_the_same_order() {
    let files: Vec<(String, String)> = (0..6)
        .map(|index| {
            let next = (index + 1) % 6;
            (
                format!("/project/part_{index}.nl"),
                format!("scope part_{index};\nconst next := scope \"part_{next}\";\n"),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let platform = platform(&borrowed);
    let order = |seed: u64| -> Vec<(PathBuf, u32)> {
        let loaded = load(
            &platform,
            &SimulatedExecutor::new(Seed(seed)),
            layout(),
            Path::new("/project/part_0.nl"),
            spirv_compile,
        );
        loaded
            .files
            .iter()
            .map(|loaded_file| (loaded.database.path(loaded_file.file).to_path_buf(), loaded_file.round))
            .collect()
    };
    let reference = order(0);
    assert_eq!(reference.len(), 6, "a cycle of imports loads each file once");
    for seed in 1..32 {
        assert_eq!(order(seed), reference, "schedule {seed}");
    }
}

/// A loaded program as values that name no id of its database: its files in load order, each directory's scopes, and
/// every diagnostic with the text its spans cover, beside the first form of a later phase of each file.
fn loaded_describe(loaded: &Loaded) -> Vec<String> {
    let database = &loaded.database;
    let mut lines: Vec<String> = loaded
        .files
        .iter()
        .map(|file| format!("{} round {}", database.path(file.file).display(), file.round))
        .collect();
    lines.extend(database.directory_names().iter().map(|directory| format!("{directory:?}")));
    for &file in database.files() {
        let (diagnostics, form) = loaded.file_check(file);
        lines.extend(form.map(|form| format!("{} awaits {}", database.path(file).display(), form.0)));
        for diagnostic in diagnostics {
            let places: Vec<String> = diagnostic
                .labels
                .iter()
                .map(|label| {
                    let at = database.diagnostic_file(file, label.span.file);
                    format!("{}:{}..{}", database.path(at).display(), label.span.start, label.span.end)
                })
                .collect();
            lines.push(format!("{:?} {} {places:?} {:?}", diagnostic.code, diagnostic.message, diagnostic.notes));
        }
    }
    lines
}

const REFRESH_MAIN: &str = "scope main;

const game := scope \"game\";
const world := scope \"game/world\";
const shapes := scope \"game/shapes\";

const total := fn() -> u32 {
    return game.world.SIZE + game.shapes.round.SIZE + world.SIZE + shapes.round.SIZE;
};
";

/// Every place an import of `REFRESH_MAIN` looks at: what stands there, or not, is what an edit changes.
const REFRESH_PATHS: &[(&str, &str)] = &[
    ("/project/game/world.nl", "world"),
    ("/project/game/sky.nl", "sky"),
    ("/project/game/second.nl", "world"),
    ("/project/game/index.nl", "game"),
    ("/project/game/shapes/round.nl", "round"),
    ("/project/game/shapes/index.nl", "shapes"),
    ("/project/game/shapes.nl", "shapes"),
    ("/project/game.nl", "game"),
];

/// A program whose files come and go between refreshes, some failing to read in one, is after each the one a fresh load
/// gives.
#[test]
fn a_refreshed_program_is_the_one_a_fresh_load_gives() {
    let test =
        SeededTest { target: "frontend", name: "a_refreshed_program_is_the_one_a_fresh_load_gives", seeds_full: 100 };
    let all = seeds_pick(&test, Platform::real().environment.as_ref()).len() as u64 >= test.seeds_full;
    let mut sizes: BTreeSet<usize> = BTreeSet::new();
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let platform = platform(&[("/project/main.nl", REFRESH_MAIN)]);
        let root = Path::new("/project/main.nl");
        let mut loaded = load(&platform, &SimulatedExecutor::new(seed), layout(), root, spirv_compile);
        for step in 0..12 {
            for _ in 0..=random.below(2) {
                let (path, scope) = REFRESH_PATHS[random.below(REFRESH_PATHS.len() as u64) as usize];
                let path = Path::new(path);
                let edited = match platform.files.exists(path) {
                    true => platform.files.remove_file(path),
                    false => {
                        let text = format!("scope {scope};\n\npub const SIZE: u32 = 1;\n");
                        platform.files.write(path, text.as_bytes())
                    }
                };
                edited.map_err(|error| format!("{}: {error}", path.display()))?;
            }
            // What failed to read in one refresh is read again in the next.
            let failing = REFRESH_PATHS[random.below(REFRESH_PATHS.len() as u64) as usize].0;
            platform.faults.paths_fail(vec![PathBuf::from(failing)]);
            loaded.refresh(&platform, &SimulatedExecutor::new(seed));
            platform.faults.paths_fail(Vec::new());
            loaded.refresh(&platform, &SimulatedExecutor::new(Seed(seed.0 ^ step)));
            let fresh = load(&platform, &SimulatedExecutor::new(seed), layout(), root, spirv_compile);
            let (refreshed, fresh) = (loaded_describe(&loaded), loaded_describe(&fresh));
            sizes.insert(loaded.files.len());
            if refreshed != fresh {
                return Err(format!("step {step}: refreshed {refreshed:#?}\nfresh {fresh:#?}"));
            }
        }
        Ok(())
    });
    // A replay runs its one seed, whose edits give what they give.
    assert!(!all || sizes.len() > 3, "the edits give programs of several sizes: {sizes:?}");
}

#[test]
fn a_refresh_drops_a_file_whose_path_became_a_directory() {
    let platform = platform(&[
        ("/project/main.nl", "scope main;\nconst held := scope \"held\";\n"),
        ("/project/held.nl", "scope held;\n"),
    ]);
    let executor = SimulatedExecutor::new(Seed(8));
    let root = Path::new("/project/main.nl");
    let mut loaded = load(&platform, &executor, layout(), root, spirv_compile);
    platform.files.remove_file(Path::new("/project/held.nl")).expect("the file is removed");
    platform.files.write(Path::new("/project/held.nl/inner.nl"), b"scope inner;\n").expect("a file inside it");
    loaded.refresh(&platform, &executor);
    let fresh = load(&platform, &executor, layout(), root, spirv_compile);
    assert_eq!(loaded_describe(&loaded), loaded_describe(&fresh));
}

#[test]
fn a_refresh_keeps_an_edited_text_and_reads_again_what_failed() {
    let platform = platform(&[
        ("/project/main.nl", "scope main;\nconst game := scope \"game/world\";\n"),
        ("/project/game/world.nl", "scope world;\n"),
    ]);
    platform.faults.paths_fail(vec![PathBuf::from("/project/game/world.nl")]);
    let executor = SimulatedExecutor::new(Seed(8));
    let mut loaded = load(&platform, &executor, layout(), Path::new("/project/main.nl"), spirv_compile);
    platform.faults.paths_fail(Vec::new());
    let [main, world] = loaded.files.as_slice() else { panic!("{:?}", loaded.files) };
    let (main, world) = (main.file, world.file);
    assert!(matches!(loaded.database.text(world), SourceText::Failed(_)));
    let edited = SourceText::read(b"scope main;\n\nconst game := scope \"game/world\";\n".to_vec());
    loaded.database.apply_edit(&[PathBuf::from("/project/main.nl")], vec![edited.clone()]);
    loaded.refresh(&platform, &executor);
    assert_eq!(*loaded.database.text(main), edited, "the text of an open buffer is not the file's to change");
    assert_eq!(*loaded.database.text(world), SourceText::read(b"scope world;\n".to_vec()));
    assert_eq!(loaded.database.files(), [world, main], "both files are the ones the first load made");
}
