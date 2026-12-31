//! Names resolved on demand in any order, R-198, for compile time code: a constant using what is declared below it,
//! or in another module, and a value that needs itself, the one real cycle, reported from the step with the smallest
//! stable key alike under every schedule; and the database's public API: summaries, stable keys, position-free copies
//! and the one write path.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::database::{Database, Declaration, DeclarationKind, DeclarationSyntax, SourceFile, SourceText};
use frontend::diagnostic::Code;
use frontend::loader::{Layout, Library};
use harness::sim::{Platform, Seed, SimulatedEnvironment};

use super::check::{LIBRARY_PATH, check_run, platform_with_std};
use super::constant::diagnostic_text;

/// The second file of the module test, beside `main.nl` in its project root.
const SIZES_PATH: &str = "/project/sizes.nl";
const SIZES_SOURCE: &[u8] = b"scope sizes;

pub const size_make := fn(base: u64) -> u64 {
    return base + 4;
};
";

/// The schedule seeds the cycle's diagnostic is compared under.
const SCHEDULE_SEEDS: u64 = 100;
/// The simulated workers of each schedule, so several threads race to find the cycle.
const SCHEDULE_THREADS: usize = 8;

/// `platform_with_std` whose `SimulatedExecutor` runs `SCHEDULE_THREADS` workers.
fn platform_threaded(seed: Seed) -> Platform {
    let standard = vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())];
    let environment = SimulatedEnvironment::new(Vec::new(), standard, SCHEDULE_THREADS);
    Platform { environment: Arc::new(environment), ..platform_with_std(seed) }
}

fn below_source(cells: u64) -> Vec<u8> {
    format!(
        "scope main;

const TOTAL: u64 = total_make();

const total_make := fn() -> u64 {{
    return BASE * 3;
}};

const BASE: u64 = base_make();

const base_make := fn() -> u64 {{
    return 2;
}};

const cells_total := fn(cells: u8[TOTAL]) -> u8[{cells}] {{
    return cells;
}};
"
    )
    .into_bytes()
}

#[test]
fn r198_compile_time_code_uses_declarations_below_it() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &below_source(6));
    assert_eq!((code, diagnostics.len()), (0, 0), "TOTAL is 6 through what is declared below: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &below_source(7));
    assert_eq!((code, diagnostics.len()), (1, 1), "u8[TOTAL] is no u8[7]: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(16), "the error is at the return");
}

fn sized_source(cells: u64) -> Vec<u8> {
    format!(
        "scope main;

const sizes := scope \"sizes\";

const cells_sized := fn(cells: u8[SIZED]) -> u8[{cells}] {{
    return cells;
}};

const SIZED: u64 = sizes.size_make(5);
"
    )
    .into_bytes()
}

#[test]
fn r198_compile_time_code_uses_declarations_in_another_module() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SIZES_PATH), SIZES_SOURCE).expect("the simulated file system writes");
    let (_, code, diagnostics) = check_run(&platform, &sized_source(9));
    assert_eq!((code, diagnostics.len()), (0, 0), "SIZED is 9 through another module's function: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &sized_source(10));
    assert_eq!((code, diagnostics.len()), (1, 1), "u8[SIZED] is no u8[10]: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the return");
}

/// A cycle declared from its largest stable key, `main.ZULU`, through `main.yankee_read() -> u64` to the smallest,
/// `main.ALPHA`, which is neither the first declared nor the first a reader in file order meets.
const CYCLE_SOURCE: &[u8] = b"scope main;

const ZULU: u64 = yankee_read();

const yankee_read := fn() -> u64 {
    return ALPHA + 1;
};

const ALPHA: u64 = ZULU * 2;
";

