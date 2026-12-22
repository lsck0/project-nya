//! `crates/frontend/src/loader.rs`: a file is a scope, and an import's path names the file without its extension,
//! R-026; import paths and the scopes they name, R-021: the toolchain's `std/`, the project root and directories; the
//! import graph, cycles allowed, R-024, and every edge a real one, R-124.

use std::path::Path;

use harness::sim::Seed;

use crate::check::{
    GEOMETRY_PATH, MAIN, MERGING, MONEY, SCALE, assert_project_clean, assert_project_one_error, check_one_error,
    check_run, line_in, platform_with_std, position, project_check, span_places,
};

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
    let main = b"scope main;\n\nconst say := scope \"std/io\";\nconst shapes := scope \"geometry/shapes\";\n\nconst main := fn() {\n    let area := shapes.area(2, 3);\n    say.print_line(\"resolved\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, main);
    assert_eq!((code, diagnostics.len()), (0, 0), "std/io under std/, geometry/ from the root: {diagnostics:?}");
    let wrong = b"scope main;\n\nconst say := scope \"std/io\";\nconst shapes := scope \"geometry/shapes\";\n\nconst main := fn(text: String, count: u32) {\n    let area := shapes.area(text, 3);\n    say.print_line(count);\n};\n";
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
    let main = b"scope main;\n\nconst path := \"std/io\";\nconst say := scope path;\n\nconst main := fn() {\n    say.print_line(\"computed\");\n};\n";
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
        "scope main;\n\nconst left := scope \"left\";\n\nconst main := fn() {\n    let limit := left.LIMIT;\n};\n";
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
