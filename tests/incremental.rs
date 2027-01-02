//! The query-counter invariant of R-381 over every query, counted from the trace's query spans of language server
//! sessions on the simulated platform: a body edit executes no query outside the edited body's instance and its
//! file's per-file queries and `declaration_syntax`, no whole-program query, `body_check` once and
//! `declaration_signature` never, and an inserted line above a declaration executes none of its queries past
//! `declaration_syntax`. Beside it, the one database the language server and `nya check` share, R-003. Whether a body
//! edit's `function_code` is counted in `nya lsp`, whose check-only path lowers nothing, waits on the designer, TODO.md,
//! Questions.
//! Beneath them, the database's own firewall over `declaration_syntax` and `signature_syntax` after `apply_edit`,
//! counted from the query spans each tracked function's first statement records, so a memo hit records nothing, and
//! over the checker's queries, which an inserted line leaves unexecuted past `scope_declarations`, also where a
//! diagnostic names a declaration of the edited file, R-140.

mod session;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use backend::lower::spirv_compile;
use frontend::database::{Database, FunctionCode, SourceText};
use frontend::loader::{self, Layout, Library, Loaded};
use frontend::rename::name_renamable;
use harness::jobs::SimulatedExecutor;
use harness::log::Level;
use harness::sim::{Faults, Platform, Seed};
use harness::trace::{EventKind, SessionOptions, session_begin};
use session::{
    LIBRARY_PATH, MAIN_PATH, PAST_DECLARATION_SYNTAX, QUERIES, Reported, Session, body_edit_executions, check_run,
    executions, executions_added, lsp_session, platform_with,
};

const SHAPES_PATH: &str = "/project/shapes.nl";
const MAIN: &str = "scope main;

const shapes := scope \"shapes\";

/// The sum of two counts.
const add := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

/// The sum of three counts, an overload of `add` by its parameters.
const add := fn(left: u32, right: u32, extra: u32) -> u32 {
    return left + right + extra;
};

const scale := fn(value: u32) -> u32 {
    let doubled := add(value, value);
    return doubled;
};

const label := fn() -> u32 {
    return \"label\";
};

const LIMIT := 64;

const total := fn() -> u32 {
    return shapes.side(add(scale(LIMIT), 2, 3));
};
";
const SHAPES: &str = "scope shapes;

pub const side := fn(length: u32) -> u32 {
    return length;
};
";
/// `main.nl`'s declarations: the import `shapes`, both `add`s, `scale`, `label`, `LIMIT` and `total`.
const MAIN_DECLARATIONS: i64 = 7;
/// The line, counted from 1, of the one error of `MAIN`: a `String` returned as a `u32`.
const MAIN_ERROR_LINE: u64 = 21;
const BODY_EDIT_FROM: &str = "return left + right;";
const BODY_EDIT_TO: &str = "return right + left;";
const INSERTED_LINE_AFTER: &str = "scope main;\n";
const INSERTED_LINE: &str = "scope main;\n\n// a line inserted above every declaration\n";
/// The queries both `nya check` and the language server ask of a program, R-003.
const SHARED_QUERIES: &[&str] =
    &["file_parse", "file_summary", "declaration_syntax", "signature_syntax", "declaration_signature", "body_check"];

fn platform() -> Platform {
    platform_with(Seed(0), &[(MAIN_PATH, MAIN), (SHAPES_PATH, SHAPES)])
}

/// A session opening `MAIN` and changing it to `edited` once, and the session stopping after the open: the second's
/// executions are the open's, so the difference is the edit's.
fn edit_sessions(edited: &str) -> (Session, Session) {
    let opened = lsp_session(&platform(), MAIN, &[], &[]);
    let changed = lsp_session(&platform(), MAIN, &[edited.to_owned()], &[]);
    assert_eq!((opened.code, changed.code), (0, 0), "both sessions shut down cleanly");
    (opened, changed)
}

/// The open revision's one error, at `label`'s return.
fn open_error(opened: &Session) -> &Vec<Reported> {
    let error = opened.published.get(&1).expect("the open revision's diagnostics are published");
    assert_eq!(error.len(), 1, "the open revision has the one error of `label`: {error:?}");
    assert_eq!(error[0].2, MAIN_ERROR_LINE, "the error is at `label`'s return");
    error
}

#[test]
fn r381_body_edit_executes_one_body_check_and_no_signature() {
    let (opened, edited) = edit_sessions(&MAIN.replacen(BODY_EDIT_FROM, BODY_EDIT_TO, 1));
    let error = open_error(&opened);
    assert_eq!(edited.published.get(&2), Some(error), "the body edit leaves the diagnostics as they were");
    let expected = body_edit_executions(MAIN_DECLARATIONS);
    let counted: Vec<&'static str> = expected.keys().copied().collect();
    let added = executions_added(&opened.events, &edited.events, &counted);
    assert_eq!(added, expected, "the body edit executes only its own body's queries");
}