#[test]
fn r198_constant_value_needing_itself_is_one_error_naming_each_step() {
    let (_, code, first) = check_run(&platform_threaded(Seed(0)), CYCLE_SOURCE);
    assert_eq!((code, first.len()), (1, 1), "a value that needs itself is one error: {first:?}");
    let text = diagnostic_text(&first[0]);
    let position = |step: &str| text.find(step).unwrap_or_else(|| panic!("the cycle names the step `{step}`: {text}"));
    let start = position("ALPHA");
    for step in ["ZULU", "yankee_read"] {
        assert!(
            start < position(step),
            "the report starts at `ALPHA`, the smallest stable key, before `{step}`: {text}"
        );
    }
    for seed in 1..SCHEDULE_SEEDS {
        let (_, code, diagnostics) = check_run(&platform_threaded(Seed(seed)), CYCLE_SOURCE);
        assert_eq!(code, 1, "schedule seed {seed}");
        assert_eq!(diagnostics, first, "the cycle's diagnostic under schedule seed {seed}");
    }
}

fn database() -> Database {
    Database::new(
        Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
        1,
        backend::lower::spirv_compile,
    )
}

fn read(text: &str) -> SourceText {
    SourceText::read(text.as_bytes().to_vec())
}

const MAIN: &str = "/project/main.nl";
const SOURCE: &str = "scope main;\n\nconst io := scope \"std/io\";\n\n@c_import(.{ library = \"c\" })\n\
    const write: fn(descriptor: s32) -> s64;\n\nconst add := fn(a: u32, b: u32) -> u32 {\n    return a + b;\n};\n\n\
    const Pair := struct { a: u32; };\nconst add := fn(a: u8) -> u8 { return a; };\n";

fn loaded(text: &str) -> (Database, SourceFile) {
    let mut database = database();
    let edit = database.apply_edit(&[PathBuf::from(MAIN)], vec![read(text)]);
    (database, edit.added[0])
}

/// A file that moves is another file: no path of an input ever changes, so the scope path kept beside it cannot either.
#[test]
fn a_file_that_moves_has_the_scope_path_of_where_it_stands() {
    let mut database = database();
    let paths = [MAIN, "/project/shapes/main.nl", "/std/moved.nl"].map(PathBuf::from);
    let files = paths.clone().map(|path| database.apply_edit(&[path], vec![read(SOURCE)]).added[0]);
    let scope_paths = |database: &Database| files.map(|file| database.scope_path(file));
    let expected = ["main", "shapes.main", "std.moved"].map(str::to_owned);
    assert_eq!(scope_paths(&database), expected);

    database.program_set(vec![files[1]], std::collections::BTreeMap::new());
    assert_eq!(database.files(), &[files[1]]);
    let back = database.apply_edit(&paths[..1], vec![read("scope main;\n")]);
    assert_eq!(back.added, [files[0]], "a file that comes back is the one it was");
    assert_eq!(scope_paths(&database), expected);
}

#[test]
fn summary_names_kinds_imports_and_overloads() {
    let (database, file) = loaded(SOURCE);
    let summary = database.file_summary(file);
    assert_eq!(summary.scope_name(), "main");
    let entries: Vec<(&str, DeclarationKind, u32)> =
        summary.entries.iter().map(|entry| (summary.text_of(entry.name), entry.kind, entry.ordinal)).collect();
    assert_eq!(
        entries,
        [
            ("io", DeclarationKind::Import, 0),
            ("write", DeclarationKind::Function, 0),
            ("add", DeclarationKind::Function, 0),
            ("Pair", DeclarationKind::Type, 0),
            ("add", DeclarationKind::Function, 0),
        ]
    );
    assert_ne!(summary.entries[2].signature, summary.entries[4].signature, "overloads differ by signature");
    assert_eq!(summary.imports.len(), 1);
    assert_eq!(summary.import_path(&summary.imports[0]), "std/io");
    let span = summary.imports[0].span;
    assert_eq!(&SOURCE.as_bytes()[span[0] as usize..span[1] as usize], b"\"std/io\"", "the span is the path's");
    for (index, &declaration) in summary.declarations.iter().enumerate() {
        let key = database.declaration_key(declaration);
        let entry = summary.find(key.name, key.signature, key.ordinal).expect("every declaration is found");
        assert_eq!(entry, &summary.entries[index]);
    }
}