#[test]
fn r381_inserted_line_executes_no_query_past_declaration_syntax() {
    let (opened, edited) = edit_sessions(&MAIN.replacen(INSERTED_LINE_AFTER, INSERTED_LINE, 1));
    let before = open_error(&opened);
    let after = edited.published.get(&2).expect("the edited revision's diagnostics are published");
    let moved: Vec<Reported> =
        before.iter().map(|(code, message, line)| (code.clone(), message.clone(), line + 2)).collect();
    assert_eq!(after, &moved, "the error moves down by the two inserted lines, its body never checked again");
    let mut counted = PAST_DECLARATION_SYNTAX.to_vec();
    counted.extend(["file_parse", "file_summary", "declaration_syntax"]);
    let mut expected: BTreeMap<&'static str, i64> = PAST_DECLARATION_SYNTAX.iter().map(|&query| (query, 0)).collect();
    expected.extend([("file_parse", 1), ("file_summary", 1), ("declaration_syntax", MAIN_DECLARATIONS)]);
    let added = executions_added(&opened.events, &edited.events, &counted);
    assert_eq!(added, expected, "an inserted line executes nothing past declaration_syntax");
}

#[test]
fn r003_language_server_and_check_share_queries_and_diagnostics() {
    let opened = lsp_session(&platform(), MAIN, &[], &[]);
    assert_eq!(opened.code, 0, "the session shuts down cleanly");
    let (code, checked, check_events) = check_run(&platform(), MAIN_PATH, &[]);
    assert_eq!(code, 1, "nya check fails on the one error");
    assert_eq!(checked.len(), 1, "nya check reports the one error of `label`: {checked:?}");
    assert_eq!(checked[0].2, MAIN_ERROR_LINE, "the error is at `label`'s return");
    assert_eq!(opened.published.get(&1), Some(&checked), "the server publishes what nya check reports");
    let ran = |executions: BTreeMap<&'static str, usize>| -> BTreeSet<&'static str> {
        QUERIES.iter().copied().filter(|query| executions[query] > 0).collect()
    };
    let server_ran = ran(executions(&opened.events));
    assert_eq!(server_ran, ran(executions(&check_events)), "the server and nya check execute the same queries");
    for query in SHARED_QUERIES {
        assert!(server_ran.contains(query), "{query} runs in both: {server_ran:?}");
    }
}

/// The program of the database's own counters, loaded straight through `loader::load`.
const DATABASE_MAIN: &str = "scope main;

const shapes := scope \"shapes\";

/// The sum of two counts.
const add := fn(a: u32, b: u32) -> u32 {
    return a + b;
};

const scale := fn(value: u32) -> u32 {
    let doubled := add(value, value);
    return doubled;
};

const LIMIT := 64;

const main := fn() {
    scale(shapes.side(LIMIT));
};
";
const DATABASE_SHAPES: &str = "scope shapes;

pub const side := fn(length: u32) -> u32 {
    return length;
};

pub const Square := struct { side: u32; };
";
/// The queries R-381 counts, beside the file queries an edit of one file runs once each.
const DATABASE_QUERIES: &[&str] =
    &["file_parse", "file_summary", "file_diagnostics", "declaration_syntax", "signature_syntax"];

fn program_load() -> Loaded {
    files_load(&[(MAIN_PATH, DATABASE_MAIN), (SHAPES_PATH, DATABASE_SHAPES)])
}

/// Loads the program of `files` from `MAIN_PATH`, which reaches every one of them, held for edits.
fn files_load(files: &[(&str, &str)]) -> Loaded {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut loaded =
        loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(MAIN_PATH), spirv_compile);
    assert_eq!(loaded.files.len(), files.len(), "every file loads");
    loaded.database.precedence_hold();
    loaded
}

/// Asks what the edit path asks after an edit: every file's diagnostics and every declaration's signature syntax.
fn every_query_ask(database: &Database) {
    for &file in database.files() {
        database.file_diagnostics(file);
        for &declaration in &database.file_summary(file).declarations {
            database.signature_syntax(declaration);
        }
    }
}

/// How often each query of `DATABASE_QUERIES` executed while `work` ran, from the spans of a trace session.
fn database_executions(work: impl FnOnce()) -> BTreeMap<&'static str, usize> {
    database_executions_of(DATABASE_QUERIES, work)
}

/// How often each of `queries` executed while `work` ran.
fn database_executions_of(queries: &[&'static str], work: impl FnOnce()) -> BTreeMap<&'static str, usize> {
    let session = session_begin(SessionOptions {
        clock: Platform::simulated(Seed(0), Faults::NONE).clock,
        fault_probe: None,
        log_level: Level::Error,
    });
    work();
    let trace = session.end();
    queries
        .iter()
        .map(|&query| {
            let count = trace
                .events
                .iter()
                .filter(|event| event.kind == EventKind::SpanBegin && trace.name(event) == query)
                .count();
            (query, count)
        })
        .collect()
}

fn expected(declaration_syntax: usize, signature_syntax: usize) -> BTreeMap<&'static str, usize> {
    BTreeMap::from([
        ("file_parse", 1),
        ("file_summary", 1),
        ("file_diagnostics", 1),
        ("declaration_syntax", declaration_syntax),
        ("signature_syntax", signature_syntax),
    ])
}

fn main_edit(loaded: &mut Loaded, text: &str) -> Vec<String> {
    let database = &mut loaded.database;
    let edit = database.apply_edit(&[PathBuf::from(MAIN_PATH)], vec![SourceText::read(text.as_bytes().to_vec())]);
    assert!(edit.added.is_empty(), "the edit adds no file");
    edit.changed.iter().map(|&declaration| database.declaration_key(declaration).name.to_owned()).collect()
}

#[test]
fn loaded_program_answers_from_memos() {
    let loaded = program_load();
    let counts = database_executions(|| every_query_ask(&loaded.database));
    assert!(counts.values().all(|&count| count == 0), "the load computed every query once: {counts:?}");
}

#[test]
fn body_edit_executes_one_signature_syntax_and_nothing_of_other_files() {
    let mut loaded = program_load();
    let main_declarations = loaded.database.file_summary(loaded.files[0].file).declarations.len();
    let edited = DATABASE_MAIN.replacen("return a + b;", "return b + a + 0;", 1);
    let mut changed = Vec::new();
    let counts = database_executions(|| {
        changed = main_edit(&mut loaded, &edited);
        every_query_ask(&loaded.database);
    });
    assert_eq!(changed, ["add"], "the body edit changes its declaration alone");
    assert_eq!(counts, expected(main_declarations, 1), "only the edited body's signature syntax executes");
}

#[test]
fn inserted_line_executes_nothing_past_declaration_syntax() {
    let mut loaded = program_load();
    let main_declarations = loaded.database.file_summary(loaded.files[0].file).declarations.len();
    let edited =
        DATABASE_MAIN.replacen("scope main;\n", "scope main;\n\n// an inserted line above every declaration\n", 1);
    let mut changed = Vec::new();
    let counts = database_executions(|| {
        changed = main_edit(&mut loaded, &edited);
        every_query_ask(&loaded.database);
    });
    assert!(changed.is_empty(), "an inserted line changes no declaration: {changed:?}");
    assert_eq!(counts, expected(main_declarations, 0), "no signature syntax executes after an inserted line");
}

#[test]
fn signature_edit_executes_the_signature_of_its_new_key_alone() {
    let mut loaded = program_load();
    let main_declarations = loaded.database.file_summary(loaded.files[0].file).declarations.len();
    let edited = DATABASE_MAIN.replacen("const scale := fn(value: u32)", "const scale := fn(value: u64)", 1);
    let mut changed = Vec::new();
    let counts = database_executions(|| {
        changed = main_edit(&mut loaded, &edited);
        every_query_ask(&loaded.database);
    });
    assert_eq!(changed, ["scale", "scale"], "the old key goes and the new one comes");
    assert_eq!(counts, expected(main_declarations, 1), "only the new key's signature syntax executes");
}

/// The checker's queries, which read names through `scope_declarations` and never a summary's positions.
const CHECK_QUERIES: &[&str] = &["scope_declarations", "declaration_signature", "body_check"];

/// Asks every declaration's signature and body check.
fn every_check_ask(database: &Database) {
    for &file in database.files() {
        for &declaration in &database.file_summary(file).declarations {
            database.declaration_signature(declaration);
            database.body_check(declaration);
        }
    }
}

#[test]
fn inserted_line_executes_no_signature_or_body_check() {
    let mut loaded = program_load();
    every_check_ask(&loaded.database);
    let edited =
        DATABASE_MAIN.replacen("scope main;\n", "scope main;\n\n// an inserted line above every declaration\n", 1);
    let counts = database_executions_of(CHECK_QUERIES, || {
        main_edit(&mut loaded, &edited);
        every_check_ask(&loaded.database);
    });
    let expected = BTreeMap::from([("scope_declarations", 1), ("declaration_signature", 0), ("body_check", 0)]);
    assert_eq!(counts, expected, "the moved declarations' names are equal, so no check executes again");
}

/// More generics that hold each other than are followed for one alone.
#[test]
fn an_inserted_line_searches_what_the_generics_hold_no_second_time() {
    let link = |index: u32| format!("const G{index} := struct(T: type) {{ held: G{}(T); }};\n", index + 1);
    let links: String = (0..24).map(link).collect();
    let source = format!(
        "scope main;\n\nconst Held := struct {{ row: G0(u32); }};\n{links}const G24 := struct(T: type) {{ held: T; }};\n"
    );
    let mut loaded = files_load(&[(MAIN_PATH, &source)]);
    let ask = |database: &Database| assert_eq!(check_diagnostics(database), Vec::<String>::new());
    let mut executed = |text: &str| {
        database_executions_of(&["generics_held"], || {
            main_edit(&mut loaded, text);
            ask(&loaded.database);
        })["generics_held"]
    };
    assert_eq!(executed(&source.replace("G0(u32)", "G0(u8)")), 1, "the row is long enough to be searched whole");
    assert_eq!(executed(&source.replace("G0(u32)", "G0(u8)").replacen("\n\n", "\n\n// A line.\n", 1)), 0);
}

/// The declarations whose syntax the rename of a name without a meaning reads, `asked` in a function of the main file,
/// beside a library file of `functions` functions that each use the name and one enum.
fn declarations_read_by_a_rename(asked: &str, functions: usize) -> usize {
    let main = format!("scope main;\n\nconst shapes := scope \"std/shapes\";\n\nconst used := fn() {{ {asked}; }};\n");
    let function = |index: usize| format!("pub const f{index} := fn(other: u32) -> u32 {{ return other; }};\n");
    let functions: String = (0..functions).map(function).collect();
    let shapes = format!("scope shapes;\n\npub const Side := enum u8 {{ left; }};\n{functions}");
    let loaded = files_load(&[(MAIN_PATH, &main), ("/toolchain/std/shapes.nl", &shapes)]);
    let database = &loaded.database;
    let file = database.file(Path::new(MAIN_PATH)).expect("the program holds the file");
    let place = main.find("other").expect("the name stands in the main file");
    let place = u32::try_from(place).expect("the file is small");
    database_executions_of(&["declaration_syntax"], || {
        let reason = name_renamable(database, file, place).expect_err("the name has no meaning");
        assert_eq!(reason, "what `other` means here is not known");
    })["declaration_syntax"]
}

#[test]
fn a_rename_of_a_name_without_a_meaning_reads_the_syntax_of_no_library_function() {
    for asked in ["other", "shapes.other"] {
        let beside_one = declarations_read_by_a_rename(asked, 1);
        assert_eq!(declarations_read_by_a_rename(asked, 40), beside_one, "`{asked}` beside 40 functions");
    }
}

/// The queries of a body's own constants beside the checker's.
const BODY_CONSTANT_QUERIES: &[&str] =
    &["scope_declarations", "body_declarations", "signature_syntax", "declaration_signature", "body_check"];
const BODY_CONSTANTS: &str = "scope shapes;

pub const side := fn(length: u32) -> u32 {
    const twice := fn(value: u32) -> u32 {
        return value + value;
    };
    const same := fn(value: u32) -> u32 {
        return value;
    };
    return same(twice(length));
};

pub const Square := struct { side: u32; };
";

fn body_constants_edit(from: &str, to: &str) -> BTreeMap<&'static str, usize> {
    let mut loaded = program_load();
    let path = [PathBuf::from(SHAPES_PATH)];
    let ask = |database: &Database| {
        for &file in database.files() {
            for declaration in database.declarations(file) {
                database.declaration_signature(declaration);
                database.body_check(declaration);
            }
        }
    };
    loaded.database.apply_edit(&path, vec![SourceText::read(BODY_CONSTANTS.as_bytes().to_vec())]);
    ask(&loaded.database);
    let edited = BODY_CONSTANTS.replacen(from, to, 1);
    assert_ne!(edited, BODY_CONSTANTS);
    database_executions_of(BODY_CONSTANT_QUERIES, || {
        loaded.database.apply_edit(&path, vec![SourceText::read(edited.into_bytes())]);
        ask(&loaded.database);
    })
}