#[test]
fn an_import_path_is_its_literal_s_text_after_its_escapes() {
    let source = "scope main;\nconst a := scope \"sh\\u{61}pes\";\nconst b := scope \"a\\qb\";\n";
    let (database, file) = loaded(source);
    let summary = database.file_summary(file);
    let paths: Vec<&str> = summary.imports.iter().map(|import| summary.import_path(import)).collect();
    assert_eq!(paths, ["shapes"], "a literal that does not decode names no path");
    let codes: Vec<Code> = database.file_check_diagnostics(file).iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::LiteralInvalid], "and is one error, the checker's");
}

#[test]
fn equal_keys_take_ordinals_in_source_order() {
    let (database, file) = loaded("scope main;\nconst x := 1;\nconst x := 2;\n");
    let summary = database.file_summary(file);
    let ordinals: Vec<u32> = summary.entries.iter().map(|entry| entry.ordinal).collect();
    assert_eq!(ordinals, [0, 1]);
    assert_ne!(summary.declarations[0], summary.declarations[1]);
}

#[test]
fn copies_are_position_free() {
    let (mut database, file) = loaded(SOURCE);
    let before: Vec<Option<Arc<DeclarationSyntax>>> =
        database.file_summary(file).declarations.iter().map(|&d| database.declaration_syntax(d)).collect();
    let shifted = SOURCE.replacen("scope main;\n", "scope main;\n\n// a note\n\n", 1);
    let edit = database.apply_edit(&[PathBuf::from(MAIN)], vec![read(&shifted)]);
    assert!(edit.added.is_empty());
    assert!(edit.changed.is_empty(), "an inserted line changes no declaration: {:?}", edit.changed);
    let after: Vec<Option<Arc<DeclarationSyntax>>> =
        database.file_summary(file).declarations.iter().map(|&d| database.declaration_syntax(d)).collect();
    assert_eq!(before, after);
}

#[test]
fn a_body_edit_changes_one_declaration_and_keeps_its_signature() {
    let (mut database, file) = loaded(SOURCE);
    let add = database.file_summary(file).declarations[2];
    let signature = database.signature_syntax(add);
    let edited = SOURCE.replacen("return a + b;", "return b + a;", 1);
    let edit = database.apply_edit(&[PathBuf::from(MAIN)], vec![read(&edited)]);
    assert_eq!(edit.changed, [add]);
    assert_eq!(database.signature_syntax(add), signature);
    assert_eq!(database.file_summary(file).declarations[2], add, "the id survives a body edit");
}

#[test]
fn a_failed_read_is_its_one_diagnostic_and_an_empty_file() {
    let mut database = database();
    let edit = database.apply_edit(&[PathBuf::from(MAIN)], vec![SourceText::Failed("Input/output error".into())]);
    let file = edit.added[0];
    let diagnostics = database.file_diagnostics(file);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, Code::ReadFailed);
    assert!(diagnostics[0].message.contains(MAIN) && diagnostics[0].message.contains("Input/output error"));
    assert!(database.file_summary(file).declarations.is_empty());
}

/// A database of one file at the project's root.
pub fn database_of(source: &str) -> Database {
    let mut database = Database::new(
        Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
        1,
        backend::lower::spirv_compile,
    );
    database.apply_edit(&[PathBuf::from("/project/main.nl")], vec![SourceText::read(source.as_bytes().to_vec())]);
    database
}

/// What the one file declares as `name`.
pub fn declared(database: &Database, name: &str) -> Declaration {
    let summary = database.file_summary(database.files()[0]);
    let declaration = summary.declarations.iter().find(|&&found| database.declaration_key(found).name == name);
    *declaration.expect("the name is declared")
}