#[test]
fn an_edit_in_a_function_of_a_body_checks_it_and_its_holder_alone() {
    let counts = body_constants_edit("return value + value;", "return value + value + 0;");
    let expected = BTreeMap::from([
        ("scope_declarations", 1),
        ("body_declarations", 1),
        ("signature_syntax", 2),
        ("declaration_signature", 0),
        ("body_check", 2),
    ]);
    assert_eq!(counts, expected, "`twice` and `side`, whose text holds it, and never `same`");
}

#[test]
fn a_line_inserted_above_a_body_s_functions_checks_nothing() {
    let counts = body_constants_edit("scope shapes;\n", "scope shapes;\n\n// an inserted line\n");
    let expected: BTreeMap<_, _> =
        BODY_CONSTANT_QUERIES.iter().map(|&query| (query, usize::from(query == "scope_declarations"))).collect();
    assert_eq!(counts, expected);
}

#[test]
fn sibling_signature_edit_executes_no_code_of_a_function_that_reads_nothing_of_it() {
    let mut loaded = program_load();
    loaded.database.code_hasher_install(|_| FunctionCode { hash: 1, frame_bytes: 0, defers_too_many: false });
    let every_code_ask = |database: &Database| {
        for &declaration in &database.file_summary(loaded.files[0].file).declarations {
            database.function_code(declaration);
        }
    };
    every_code_ask(&loaded.database);
    let inserted = DATABASE_MAIN.to_owned() + "\nconst another := fn() {};\n";
    let edit = [SourceText::read(inserted.into_bytes())];
    let counts = database_executions_of(&["declaration_lowers", "function_code"], || {
        loaded.database.apply_edit(&[PathBuf::from(MAIN_PATH)], edit.to_vec());
        every_code_ask(&loaded.database);
    });
    assert_eq!(counts["function_code"], 1, "only the new function's code is asked for: {counts:?}");
    assert!(counts["declaration_lowers"] > 1, "each declaration's question is asked again: {counts:?}");
}

const CORE_PATH: &str = "/toolchain/language/core.nl";
const EXTRA_PATH: &str = "/toolchain/std/extra.nl";
/// A mismatched argument whose parameter `shapes.nl` declares, and a language item `extra.nl` declares after `core.nl`.
const NAMING_MAIN: &str = "scope main;

const shapes := scope \"shapes\";
const extra := scope \"std/extra\";
const Nothing := extra.nothing;

const scale := fn(value: u64) -> u32 {
    return shapes.side(value);
};
";
const NAMING_CORE: &str = "scope core;

@lang(.void)
pub const void := struct {};
";
const NAMING_EXTRA: &str = "scope extra;

@lang(.void)
pub const nothing := struct {};
";

/// Every checker diagnostic, each label with its file's path and the text it covers, as two databases compare them:
/// a `FileId` differs between them.
fn check_diagnostics(database: &Database) -> Vec<String> {
    let mut lines = Vec::new();
    for &file in database.files() {
        for diagnostic in database.file_check_diagnostics(file) {
            let mut line = format!("{} {} {:?}", diagnostic.code, diagnostic.message, diagnostic.notes);
            for label in &diagnostic.labels {
                let named = database.diagnostic_file(file, label.span.file);
                let (start, end) = (label.span.start, label.span.end);
                let text = &database.text(named).bytes()[start as usize..end as usize];
                let (path, text) = (database.path(named).display(), String::from_utf8_lossy(text));
                line.push_str(&format!(" | {path}:{start}..{end} `{text}` {}", label.text));
            }
            lines.push(line);
        }
    }
    lines
}

#[test]
fn a_line_above_a_declaration_a_diagnostic_names_moves_its_span_and_checks_nothing() {
    let load = |core: &str, shapes: &str| {
        files_load(&[(MAIN_PATH, NAMING_MAIN), (SHAPES_PATH, shapes), (CORE_PATH, core), (EXTRA_PATH, NAMING_EXTRA)])
    };
    let mut loaded = load(NAMING_CORE, DATABASE_SHAPES);
    let before = check_diagnostics(&loaded.database);
    let inserted = "\n\n// an inserted line above every declaration\n";
    let core = NAMING_CORE.replacen("\n\n", inserted, 1);
    let shapes = DATABASE_SHAPES.replacen("\n\n", inserted, 1);
    let mut after = Vec::new();
    let counts = database_executions_of(CHECK_QUERIES, || {
        let paths = [PathBuf::from(CORE_PATH), PathBuf::from(SHAPES_PATH)];
        let texts = [&core, &shapes].map(|text| SourceText::read(text.as_bytes().to_vec()));
        loaded.database.apply_edit(&paths, texts.into());
        after = check_diagnostics(&loaded.database);
    });
    // `language/core` is read by its outline, so only the project's file is listed whole again.
    let expected = BTreeMap::from([("scope_declarations", 1), ("declaration_signature", 0), ("body_check", 0)]);
    assert_eq!(counts, expected, "no check executes again");
    assert_eq!(after, check_diagnostics(&load(&core, &shapes).database), "a fresh database's diagnostics");
    // Each names its place in the edited file, which moved, and nothing else of it changed.
    for (path, source, edited, text) in
        [(SHAPES_PATH, DATABASE_SHAPES, &shapes, "length: u32"), (CORE_PATH, NAMING_CORE, &core, "void :=")]
    {
        let named = |source: &str| {
            let start = source.find(text).expect("the source holds the text");
            let shown = text.trim_end_matches(" :=");
            format!(" | {path}:{start}..{} `{shown}` ", start + shown.len())
        };
        let place = before.iter().position(|line| line.contains(&named(source))).expect("the place is named");
        assert_eq!(after[place], before[place].replace(&named(source), &named(edited)));
    }
    assert_eq!((before.len(), after.len()), (2, 2), "the mismatch and the second item: {before:?}");
}

/// A conversion `Metre.(_)` in the scope of its target, R-044, and a body in `main.nl` that converts.
const CONVERSION_MAIN: &str = "scope main;

const shapes := scope \"shapes\";

const metres := fn(count: u32) -> shapes.Metre {
    return shapes.Metre.(count);
};
";
const CONVERSION_SHAPES: &str = "scope shapes;

pub const Metre := struct { count: u32; };

pub const Metre.(_): fn(count: u32) -> Metre;
";

/// Loads `main.nl` with `shapes.nl` and `lone.nl`, which nothing `main.nl` names reaches.
fn conversion_database(shapes: &str, lone: &str) -> Database {
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, spirv_compile);
    let files = [(MAIN_PATH, CONVERSION_MAIN), (SHAPES_PATH, shapes), (LONE_PATH, lone)];
    let paths = files.map(|(path, _)| PathBuf::from(path));
    let texts = files.map(|(_, text)| SourceText::read(text.as_bytes().to_vec()));
    database.apply_edit(&paths, texts.to_vec());
    database.precedence_hold();
    database
}

const LONE_PATH: &str = "/project/lone.nl";
const LONE: &str = "scope lone;

const Second := struct { count: u32; };
";

#[test]
fn an_operator_of_a_file_a_body_does_not_reach_executes_no_body_check() {
    let mut database = conversion_database(CONVERSION_SHAPES, LONE);
    every_check_ask(&database);
    let executions = |database: &mut Database, path: &str, text: String| {
        database_executions_of(&["body_check"], || {
            database.apply_edit(&[PathBuf::from(path)], vec![SourceText::read(text.into_bytes())]);
            let main = database.file(Path::new(MAIN_PATH)).expect("main.nl is loaded");
            for &declaration in &database.file_summary(main).declarations {
                database.body_check(declaration);
            }
        })["body_check"]
    };
    let lone = format!("{LONE}\nconst Second.(_): fn(count: u32) -> Second;\n");
    assert_eq!(executions(&mut database, LONE_PATH, lone), 0, "main.nl converts into no type of lone.nl");
    let shapes = format!("{CONVERSION_SHAPES}\npub const Metre.(_): fn(count: u16) -> Metre;\n");
    assert_eq!(
        executions(&mut database, SHAPES_PATH, shapes),
        1,
        "a further conversion of Metre's scope is chosen from"
    );
}

/// A body that names `lone.nl`, a file whose import of `extra.nl` comes and goes, and nothing `extra.nl` declares.
const SUM_MAIN: &str = "scope main;

const lone := scope \"lone\";

const sum := fn(left: u32, right: u32) -> u32 {
    return left + right * 2;
};
";
/// A file of `std/` with a language item, a precedence group and an operator in it.
const DECLARING_EXTRA: &str = "scope extra;

const meta := scope \"std/meta\";

const GROUPS := meta.precedence_groups(.{ .merge = .{ lower_than = .{ .add } } });

@lang(.error)
pub const Error := struct {};

@precedence(.merge)
pub const (_ <|> _) := fn(left: u32, right: u32) -> u32 {
    return left;
};
";

/// A file that joins the program with a language item, a group and an operator, leaves it and comes back checks no body
/// and no signature that names none of them, though every answer over the whole program changes each time.
#[test]
fn a_file_that_leaves_and_comes_back_checks_only_what_names_its_items_and_operators() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let write = |path: &str, text: &str| {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    };
    let with_extra = format!("{LONE}\nconst extra := scope \"std/extra\";\n");
    write(CORE_PATH, include_str!("../lib/language/core.nl"));
    write("/toolchain/std/meta.nl", include_str!("../lib/std/meta.nl"));
    write(EXTRA_PATH, DECLARING_EXTRA);
    write(LONE_PATH, &with_extra);
    write(MAIN_PATH, SUM_MAIN);
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let executor = SimulatedExecutor::new(Seed(0));
    let mut loaded = loader::load(&platform, &executor, layout, Path::new(MAIN_PATH), spirv_compile);
    let main_check = |loaded: &Loaded| {
        let main = loaded.database.file(Path::new(MAIN_PATH)).expect("main.nl is loaded");
        assert_eq!(loaded.file_check(main).0, [], "main.nl is clean");
    };
    loaded.database.precedence_hold();
    main_check(&loaded);

    for (text, holds_extra) in [(LONE, false), (&with_extra, true), (LONE, false), (&with_extra, true)] {
        let queries = ["language_items", "precedence_table", "declaration_signature", "body_check"];
        let counts = database_executions_of(&queries, || {
            let edited = SourceText::read(text.as_bytes().to_vec());
            loaded.database.apply_edit(&[PathBuf::from(LONE_PATH)], vec![edited]);
            loaded.refresh(&platform, &executor);
            loaded.database.precedence_hold();
            main_check(&loaded);
        });
        assert_eq!(loaded.database.file(Path::new(EXTRA_PATH)).is_some(), holds_extra);
        assert_eq!(queries.map(|query| counts[query]), [1, 1, 0, 0], "with extra.nl: {holds_extra}");
    }
}

/// A form is found without asking what a syntax error may have lost, so an error in one signature expands no other
/// declaration again.
#[test]
fn a_syntax_error_in_one_signature_expands_no_other_declaration() {
    let source = |parameter: &str| {
        format!(
            "scope main;\n\nconst first := fn({parameter}) {{ if true {{ second(); }} }};\n\
             const second := fn() {{ if true {{ third(); }} }};\nconst third := fn() {{ if true {{ second(); }} }};\n"
        )
    };
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, spirv_compile);
    let files = [
        (MAIN_PATH, source("count: u32")),
        (CORE_PATH, include_str!("../lib/language/core.nl").to_owned()),
        ("/toolchain/std/meta.nl", include_str!("../lib/std/meta.nl").to_owned()),
    ];
    let (paths, texts): (Vec<PathBuf>, Vec<SourceText>) =
        files.into_iter().map(|(path, text)| (PathBuf::from(path), SourceText::read(text.into_bytes()))).unzip();
    database.apply_edit(&paths, texts);
    let expansions_ask = |database: &Database| {
        let main = database.file(Path::new(MAIN_PATH)).expect("main.nl is loaded");
        for &declaration in &database.file_summary(main).declarations {
            database.expansion(declaration);
        }
    };
    expansions_ask(&database);
    let mut edit = |text: String| {
        database_executions_of(&["expansion"], || {
            database.apply_edit(&[PathBuf::from(MAIN_PATH)], vec![SourceText::read(text.into_bytes())]);
            expansions_ask(&database);
        })["expansion"]
    };
    assert_eq!(edit(source("count: ")), 1, "the declaration that breaks alone");
    // A declaration's key holds its signature, so the whole one is the first again, whose expansion still holds.
    assert_eq!(edit(source("count: u32")), 0, "none once it is whole again");
}

/// `names_lost` stands apart from `scope_declarations`, so what an edit breaks in one body is read by no check that
/// found its names, in the file or in an importer.
#[test]
fn a_syntax_error_in_one_body_executes_no_other_check() {
    let mut loaded = program_load();
    every_check_ask(&loaded.database);
    const FROM: &str = "return length;";
    let mut edit = |to: &str| {
        let text = DATABASE_SHAPES.replacen(FROM, to, 1);
        let mut summaries_differ = false;
        let counts = database_executions_of(CHECK_QUERIES, || {
            let database = &mut loaded.database;
            let shapes = database.file(Path::new(SHAPES_PATH)).expect("shapes.nl is loaded");
            let before = database.file_summary(shapes).names_lost.clone();
            database.apply_edit(&[PathBuf::from(SHAPES_PATH)], vec![SourceText::read(text.into_bytes())]);
            summaries_differ = database.file_summary(shapes).names_lost != before;
            every_check_ask(database);
        });
        (summaries_differ, counts)
    };
    let expected = BTreeMap::from([("scope_declarations", 1), ("declaration_signature", 0), ("body_check", 1)]);
    let broken = edit("const LOST := (length; return length;");
    assert_eq!(broken, (true, expected.clone()), "a body that breaks is checked again alone");
    let further = edit("const FURTHER := (length +; return length;");
    assert_eq!(further, (true, expected.clone()), "and one that breaks otherwise");
    assert_eq!(edit(FROM), (true, expected), "and one that is whole again");
}

const DIRECTORIES_MAIN: &str = "scope main;

const game := scope \"game\";
const tools := scope \"tools\";
const shapes := scope \"shapes\";

const height := fn() -> u32 {
    return game.world.HEIGHT;
};

const wear := fn() -> u32 {
    return tools.axe.WEAR;
};

const width := fn() -> u32 {
    return shapes.side(3);
};
";

/// What a file added to a directory, renamed in it or taken from it executes: its own queries, the lookup of each
/// import's path, `directory_scopes` of its directory alone, and the body that names a scope of that directory.
#[test]
fn a_directory_s_edit_executes_what_names_that_directory_alone() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let write = |path: &str, text: &str| {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    };
    write(MAIN_PATH, DIRECTORIES_MAIN);
    write(SHAPES_PATH, DATABASE_SHAPES);
    write("/project/game/world.nl", "scope world;\n\npub const HEIGHT: u32 = 8;\n");
    write("/project/tools/axe.nl", "scope axe;\n\npub const WEAR: u32 = 2;\n");
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let executor = SimulatedExecutor::new(Seed(0));
    let mut loaded = loader::load(&platform, &executor, layout, Path::new(MAIN_PATH), spirv_compile);
    let check = |loaded: &Loaded| {
        let files = loaded.database.files();
        files.iter().flat_map(|&file| loaded.file_check(file).0).map(|error| error.message).collect::<Vec<_>>()
    };
    assert_eq!(check(&loaded), Vec::<String>::new());
    let queries = [
        "file_parse",
        "file_summary",
        "import_scope",
        "directory_scopes",
        "scope_declarations",
        "declaration_signature",
        "body_check",
    ];
    let mut counted = |edit: &dyn Fn()| {
        edit();
        let mut errors = Vec::new();
        let counts = database_executions_of(&queries, || {
            loaded.refresh(&platform, &executor);
            errors = check(&loaded);
        });
        (queries.map(|query| counts[query]), errors)
    };
    let none = Vec::<String>::new();
    let sky = Path::new("/project/game/sky.nl");
    let added = counted(&|| write("/project/game/sky.nl", "scope sky;\n\npub const DEPTH: u32 = 3;\n"));
    assert_eq!(added, ([1, 1, 3, 1, 1, 1, 2], none.clone()), "`DEPTH` and `height` are checked");
    let renamed = counted(&|| platform.files.rename(sky, Path::new("/project/game/air.nl")).expect("a rename"));
    assert_eq!(renamed, ([1, 1, 3, 1, 1, 1, 2], none.clone()), "a file under another path is another file");
    let removed = counted(&|| platform.files.remove_file(Path::new("/project/game/air.nl")).expect("a removal"));
    assert_eq!(removed, ([0, 0, 3, 1, 0, 0, 1], none.clone()), "`height` is checked");
    let unchanged = counted(&|| {});
    assert_eq!(unchanged, ([0; 7], none), "a refresh that finds nothing new executes nothing");
}

const TAGGED: &str = "scope main;

const Bounds := struct {
    maximum: u32;
};

pub const Square := struct {
    #Bounds.{ maximum = 1 }
    side: u32;
};

#Bounds.{ maximum = 2 }
pub const side := fn(length: u32) -> u32 {
    return length;
};

const twice := fn(square: Square) -> u32 {
    return side(square.side) + side(square.side);
};
";

/// How often each query a tag has executes for one edit of `TAGGED`, all of them asked before and after: its body, its
/// value, and every signature and body check of the file.
fn tag_executions(from: &str, to: &str) -> [usize; 4] {
    let platform = platform_with(Seed(0), &[(MAIN_PATH, TAGGED)]);
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let mut loaded =
        loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, Path::new(MAIN_PATH), spirv_compile);
    let main = loaded.files[0].file;
    let ask = |database: &Database| {
        for declaration in database.declarations(main) {
            database.declaration_signature(declaration);
            database.body_check(declaration);
            database.declaration_item(declaration);
        }
    };
    ask(&loaded.database);
    let edited = TAGGED.replacen(from, to, 1);
    assert_ne!(edited, TAGGED);
    let queries = ["constant_body", "constant_value", "declaration_signature", "body_check"];
    let counts = database_executions_of(&queries, || {
        main_edit(&mut loaded, &edited);
        ask(&loaded.database);
    });
    queries.map(|query| counts[query])
}

/// A tag's edit reaches the tag and the declaration whose text holds it, and nothing that names that declaration.
#[test]
fn an_edit_in_a_tag_evaluates_that_tag_alone() {
    assert_eq!(tag_executions("scope main;\n", "scope main;\n\n// an inserted line\n"), [0, 0, 0, 0]);
    assert_eq!(tag_executions("maximum = 1", "maximum = 7"), [1, 1, 2, 1], "the tag and `Square`");
    assert_eq!(tag_executions("maximum = 2", "maximum = 7"), [1, 1, 2, 2], "the tag and `side`");
}

const RING_PATH: &str = "/project/ring.nl";
/// Main reaches the scope of `ring.nl` under two sets of arguments, one of them twice.
const RING_MAIN: &str = "scope main;

const small := scope \"ring\"(.{ slots = 3 });
const same := scope \"ring\"(.{ slots = 1 + 2 });
const large := scope \"ring\"(.{ slots = 1024 });

const main := fn() {
    let sum := small.count() + same.count() + large.count() + small.total;
};
";
const RING: &str = "scope ring(slots: u64 = 8) requires slots > 0;

pub const total: u64 = slots * 2;

pub const count := fn() -> u64 {
    return slots;
};

pub const spare := fn() -> u64 {
    return total;
};
";
const RING_QUERIES: &[&str] = &["file_parse", "import_instance", "declaration_signature", "body_check"];

/// The executions of `RING_QUERIES` when `path` becomes `edited` in the checked program of `RING_MAIN`.
fn ring_edit(path: &str, edited: &str) -> [usize; 4] {
    let mut loaded = files_load(&[
        (MAIN_PATH, RING_MAIN),
        (RING_PATH, RING),
        (CORE_PATH, include_str!("../lib/language/core.nl")),
        ("/toolchain/std/meta.nl", include_str!("../lib/std/meta.nl")),
    ]);
    let ask = |database: &Database| assert_eq!(check_diagnostics(database), Vec::<String>::new());
    ask(&loaded.database);
    let counts = database_executions_of(RING_QUERIES, || {
        loaded.database.apply_edit(&[PathBuf::from(path)], vec![SourceText::read(edited.as_bytes().to_vec())]);
        ask(&loaded.database);
    });
    std::array::from_fn(|index| counts[RING_QUERIES[index]])
}

/// The file as written and its scope under each set of arguments.
const RING_SCOPES: usize = 3;

#[test]
fn a_body_edit_in_a_file_with_parameters_checks_that_body_once_for_each_set_of_arguments() {
    let edited = RING.replacen("return slots;", "return slots + 0;", 1);
    assert_eq!(ring_edit(RING_PATH, &edited), [1, 0, 0, RING_SCOPES]);
}

#[test]
fn an_inserted_line_in_a_file_with_parameters_or_above_its_imports_checks_nothing() {
    let inserted = RING.replacen("\n\npub const count", "\n\n// A line.\npub const count", 1);
    assert_eq!(ring_edit(RING_PATH, &inserted), [1, 0, 0, 0]);
    let inserted = RING_MAIN.replacen("scope main;\n", "scope main;\n\n// A line.\n", 1);
    assert_eq!(ring_edit(MAIN_PATH, &inserted), [1, 0, 0, 0]);
}

#[test]
fn an_import_written_otherwise_with_equal_arguments_checks_no_body_of_the_scope() {
    let edited = RING_MAIN.replacen("slots = 1 + 2", "slots = 2 + 1", 1);
    let [parsed, _, _, bodies] = ring_edit(MAIN_PATH, &edited);
    assert_eq!((parsed, bodies), (1, 1), "the argument's own body alone");
}

/// A context that declares no field, with the two tags of `std/context`.
const EMPTY_CONTEXT: &str = "scope context;

@lang(.context) pub const Context := struct {};
pub const Field := struct { name: String; };
pub const State := struct {};
";

#[test]
fn an_edit_of_a_tag_gives_and_takes_the_field_of_the_context_in_the_files_that_name_it() {
    let main = "scope main;

const counts := scope \"counts\";

const frames := fn() -> u64 { return context.counters.frames; };
";
    let tagged = "scope counts;

#context.Field.{ name = \"counters\" }
pub const Counters := struct { frames: u64; };
";
    let untagged = tagged.replace("#context.Field.{ name = \"counters\" }\n", "");
    let renamed = tagged.replace("\"counters\"", "\"ticks\"");
    let counts_path = "/project/counts.nl";
    let mut loaded =
        files_load(&[(MAIN_PATH, main), (counts_path, tagged), ("/toolchain/std/context.nl", EMPTY_CONTEXT)]);
    let missing = |lines: &[String]| lines.iter().filter(|line| line.contains("`counters`")).count();
    assert_eq!(missing(&check_diagnostics(&loaded.database)), 0, "the field stands");
    for (text, missing_count) in [(untagged.as_str(), 1), (tagged, 0), (renamed.as_str(), 1), (tagged, 0)] {
        let text = SourceText::read(text.as_bytes().to_vec());
        loaded.database.apply_edit(&[PathBuf::from(counts_path)], vec![text]);
        let lines = check_diagnostics(&loaded.database);
        assert_eq!(missing(&lines), missing_count, "{lines:?}");
    }
    // A second struct of a name has the error while the first stands, and is the field once that is gone.
    let first = tagged.replace("#context.Field.{ name = \"counters\" }", "#context.State");
    let second = "scope main;

const counts := scope \"counts\";

#context.State
const Game := struct { level: u64; };

const level := fn() -> u64 { return context.state.level; };
";
    for (counts_text, is_taken) in [(first.as_str(), true), (untagged.as_str(), false)] {
        let texts = [counts_text, second].map(|text| SourceText::read(text.as_bytes().to_vec()));
        loaded.database.apply_edit(&[counts_path, MAIN_PATH].map(PathBuf::from), texts.to_vec());
        let lines = check_diagnostics(&loaded.database);
        let holds = |said: &str| lines.iter().any(|line| line.contains(said));
        assert_eq!(holds("the context has a field `state` already"), is_taken, "{lines:?}");
        assert_eq!(holds("`level`"), is_taken, "{lines:?}");
    }
}
