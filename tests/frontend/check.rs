//! `nya check` over the simulated platform: week 4's integer conversions, scalar C imports and string literals, P1a's
//! gate over it: fields, scalars and `b8`, `mut` on locals, fields and pointers, `&` and `&mut` over places, the
//! pointer read, labelled blocks, returns only through `return`, `meta.element`, declarations in any order, `const` and
//! `let`, unions in `switch`, brackets and cycles, number literals, visibility and stable symbols; P1b's: the boolean
//! operators, R-101, generic instantiation, `Option` and the unions of `std`, arrays, slices, their type shorthands and
//! `&` on an indexed element, `for` over ranges and slices and the functions attached to a type; P2's: every
//! independent error once, R-142, `nya check release` and `cargo xtask ci` running it, R-144, and each known cascade one
//! diagnostic, R-380; P5's generics, type constructors and `requires` clauses, marks and tags, `unroll for` and the
//! purity check of `std/check`; P6's: unions, tuples, enums, implicit wraps and packed booleans, checked and built;
//! patterns, `switch` and its coverage, `if` and `switch` as values, `noreturn`, the discard and `const _`; `Option`,
//! `Result`, the postfix `!` and `?`, `from_residual` and the error union lattice; struct and constructor shapes and
//! the induced members; indexing, `walk` and `next`, `std/iter`; the literals of R-219 and the prelude of R-258; the
//! helpers the other parts share, `nya run`'s among them.

mod allocations;
mod argument_judging;
mod attachments;
mod c_interop;
mod calls;
mod candidates;
mod captures;
mod characters;
mod clauses;
mod constants;
mod control;
mod coverage;
mod dead_arms;
pub mod depth;
mod dump;
mod early_return;
mod embed;
mod entry;
mod enums;
mod folding;
mod forms;
mod function_values;
mod generics;
mod indexing;
mod input;
mod integers;
mod literals;
mod names;
mod niches;
mod open_values;
mod operator_uses;
mod operators;
mod patterns;
mod places;
mod scope_parameters;
mod scopes;
mod shaders;
mod shapes;
mod shifts;
mod show;
mod signatures;
mod slices;
mod string_switch;
mod tags;
mod tail_calls;
mod test_functions;
mod tuples;
mod types;
mod union_conversions;
mod uses;
mod values;
mod vectors;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::checkout::std_write;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Random, RealFileSystem, Seed, SeededTest,
    SimulatedConsole, SimulatedEnvironment, seeded_run, wall_time_clause_runs,
};

use crate::lines::line_of;

use super::meta::{checks_clean, diagnostic_position, facts_hold};

pub const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
pub const LIBRARY_PATH: &str = "/toolchain";
/// The prelude there.
pub const CORE_PATH: &str = "/toolchain/language/core.nl";
pub const SOURCE_PATH: &str = "/project/main.nl";
const CORPUS_LINES: &str = "1000000";
const CORPUS_SEED: &str = "1";
const CORPUS_PATH: &str = "out/corpus";
const CORPUS_TRACE_PATH: &str = "target/frontend/million_lines_trace.json";
/// R-014's fixed frontend budget at 1M lines on one core, and P2's gate for checking bodies, templates expanded.
const FRONTEND_NS_MAX: u64 = 1_000_000_000;
const BODY_CHECK_NS_MAX: u64 = 700_000_000;
/// P1b's corpus mix, the one `benches/compile_body` reads: one template use per this many lines, R-271.
const TEMPLATE_LINES: u64 = 3;
/// The queries past the frontend that `nya check` runs: checking bodies with their templates expanded, which R-014
/// budgets apart, and the IR hash, which neither budget holds.
const BODY_QUERIES: &[&str] = &["body_check", "expansion"];
const CODE_QUERIES: &[&str] = &["function_code"];

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`.
pub fn platform_with_std(seed: Seed) -> Platform {
    std_install(Platform::simulated(seed, Faults::NONE))
}

/// `platform` with the checkout's `std/` written at `STD_PATH` and an environment of one thread naming it in `NYA_LIB`.
pub fn std_install(platform: Platform) -> Platform {
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform
}

/// `nya check -format json` over `source`: the platform, the exit code and the diagnostic events.
pub fn check_run(platform: &Platform, source: &[u8]) -> (Platform, u8, Vec<serde_json::Value>) {
    check_run_with(platform, source, &[])
}

/// `nya check <flags> -format json` over `source`: the platform, the exit code and the diagnostic events.
pub fn check_run_with(platform: &Platform, source: &[u8], flags: &[&str]) -> (Platform, u8, Vec<serde_json::Value>) {
    let (code, diagnostics) = check_path_with(platform, SOURCE_PATH, source, flags);
    (platform.clone(), code, diagnostics)
}

/// `nya check -format json` over `source` written at `path`: the exit code and the diagnostic events.
pub fn check_path(platform: &Platform, path: &str, source: &[u8]) -> (u8, Vec<serde_json::Value>) {
    check_path_with(platform, path, source, &[])
}

/// `nya check <flags> -format json` over `source` written at `path`: the exit code and the diagnostic events.
pub fn check_path_with(platform: &Platform, path: &str, source: &[u8], flags: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(path), source).expect("the simulated file system writes");
    let mut arguments = vec!["check".to_owned(), path.to_owned()];
    arguments.extend(flags.iter().map(|flag| (*flag).to_owned()));
    arguments.extend(["-format", "json"].map(str::to_owned));
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

/// `nya check -format json` over `source` with `extra` arguments: the platform, the exit code and every JSON event.
pub fn check_events(platform: &Platform, source: &[u8], extra: &[&str]) -> (Platform, u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let mut arguments: Vec<String> = ["check", SOURCE_PATH, "-format", "json"].map(str::to_owned).to_vec();
    arguments.extend(extra.iter().map(|word| (*word).to_owned()));
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    (platform, code, events)
}

/// `nya check -format json` over `path` as the platform holds it, a file or a project directory: the exit code and the
/// diagnostic events.
pub fn check_existing(platform: &Platform, path: &str) -> (u8, Vec<serde_json::Value>) {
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

/// The primary span of a `diagnostic` event.
pub fn primary_span(diagnostic: &serde_json::Value) -> &serde_json::Value {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span")
}

/// The line and column of each diagnostic's primary span, in output order.
pub fn primary_positions(diagnostics: &[serde_json::Value]) -> Vec<(u64, u64)> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            let span = primary_span(diagnostic);
            (span["line"].as_u64().expect("a line"), span["column"].as_u64().expect("a column"))
        })
        .collect()
}

/// `source` with every edit of `diagnostic` applied, last first so earlier byte offsets hold.
pub fn edits_apply(source: &[u8], diagnostic: &serde_json::Value) -> Vec<u8> {
    let mut edits: Vec<(usize, usize, &str)> = diagnostic["edits"]
        .as_array()
        .expect("a diagnostic carries its edits")
        .iter()
        .map(|edit| {
            let start = edit["span"]["byte_start"].as_u64().expect("an edit's start") as usize;
            let end = edit["span"]["byte_end"].as_u64().expect("an edit's end") as usize;
            (start, end, edit["text"].as_str().expect("an edit's text"))
        })
        .collect();
    edits.sort_by_key(|&(start, _, _)| std::cmp::Reverse(start));
    let mut edited = source.to_vec();
    for (start, end, text) in edits {
        edited.splice(start..end, text.bytes());
    }
    edited
}

/// The edits of a `diagnostic` event as byte start, byte end, text and applicability.
pub fn diagnostic_edits(diagnostic: &serde_json::Value) -> Vec<(usize, usize, String, String)> {
    diagnostic["edits"]
        .as_array()
        .expect("a diagnostic carries its edits")
        .iter()
        .map(|edit| {
            let start = edit["span"]["byte_start"].as_u64().expect("an edit's start") as usize;
            let end = edit["span"]["byte_end"].as_u64().expect("an edit's end") as usize;
            let text = edit["text"].as_str().expect("an edit's text").to_owned();
            let applicability = edit["applicability"].as_str().expect("an edit's applicability").to_owned();
            (start, end, text, applicability)
        })
        .collect()
}

/// The column, 1-based, at which a body expression starts in `function_source`: `    return ` takes eleven bytes.
pub const BODY_EXPRESSION_COLUMN: u64 = 12;

/// A function on line 3 whose body, line 4, returns `expression` over its parameters.
pub fn function_source(parameters: &str, result: &str, expression: &str) -> String {
    format!("scope main;\n\nconst value := fn({parameters}) -> {result} {{\n    return {expression};\n}};\n")
}

/// Where the programs these tests build and run are written, under the build's own directory.
const PROGRAM_DIRECTORY: &str = "target/frontend_tests/programs";

/// What `nya run -format json` gave for one program: the exit code, the program's standard output and its standard
/// error, each stream's `output` events joined.
#[derive(PartialEq, Debug)]
pub struct ProgramRun {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

/// The path, relative to the package's directory where the tests run, `program_run` writes the program `name` to.
pub fn program_path(name: &str) -> PathBuf {
    Path::new(PROGRAM_DIRECTORY).join(name).join("main.nl")
}

/// Writes `source` as `PROGRAM_DIRECTORY/<name>/main.nl` and runs it with `nya run -format json` on the real platform.
pub fn program_run(name: &str, source: &str) -> ProgramRun {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = program_path(name);
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let arguments = ["run", &path.to_string_lossy(), "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    let stream = |name: &str| -> String {
        events
            .iter()
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .filter_map(|event| event["text"].as_str())
            .collect()
    };
    ProgramRun { code, stdout: stream("stdout"), stderr: stream("stderr") }
}

/// A program declaring `declarations`, whose `main` declares `locals` and then reports each case: its label is
/// written when its condition holds, `wrong` otherwise. The expected output is every label in order.
pub fn report_program(declarations: &str, locals: &str, cases: &[(&str, &str)]) -> (String, String) {
    let mut source = String::from(
        "scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\n\
         const report := fn(holds: b8, label: *u8, count: u64) {\n    switch holds {\n        \
         case true: { write(1, label, count); };\n        case false: { write(1, \"wrong\\n\", 6); };\n    }\n};\n\n",
    );
    source.push_str(declarations);
    source.push_str("const main := fn() {\n");
    source.push_str(locals);
    let mut expected = String::new();
    for (condition, label) in cases {
        let line = format!("{label}\n");
        source.push_str(&format!("    report({condition}, \"{label}\\n\", {});\n", line.len()));
        expected.push_str(&line);
    }
    source.push_str("};\n");
    (source, expected)
}

/// A source of `lines`, each ended by a newline, so a line's index plus one is its line number.
pub fn program(lines: &[&str]) -> Vec<u8> {
    lines.iter().flat_map(|line| line.bytes().chain(std::iter::once(b'\n'))).collect()
}

/// A diagnostic's primary span: its line, its column and the text it covers.
pub fn primary_site(diagnostic: &serde_json::Value) -> (u64, u64, String) {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic has spans");
    let primary = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
    let text = primary["text"].as_str().expect("a span carries its text").to_owned();
    (primary["line"].as_u64().expect("a line"), primary["column"].as_u64().expect("a column"), text)
}

/// Every line a reader sees of a diagnostic: its message, each span's label and covered text, and each note.
pub fn diagnostic_lines(diagnostic: &serde_json::Value) -> Vec<String> {
    let mut texts: Vec<&str> = vec![diagnostic["message"].as_str().unwrap_or_default()];
    for span in diagnostic["spans"].as_array().into_iter().flatten() {
        texts.extend([span["label"].as_str().unwrap_or_default(), span["text"].as_str().unwrap_or_default()]);
    }
    for note in diagnostic["notes"].as_array().into_iter().flatten() {
        texts.push(note["text"].as_str().unwrap_or_default());
    }
    texts.iter().flat_map(|text| text.lines()).map(str::to_owned).collect()
}

/// Whether a line of the diagnostic holds every one of `words`.
pub fn names_all(diagnostic: &serde_json::Value, words: &[&str]) -> bool {
    let lines = diagnostic_lines(diagnostic);
    words.iter().all(|word| lines.iter().any(|line| line.contains(word)))
}

#[test]
fn r044_integer_conversion_between_integer_types_checks() {
    let platform = platform_with_std(Seed(0));
    let widened = b"scope main;\n\nconst wide := fn(count: u32) -> u64 {\n    return u64.(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, widened);
    assert_eq!((code, diagnostics.len()), (0, 0), "u64.(u32) widens: {diagnostics:?}");
    let narrowed = b"scope main;\n\nconst low := fn(count: u64) -> u8 {\n    return u8.(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, narrowed);
    assert_eq!((code, diagnostics.len()), (1, 1), "u8.(u64) narrows, a std/convert call: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(4), "the error is at the conversion");
    let text = b"scope main;\n\nconst count := fn(text: String) -> u64 {\n    return u64.(text);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, text);
    assert_eq!((code, diagnostics.len()), (1, 1), "u64.(String) is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(4), "the error is at the conversion");
}

#[test]
fn r044_integer_conversion_across_sign_is_an_error() {
    let platform = platform_with_std(Seed(0));
    let cases: [(&[u8], &str); 2] = [
        (b"scope main;\n\nconst wide := fn(small: s8) -> u16 {\n    return u16.(small);\n};\n", "u16.(s8) widens bits"),
        (
            b"scope main;\n\nconst same := fn(count: u32) -> s32 {\n    return s32.(count);\n};\n",
            "s32.(u32) keeps bits",
        ),
    ];
    for (source, what) in cases {
        let (_, code, diagnostics) = check_run(&platform, source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{what} but crosses sign, a std/convert call: {diagnostics:?}");
        assert_eq!(primary_line(&diagnostics[0]), Some(4), "{what}: the error is at the conversion");
    }
}

#[test]
fn r057_scalar_c_import_calls_check() {
    let platform = platform_with_std(Seed(0));
    let call = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn() {\n    let written := write(1, \"hi\\n\", 3);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, call);
    assert_eq!((code, diagnostics.len()), (0, 0), "a scalar C call checks: {diagnostics:?}");
    let wrong = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst work := fn(text: String) {\n    let written := write(text, \"hi\", 2);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, wrong);
    assert_eq!((code, diagnostics.len()), (1, 1), "a String for an s32 is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the argument");
}

/// Codegen names functions of its own under `__nya_`, so no `@c_import` calls one, by its mark or by its name, R-057.
#[test]
fn a_c_import_of_a_symbol_the_compiler_keeps_is_refused_at_its_mark() {
    for (import, place) in [
        ("@c_import(.{ symbol = \"__nya_yield\" }) const kept: fn();", (3, 23)),
        ("@c_import const __nya_kept: fn();", (3, 1)),
    ] {
        let source = format!("scope main;\n\n{import}\n\nconst main := fn() {{ }};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{import}: {diagnostics:?}");
        assert_eq!(checker_codes(&diagnostics), [frontend::diagnostic::Code::MarkInvalid.to_string()], "{import}");
        assert_eq!(diagnostic_positions(&diagnostics), [place], "{import}");
    }
    let source = b"scope main;\n\n@c_import const _nya_free: fn();\n\nconst main := fn() { };\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

#[test]
fn r106_string_literal_is_utf8_with_escapes_and_alone_takes_a_pointer() {
    let platform = platform_with_std(Seed(0));
    let variable = b"scope main;\n\n@c_import const puts: fn(bytes: *u8) -> s32;\n\nconst work := fn(text: String) {\n    let written := puts(text);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, variable);
    assert_eq!((code, diagnostics.len()), (1, 1), "only a literal takes *u8: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the argument");
    let escape = b"scope main;\n\nconst text := fn() -> String {\n    return \"a\\q\";\n};\n";
    let (_, code, diagnostics) = check_run(&platform, escape);
    assert_eq!((code, diagnostics.len()), (1, 1), "an unknown escape is one error: {diagnostics:?}");
    let invalid = b"scope main;\n\nconst text := fn() -> String {\n    return \"\xff\";\n};\n";
    let (_, code, diagnostics) = check_run(&platform, invalid);
    assert_eq!((code, diagnostics.len()), (1, 1), "invalid UTF-8 is one error: {diagnostics:?}");
    let escapes =
        b"scope main;\n\nconst text := fn() -> String {\n    return \"\\n\\t\\0\\\\\\\"\\'\\u{1F600}\";\n};\n";
    let (_, code, diagnostics) = check_run(&platform, escapes);
    assert_eq!((code, diagnostics.len()), (0, 0), "every escape of R-106 checks: {diagnostics:?}");
}

/// The line and column of each diagnostic's first span, in source order.
fn diagnostic_positions(diagnostics: &[serde_json::Value]) -> Vec<(u64, u64)> {
    let mut positions: Vec<(u64, u64)> = diagnostics
        .iter()
        .map(|diagnostic| {
            let span = &diagnostic["spans"][0];
            (span["line"].as_u64().unwrap_or(0), span["column"].as_u64().unwrap_or(0))
        })
        .collect();
    positions.sort_unstable();
    positions
}

/// The codes of a missing scope line and an unreadable file, which no checker refusal carries.
const LOADING_CODES: &[&str] = &["N0001", "N0002"];

/// Each diagnostic's code, asserted to be a checker's: `N` and four digits, R-145, and no loading code.
fn checker_codes(diagnostics: &[serde_json::Value]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            let code = diagnostic["code"].as_str().expect("a diagnostic carries its code").to_owned();
            let shaped =
                code.len() == 5 && code.starts_with('N') && code[1..].bytes().all(|byte| byte.is_ascii_digit());
            assert!(shaped && !LOADING_CODES.contains(&code.as_str()), "a checker's code: {diagnostic}");
            code
        })
        .collect()
}

/// The one code of a write to a place no `mut` marks, R-047, read from a `let` local written: every other such write,
/// a parameter, a field, a `*T`'s pointee or an element of one, carries it too.
fn unmarked_write_code(platform: &Platform) -> String {
    let fixed = b"scope main;\n\nconst main := fn() {\n    let fixed: u32 = 0;\n    fixed = 1;\n};\n";
    let (_, code, diagnostics) = check_run(platform, fixed);
    assert_eq!((code, diagnostics.len()), (1, 1), "a let local is never reassigned: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(5, 5)], "the error is at the assigned place");
    checker_codes(&diagnostics).remove(0)
}

#[test]
fn r047_only_a_let_mut_local_is_reassigned() {
    let platform = platform_with_std(Seed(0));
    let mutable = b"scope main;\n\nconst main := fn() {\n    let mut count: u32 = 0;\n    count = 1;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, mutable);
    assert_eq!((code, diagnostics.len()), (0, 0), "a let mut local is reassigned: {diagnostics:?}");
    let unmarked = unmarked_write_code(&platform);
    let parameter = b"scope main;\n\nconst bump := fn(count: u32) {\n    count = 2;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, parameter);
    assert_eq!((code, diagnostics.len()), (1, 1), "a parameter is a read-only local: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(4, 5)], "the error is at the assigned place");
    assert_eq!(
        checker_codes(&diagnostics),
        std::slice::from_ref(&unmarked),
        "writing a parameter is an unmarked write"
    );
    let fixed_field = b"scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst main := fn() {\n    let point: Point = .{ x = 1, y = 2 };\n    point.x = 3;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, fixed_field);
    assert_eq!((code, diagnostics.len()), (1, 1), "a field of a let local is never written: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(10, 5)], "the error is at the written field");
    assert_eq!(
        checker_codes(&diagnostics),
        std::slice::from_ref(&unmarked),
        "writing a let local's field is an unmarked write"
    );
    let parameter_field = b"scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst f := fn(point: Point) {\n    point.x = 3;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, parameter_field);
    assert_eq!((code, diagnostics.len()), (1, 1), "a field of a by-value parameter is never written: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(9, 5)], "the error is at the written field");
    assert_eq!(
        checker_codes(&diagnostics),
        std::slice::from_ref(&unmarked),
        "writing a parameter's field is an unmarked write"
    );
    let mutable_field = b"scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst main := fn() {\n    let mut point: Point = .{ x = 1, y = 2 };\n    point.x = 3;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, mutable_field);
    assert_eq!((code, diagnostics.len()), (0, 0), "a field of a let mut local is written: {diagnostics:?}");
}

#[test]
fn r047_a_star_mut_pointer_writes_and_a_star_pointer_only_reads() {
    let platform = platform_with_std(Seed(0));
    let writing = b"scope main;\n\nconst Sensor := struct {\n    reading: u32;\n};\n\nconst clear := fn(sensor: *mut Sensor, slot: *mut u32) {\n    sensor.reading = 0;\n    *slot = 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, writing);
    assert_eq!((code, diagnostics.len()), (0, 0), "a *mut T writes what it reaches: {diagnostics:?}");
    let reading = b"scope main;\n\nconst Sensor := struct {\n    reading: u32;\n};\n\nconst clear := fn(sensor: *Sensor, slot: *u32) {\n    sensor.reading = 0;\n    *slot = 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, reading);
    assert_eq!((code, diagnostics.len()), (1, 2), "a *T writes neither a field nor its pointee: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(8, 5), (9, 5)], "each error is at its written place");
    let unmarked = unmarked_write_code(&platform);
    assert_eq!(checker_codes(&diagnostics), [unmarked.clone(), unmarked], "each write through a *T is unmarked");
}

#[test]
fn r047_a_star_mut_pointer_passes_as_a_star_pointer_never_back() {
    let platform = platform_with_std(Seed(0));
    let calls = b"scope main;\n\nconst look := fn(value: *u32) {};\n\nconst change := fn(value: *mut u32) {};\n\nconst main := fn() {\n    let mut count: u32 = 0;\n    look(&mut count);\n    look(&count);\n    change(&mut count);\n    change(&count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, calls);
    assert_eq!((code, diagnostics.len()), (1, 1), "only a *T for a *mut T is refused: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(12, 12)], "the error is at the argument");
    let refusal = checker_codes(&diagnostics).remove(0);
    assert_ne!(refusal, unmarked_write_code(&platform), "a *T for a *mut T is a type error, no unmarked write");
}

#[test]
fn r050_a_body_returns_only_through_return() {
    let platform = platform_with_std(Seed(0));
    let missing = b"scope main;\n\nconst one := fn() -> u32 {\n    let value: u32 = 1;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, missing);
    assert_eq!((code, diagnostics.len()), (1, 1), "a value-returning body without return: {diagnostics:?}");
    let lines: Vec<u64> = diagnostic_positions(&diagnostics).iter().map(|(line, _)| *line).collect();
    assert!(lines.len() == 1 && (3..=5).contains(&lines[0]), "the error is within the function: {diagnostics:?}");
    let unmarked = unmarked_write_code(&platform);
    let missing_code = checker_codes(&diagnostics).remove(0);
    assert_ne!(missing_code, unmarked, "a missing return is its own refusal");
    let trailing = b"scope main;\n\nconst two := fn() -> u32 {\n    2\n};\n";
    let (_, code, diagnostics) = check_run(&platform, trailing);
    assert_eq!((code, diagnostics.len()), (1, 1), "a body's last expression is never its value: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(4, 5)], "the error is at the bare value");
    assert_ne!(checker_codes(&diagnostics).remove(0), unmarked, "a bare value ending a body is its own refusal");
    let returning = b"scope main;\n\n@c_import const exit: fn(status: s32) -> noreturn;\n@c_import const abs: fn(value: s32) -> s32;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n\nconst parity := fn(value: u32) -> u32 {\n    return switch (value % 2) == 0 {\n        case true: { 0 };\n        case false: { 1 };\n    };\n};\n\nconst stop := fn() -> u32 {\n    exit(3);\n};\n\nconst nothing := fn() {\n    let value: u32 = 1;\n};\n\nconst twice := fn(value: u32) -> u32 {\n    const double := fn(input: u32) -> u32 {\n        return input * 2;\n    };\n    return double(value);\n};\n\nconst magnitude := fn(value: s32) -> s32 {\n    return abs(value);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, returning);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "every form that ends in return or may reach its end: {diagnostics:?}"
    );
}

#[test]
fn r247_meta_element_steps_a_pointer_keeping_its_mut() {
    let platform = platform_with_std(Seed(0));
    let stepping = b"scope main;\n\nconst meta := scope \"std/meta\";\n\nconst Reading := struct {\n    value: u64;\n};\n\nconst second := fn(readings: *Reading) -> u64 {\n    return meta.element(readings, 1).value;\n};\n\nconst clear := fn(readings: *mut Reading) {\n    meta.element(readings, 1).value = 0;\n};\n\nconst spoil := fn(readings: *Reading) {\n    meta.element(readings, 1).value = 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, stepping);
    assert_eq!((code, diagnostics.len()), (1, 1), "an element of a *T is read only: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(18, 5)], "the error is at the written element's field");
    let unmarked = unmarked_write_code(&platform);
    assert_eq!(checker_codes(&diagnostics), [unmarked], "writing an element of a *T is an unmarked write");
}

/// Checks `source` and asserts it gives exactly one error diagnostic, on the line holding `needle`.
pub fn check_one_error(platform: &Platform, source: &[u8], needle: &str, why: &str) {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{why}: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{why}: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(line_of(source, needle)), "{why}: at `{needle}`");
}

pub const GEOMETRY_PATH: &str = "/project/geometry.nl";

pub const GEOMETRY_FIELDS: &[u8] = br"scope geometry;

pub const Point := struct {
    x: s32;
    y: s32;
};

pub const Shape := union {
    circle: s32;
    empty;
};
";

#[test]
fn r028_fields_read_anywhere_and_write_only_through_mut() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(GEOMETRY_PATH), GEOMETRY_FIELDS).expect("the simulated file system writes");
    let reached = br#"scope main;

const geometry := scope "geometry";

const sum := fn(point: *geometry.Point) -> s32 {
    return point.x + point.y;
};

const moved := fn(point: *mut geometry.Point) {
    point.x = point.y;
};

const radius := fn(shape: geometry.Shape) -> s32 {
    return switch shape {
        case .circle(value): { value };
        case .empty: { 0 };
    };
};

const main := fn() {
    let mut point: geometry.Point = .{ x = 1, y = 2 };
    point.y = point.x;
    moved(&mut point);
    let total := sum(&point);
    let size := radius(.circle(3));
};
"#;
    let (_, code, diagnostics) = check_run(&platform, reached);
    assert_eq!((code, diagnostics.len()), (0, 0), "fields of another scope's types read and write: {diagnostics:?}");
    let local = br#"scope main;

const geometry := scope "geometry";

const main := fn() {
    let point: geometry.Point = .{ x = 1, y = 2 };
    point.y = 3;
};
"#;
    check_one_error(&platform, local, "point.y = 3;", "a field of a local without `mut` is read-only");
    let pointer = br#"scope main;

const geometry := scope "geometry";

const moved := fn(point: *geometry.Point) {
    point.x = 3;
};
"#;
    check_one_error(&platform, pointer, "point.x = 3;", "a field reached through a `*T` is read-only");
}

#[test]
fn r030_integer_scalars_and_b8_without_arithmetic_order_or_bitwise() {
    let platform = platform_with_std(Seed(0));
    let scalars = br"scope main;

const unsigned := fn(a: u8, b: u16, c: u32, d: u64) -> b8 {
    return a == a;
};

const signed := fn(f: s8, g: s16, h: s32, i: s64) -> b8 {
    return f == f;
};

const same := fn(left: b8, right: b8) -> b8 {
    return left == right;
};

const differ := fn(left: b8, right: b8) -> b8 {
    return left != right;
};

const main := fn() {
    let flag: b8 = true;
    let other: b8 = false;
    let equal := same(flag, other);
};
";
    let (_, code, diagnostics) = check_run(&platform, scalars);
    assert_eq!((code, diagnostics.len()), (0, 0), "every integer scalar and b8's `==` and `!=` check: {diagnostics:?}");
    for (operator, why) in
        [("+", "b8 has no arithmetic"), ("<", "b8 has no order"), ("&", "b8 has no bitwise operator")]
    {
        let source = format!(
            "scope main;

const combined := fn(left: b8, right: b8) -> b8 {{
    return left {operator} right;
}};
"
        );
        check_one_error(&platform, source.as_bytes(), "return left", why);
    }
    let literal = b"scope main;\n\nconst main := fn() {\n    let flag: b8 = 1;\n};\n";
    check_one_error(&platform, literal, "let flag", "no integer converts to b8 implicitly");
    let integer = b"scope main;\n\nconst truth := fn(count: u8) -> b8 {\n    return count;\n};\n";
    check_one_error(&platform, integer, "return count;", "a u8 is no b8");
    let int = b"scope main;\n\nconst main := fn() {\n    let count: int = 3;\n};\n";
    check_one_error(&platform, int, "let count: int", "there is no int");
}

#[test]
fn r113_address_of_gives_pointer_and_mut_only_through_mut() {
    let platform = platform_with_std(Seed(0));
    let places = br"scope main;

const LIMIT: s32 = 3;

const Point := struct {
    x: s32;
    y: s32;
};

const moved := fn(point: *mut Point) {
    let x := &mut point.x;
    *x = 3;
};

const main := fn() {
    let mut count: s32 = 1;
    let reader := &count;
    let writer := &mut count;
    *writer = 2;
    let read: s32 = *reader;
    let mut point: Point = .{ x = 1, y = 2 };
    let field := &mut point.y;
    *field = 4;
    moved(&mut point);
    let view := &point;
    let x: s32 = view.x;
    let whole: Point = *view;
    let ceiling: *s32 = &LIMIT;
    let bound: s32 = *ceiling;
};
";
    let (_, code, diagnostics) = check_run(&platform, places);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`&` and `&mut` over locals and fields and `&` of a constant check: {diagnostics:?}"
    );
    let constant = b"scope main;\n\nconst LIMIT: s32 = 3;\n\nconst main := fn() {\n    let writer := &mut LIMIT;\n};\n";
    check_one_error(&platform, constant, "&mut LIMIT", "a constant is read-only memory, so `&mut` of it is an error");
    let local = b"scope main;\n\nconst main := fn() {\n    let count: s32 = 1;\n    let writer := &mut count;\n};\n";
    check_one_error(&platform, local, "&mut count", "`&mut` needs a `let mut` local");
    let field = br"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const main := fn() {
    let point: Point = .{ x = 1, y = 2 };
    let writer := &mut point.x;
};
";
    check_one_error(&platform, field, "&mut point.x", "`&mut` of a field needs it reached through `mut`");
    let through = br"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const moved := fn(point: *Point) {
    let writer := &mut point.x;
};
";
    check_one_error(&platform, through, "&mut point.x", "`&mut` of a field through a `*T` is an error");
    let write = br"scope main;

const main := fn() {
    let mut count: s32 = 1;
    let reader := &count;
    *reader = 2;
};
";
    check_one_error(&platform, write, "*reader = 2;", "a `*T` writes nothing");
    let deep = br"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const deep := fn(pointer: *Point) -> s32 {
    let inner: *Point = pointer;
    let outer := &inner;
    return outer.x;
};
";
    check_one_error(&platform, deep, "return outer.x;", "an expression dereferences at most one level");
}

#[test]
fn r283_pointer_read_where_value_is_wanted_checks() {
    let platform = platform_with_std(Seed(0));
    let read = br"scope main;

const pointee := fn(pointer: *s32) -> s32 {
    return pointer;
};

const doubled := fn(value: s32) -> s32 {
    return value + value;
};

const main := fn() {
    let mut count: s32 = 3;
    let pointer := &count;
    let copy: s32 = pointer;
    let again := pointee(pointer);
    let twice := doubled(pointer);
    let writer := &mut count;
    let held: s32 = writer;
    *writer = copy;
};
";
    let (_, code, diagnostics) = check_run(&platform, read);
    assert_eq!((code, diagnostics.len()), (0, 0), "a `*s32` and a `*mut s32` read as an `s32`: {diagnostics:?}");
    let pointee = br"scope main;

const main := fn() {
    let count: s32 = 3;
    let pointer := &count;
    let copy: u32 = pointer;
};
";
    check_one_error(&platform, pointee, "let copy: u32", "the read gives the pointee's type, an s32 for a u32");
    let write = br"scope main;

const main := fn() {
    let mut count: s32 = 3;
    let mut writer := &mut count;
    writer = 4;
};
";
    check_one_error(&platform, write, "writer = 4;", "a write goes through `*`, never through the read");
}

#[test]
fn r284_labelled_block_breaks_and_values_check() {
    let platform = platform_with_std(Seed(0));
    let blocks = br"scope main;

const search := fn(target: s32) -> s32 {
    let found := block:scan {
        let mut index: s32 = 0;
        loop limit iterations 10 {
            switch index == target {
                case true: { break scan index; };
                case false: {};
            }
            switch index == 6 {
                case true: { break; };
                case false: {};
            }
            index = index + 1;
        }
        9
    };
    return found;
};

const main := fn() {
    let mut count: s32 = 1;
    block:skip {
        count = 2;
        {
            switch count == 2 {
                case true: { break skip; };
                case false: {};
            }
        }
        count = 5;
    }
    let result: s32 = search(count);
};
";
    let (_, code, diagnostics) = check_run(&platform, blocks);
    assert_eq!((code, diagnostics.len()), (0, 0), "labelled blocks with and without values check: {diagnostics:?}");
    let bare = b"scope main;\n\nconst main := fn() {\n    let value: s32 = block:early { break early; };\n};\n";
    check_one_error(&platform, bare, "block:early", "a block left by a bare `break name;` is void");
    let looped = b"scope main;\n\nconst main := fn() {\n    let value: s32 = loop limit iterations 3 { break; };\n};\n";
    check_one_error(&platform, looped, "let value", "a loop a `break` leaves is void");
    let endless = b"scope main;\n\nconst main := fn() {\n    let value: s32 = loop limit none {};\n};\n";
    let (_, code, diagnostics) = check_run(&platform, endless);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a loop no `break` leaves is noreturn, which fits an s32: {diagnostics:?}"
    );
    let continued = b"scope main;\n\nconst main := fn() {\n    block:outer {\n        continue outer;\n    }\n};\n";
    check_one_error(&platform, continued, "continue outer;", "`continue` on a block is an error");
    let valued = br"scope main;

const main := fn() {
    loop:outer limit iterations 3 {
        break outer 1;
    }
};
";
    check_one_error(&platform, valued, "break outer 1;", "`break name value;` leaves only a labelled block");
    let escaping = br"scope main;

const main := fn() {
    block:outer {
        const leave := fn() {
            break outer;
        };
    }
};
";
    check_one_error(&platform, escaping, "break outer;", "a `break` never leaves its function");
}

#[test]
fn r284_loop_label_stands_before_the_limit_and_break_and_continue_name_it() {
    let platform = platform_with_std(Seed(0));
    let labelled = br"scope main;

const main := fn() {
    let mut row: s32 = 0;
    loop:outer limit iterations 10 {
        row = row + 1;
        loop:inner limit none {
            switch row == 4 {
                case true: { break outer; };
                case false: {};
            }
            switch row == 2 {
                case true: { continue outer; };
                case false: { break inner; };
            }
        }
    }
};
";
    let (_, code, diagnostics) = check_run(&platform, labelled);
    assert_eq!((code, diagnostics.len()), (0, 0), "a labelled loop is left and continued by name: {diagnostics:?}");
    let after = b"scope main;\n\nconst main := fn() {\n    loop limit iterations 3 :outer { break outer; }\n};\n";
    let (_, code, diagnostics) = check_run(&platform, after);
    let line = diagnostics.first().and_then(primary_line);
    assert_eq!((code, line), (1, Some(4)), "a label after the `limit` clause is an error: {diagnostics:?}");
    for statement in ["break inner;", "continue inner;"] {
        let source = format!(
            "scope main;\n\nconst main := fn() {{\n    loop:outer limit iterations 3 {{\n        {statement}\n    }}\n}};\n"
        );
        check_one_error(&platform, source.as_bytes(), statement, "no enclosing loop has the label `inner`");
    }
}

/// `nya check` over one source at `SOURCE_PATH` on a platform from seed 0.
fn check_source(source: &str) -> (u8, Vec<serde_json::Value>) {
    check_path(&platform_with_std(Seed(0)), SOURCE_PATH, source.as_bytes())
}

/// The line of a diagnostic's primary span.
fn primary_line(diagnostic: &serde_json::Value) -> Option<u64> {
    primary_span(diagnostic)["line"].as_u64()
}

/// The lines of every span of a diagnostic.
fn span_lines(diagnostic: &serde_json::Value) -> Vec<u64> {
    let spans = diagnostic["spans"].as_array().map(Vec::as_slice).unwrap_or_default();
    spans.iter().filter_map(|span| span["line"].as_u64()).collect()
}

/// A diagnostic's words in reading order: its message, its span labels, then its notes.
fn diagnostic_text(diagnostic: &serde_json::Value) -> String {
    let mut text = diagnostic["message"].as_str().unwrap_or_default().to_owned();
    for span in diagnostic["spans"].as_array().map(Vec::as_slice).unwrap_or_default() {
        text.push('\n');
        text.push_str(span["label"].as_str().unwrap_or_default());
    }
    for note in diagnostic["notes"].as_array().map(Vec::as_slice).unwrap_or_default() {
        text.push('\n');
        text.push_str(note["text"].as_str().unwrap_or_default());
    }
    text
}

const ORDER_FREE: &str = "scope main;

const start := fn(reading: *Reading) -> u32 {
    return scaled(reading.sensor, FACTOR);
};

const scaled := fn(value: u32, factor: u32) -> u32 {
    return value * factor;
};

const Reading := struct {
    sensor: u32;
    next: *Reading;
    unit: Unit;
};

const Unit := struct {
    divisor: u32;
};

const FACTOR: u32 = 4;
";

#[test]
fn r198_declarations_resolve_in_any_order() {
    let (code, diagnostics) = check_source(ORDER_FREE);
    assert_eq!((code, diagnostics.len()), (0, 0), "every use above its declaration resolves: {diagnostics:?}");
    let renamed = ORDER_FREE.replace("const FACTOR: u32", "const FACTORS: u32");
    let (code, diagnostics) = check_source(&renamed);
    assert_eq!((code, diagnostics.len()), (1, 1), "a name declared nowhere is one error: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(line_of(renamed.as_bytes(), "FACTOR)")), "the error is at the use");
    let mistyped = ORDER_FREE.replace("scaled(reading.sensor, FACTOR)", "scaled(reading.unit, FACTOR)");
    let (code, diagnostics) = check_source(&mistyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "the field's type declared below is a Unit: {diagnostics:?}");
    assert_eq!(
        primary_line(&diagnostics[0]),
        Some(line_of(mistyped.as_bytes(), "reading.unit")),
        "the error is at the field"
    );
}

#[test]
fn r102_a_constant_has_the_type_before_its_literal_without_its_value() {
    for sizes in ["SIZES: u64[3] = .{", "SIZES := u64[3].{"] {
        let source = format!(
            "scope main;\n\nconst {sizes} SIZES.count, 1, 2 }};\n\nconst size_first := fn() -> u64 {{\n    return SIZES[0];\n}};\n"
        );
        let (code, diagnostics) = check_source(&source);
        assert_eq!((code, diagnostics.len()), (0, 0), "{sizes}: {diagnostics:?}");
    }
}

const CYCLE_MAIN: &str = "scope main;

const scaled := fn(pair: partner.Pair) -> u32 {
    return pair.high * partner.SCALE;
};

const partner := scope \"partner\";

pub const leaf := fn(value: u32) -> u32 {
    return value;
};

const start := fn() -> u32 {
    return partner.middle(3);
};
";

const PARTNER_PATH: &str = "/project/partner.nl";

const CYCLE_PARTNER: &str = "scope partner;

const main := scope \"main\";

pub const SCALE: u32 = 2;

pub const Pair := struct {
    low: u32;
    high: u32;
};

pub const middle := fn(value: u32) -> u32 {
    return main.leaf(value);
};
";

#[test]
fn r198_imports_cycle_and_call_back_and_forth() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(PARTNER_PATH), CYCLE_PARTNER.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&platform, SOURCE_PATH, CYCLE_MAIN.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "two files importing each other check: {diagnostics:?}");
    let partner_wrong = CYCLE_PARTNER.replace("main.leaf(value)", "main.leaf(value, value)");
    platform.files.write(Path::new(PARTNER_PATH), partner_wrong.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&platform, SOURCE_PATH, CYCLE_MAIN.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "the call back through the cycle is checked: {diagnostics:?}");
    let primary = primary_span(&diagnostics[0]);
    let location = (primary["file"].as_str(), primary["line"].as_u64());
    let line = line_of(partner_wrong.as_bytes(), "main.leaf(");
    assert_eq!(location, (Some(PARTNER_PATH), Some(line)), "the error is at the call in partner.nl");
    platform.files.write(Path::new(PARTNER_PATH), CYCLE_PARTNER.as_bytes()).expect("the simulated file system writes");
    let line = line_of(CYCLE_MAIN.as_bytes(), "partner.SCALE");
    for (what, source) in [
        ("a field of the other module's type", CYCLE_MAIN.replace("pair.high", "pair.top")),
        ("a constant the other module never declares", CYCLE_MAIN.replace("partner.SCALE", "partner.SCALES")),
    ] {
        let (code, diagnostics) = check_path(&platform, SOURCE_PATH, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
        let primary = primary_span(&diagnostics[0]);
        let location = (primary["file"].as_str(), primary["line"].as_u64());
        assert_eq!(location, (Some(SOURCE_PATH), Some(line)), "{what} is an error at its use above the import");
    }
}

const SELF_BY_VALUE: &str = "scope main;

const Node := struct { value: u32; next: Node; };
";

const SELF_BY_POINTER: &str = "scope main;

const Node := struct { value: u32; next: *Node; };
";

#[test]
fn r198_type_containing_itself_by_value_is_one_cycle_error() {
    let (code, diagnostics) = check_source(SELF_BY_POINTER);
    assert_eq!((code, diagnostics.len()), (0, 0), "a pointer's layout needs no pointee layout: {diagnostics:?}");
    let (code, diagnostics) = check_source(SELF_BY_VALUE);
    assert_eq!((code, diagnostics.len()), (1, 1), "a field of its own type by value is one cycle: {diagnostics:?}");
    let (line, column) = position(SELF_BY_VALUE.as_bytes(), "Node; }");
    assert_eq!(primary_site(&diagnostics[0]), (line, column, "Node".to_owned()), "the cycle is at the field's type");
    assert!(diagnostic_text(&diagnostics[0]).contains("Node"), "the cycle names its step: {diagnostics:?}");
}

/// Two cycles whose steps the file states largest key first, so a report in file order would start at the wrong step.
/// Each runs on the `SimulatedExecutor` its platform's seed schedules.
const MUTUAL_TYPES: &str = "scope main;

const Beta := struct { alpha: Alpha; };

const Alpha := struct { beta: Beta; };
";

const MUTUAL_VALUES: &str = "scope main;

const SECOND := FIRST;

const FIRST := SECOND;
";

const SCHEDULE_SEED_COUNT: u64 = 32;

#[test]
fn r198_cycle_reported_once_from_its_smallest_key_under_any_schedule() {
    // Each cycle's smallest key, its other step, and the use through which each needs the other.
    let cases = [
        (MUTUAL_TYPES, "Alpha", "Beta", "Beta; };", "Alpha; };"),
        (MUTUAL_VALUES, "FIRST", "SECOND", "SECOND;", "FIRST;"),
    ];
    for (source, smallest, other, smallest_use, other_use) in cases {
        let (code, first) = check_source(source);
        assert_eq!((code, first.len()), (1, 1), "one cycle is one diagnostic: {first:?}");
        let text = diagnostic_text(&first[0]);
        let (smallest_at, other_at) = (text.find(smallest), text.find(other));
        assert!(
            smallest_at.is_some() && other_at.is_some() && smallest_at < other_at,
            "the cycle names each step from `{smallest}`, the smallest key: {text}"
        );
        let (line, column) = position(source.as_bytes(), smallest_use);
        assert_eq!(primary_site(&first[0]), (line, column, other.to_owned()), "it starts at `{smallest}`'s use");
        let (line, column) = position(source.as_bytes(), other_use);
        let secondary: Vec<(Option<u64>, Option<u64>, Option<&str>)> = first[0]["spans"]
            .as_array()
            .expect("a diagnostic has spans")
            .iter()
            .filter(|span| span["primary"] == false)
            .map(|span| (span["line"].as_u64(), span["column"].as_u64(), span["text"].as_str()))
            .collect();
        assert_eq!(secondary, [(Some(line), Some(column), Some(smallest))], "`{other}`'s use is a secondary span");
        for seed in 1..SCHEDULE_SEED_COUNT {
            let (code, diagnostics) = check_path(&platform_with_std(Seed(seed)), SOURCE_PATH, source.as_bytes());
            assert_eq!((code, &diagnostics), (1, &first), "schedule seed {seed} reports the cycle alike");
        }
    }
}

const FORMS: &str = "scope main;

const io := scope \"std/io\";

const STEP_COUNT := 64;
const FLOOR: u32 = 2;

const Counter := struct {
    clicks: u32 = 0;
};

const counted := fn(counter: *Counter, extra: u32) -> u32 {
    const STEP: u32 = 1;
    let base := counter.clicks;
    let floor: u32 = FLOOR;
    let mut total: u32 = 0;
    total = base + extra;
    total = total + STEP;
    return total + floor;
};

const main := fn() {
    io.println(\"counted\");
};
";

#[test]
fn r210_const_and_let_forms_name_every_value() {
    let (code, diagnostics) = check_source(FORMS);
    assert_eq!((code, diagnostics.len()), (0, 0), "const, let and let mut in their forms check: {diagnostics:?}");
    let cases = [
        ("const STEP: u32 = 1;", "const STEP: u32 = \"one\";", "const STEP:", "a stated type the value does not fit"),
        ("let base := counter.clicks;", "let base := counter;", "base + extra", "a type `:=` inferred from the value"),
    ];
    for (declaration, mutated, needle, what) in cases {
        let source = FORMS.replace(declaration, mutated);
        let (code, diagnostics) = check_source(&source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
        let line = line_of(source.as_bytes(), needle);
        assert_eq!(primary_line(&diagnostics[0]), Some(line), "{what} is an error at `{needle}`");
    }
}

const MEMBER: &str = "scope main;

const Counter := struct {
    clicks: u32;
};

const Counter.doubled := fn(counter: *Counter) -> u32 {
    return counter.clicks + counter.clicks;
};

const twice := fn(counter: *Counter) -> u32 {
    return Counter.doubled(counter);
};
";

#[test]
fn r210_member_form_declares_a_constant_on_a_type() {
    let (code, diagnostics) = check_source(MEMBER);
    assert_eq!((code, diagnostics.len()), (0, 0), "the member is called through its type: {diagnostics:?}");
    let missing = MEMBER.replace("Counter.doubled(counter)", "Counter.tripled(counter)");
    let (code, diagnostics) = check_source(&missing);
    assert_eq!((code, diagnostics.len()), (1, 1), "a member the type never declares is one error: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(line_of(missing.as_bytes(), "Counter.tripled")), "at the call");
    let mistyped = MEMBER.replace("return counter.clicks + counter.clicks;", "return counter;");
    let (code, diagnostics) = check_source(&mistyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "the member's body is checked as any function's: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(line_of(mistyped.as_bytes(), "return counter;")), "at the return");
}

const CONSTANT_FROM_PARAMETER: &str = "scope main;

const limited := fn(count: u32) -> u32 {
    const LIMIT: u32 = count;
    return LIMIT;
};
";

#[test]
fn r210_const_in_a_body_is_evaluated_at_compile_time() {
    let (code, diagnostics) = check_source(CONSTANT_FROM_PARAMETER);
    assert_eq!((code, diagnostics.len()), (1, 1), "a parameter is no compile time value: {diagnostics:?}");
    let line = line_of(CONSTANT_FROM_PARAMETER.as_bytes(), "const LIMIT");
    assert_eq!(primary_line(&diagnostics[0]), Some(line), "the error is at the constant");
}

#[test]
fn r210_let_and_parameters_are_never_reassigned() {
    let local =
        "scope main;\n\nconst once := fn() -> u32 {\n    let count: u32 = 1;\n    count = 2;\n    return count;\n};\n";
    let (code, diagnostics) = check_source(local);
    assert_eq!((code, diagnostics.len()), (1, 1), "a let is never reassigned: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(5), "the error is at the assignment");
    let parameter = "scope main;\n\nconst once := fn(count: u32) -> u32 {\n    count = 2;\n    return count;\n};\n";
    let (code, diagnostics) = check_source(parameter);
    assert_eq!((code, diagnostics.len()), (1, 1), "a parameter is a read-only local: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(4), "the error is at the assignment");
    let mutable = "scope main;\n\nconst twice := fn() -> u32 {\n    let mut count: u32 = 1;\n    count = 2;\n    return count;\n};\n";
    let (code, diagnostics) = check_source(mutable);
    assert_eq!((code, diagnostics.len()), (0, 0), "a let mut is reassigned: {diagnostics:?}");
}

#[test]
fn r210_mut_local_from_untyped_literals_states_its_type() {
    let untyped =
        "scope main;\n\nconst count_frames := fn() {\n    let mut frames := 0;\n    frames = frames + 1;\n};\n";
    let (code, diagnostics) = check_source(untyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "a let mut from a literal alone states its type: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(4), "the error is at the let");
    let typed =
        "scope main;\n\nconst count_frames := fn() {\n    let mut frames: u64 = 0;\n    frames = frames + 1;\n};\n";
    let (code, diagnostics) = check_source(typed);
    assert_eq!((code, diagnostics.len()), (0, 0), "the typed counter checks: {diagnostics:?}");
    let read_only =
        "scope main;\n\nconst offset_start := fn() -> s32 {\n    let offset := 0;\n    return offset;\n};\n";
    let (code, diagnostics) = check_source(read_only);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a read-only let from a literal alone needs no type: {diagnostics:?}"
    );
}

#[test]
fn r210_file_scope_holds_only_const() {
    let (code, diagnostics) = check_source("scope main;\n\nlet count: u32 = 0;\n");
    assert_eq!((code, diagnostics.len()), (1, 1), "a file level let is one error: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(3), "the error is at the let");
}

/// The `let` alone is in doubt: what stands before and after it is checked, and a use of its name is not missed too.
#[test]
fn a_file_level_let_hides_no_other_mistake() {
    let wrong = "return true;";
    let source = format!(
        "scope main;\n\nconst before := fn() -> u32 {{\n    {wrong}\n}};\nlet count: u32 = 0;\n\n\
         const after := fn() -> u32 {{\n    {wrong}\n}};\n\nconst uses := fn() -> u32 {{\n    return count;\n}};\n"
    );
    let mut found = check_alone(&source);
    found.sort_by_key(|(_, line)| *line);
    assert_eq!(found, expected(&[("N0009", 4), ("N0003", 6), ("N0009", 9)]));
    let kept = check_alone("scope main;\n\nconst LIMIT: u32 = true;\nlet count: u32 = LIMIT;\n");
    assert_eq!(kept.len(), 2, "`LIMIT` is whole, so its own mistake is reported: {kept:?}");
}

/// `String` attaches `==` and `!=` with R-110, which read their operands through pointers, R-283. Its order waits
/// for `Order` and `String.compare`, so it is no mistake meanwhile.
#[test]
fn strings_compare_for_equality_and_their_order_waits() {
    const WAITS: (u8, &str) = (2, "nya check: not supported yet: P3\n");
    for (operator, expected) in
        [("==", (0, "")), ("!=", (0, "")), ("<", WAITS), ("<=", WAITS), (">", WAITS), (">=", WAITS)]
    {
        for (left, right) in [("String", "String"), ("*String", "String"), ("*mut String", "*String")] {
            let source = format!(
                "scope main;\n\nconst f := fn(a: {left}, b: {right}) -> b8 {{\n    return a {operator} b;\n}};\n"
            );
            let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
            assert_eq!((code, errors.as_str()), expected, "{left} {operator} {right}");
        }
    }
    let sum = "scope main;\n\nconst f := fn(a: String, b: String) -> String {\n    return a + b;\n};\n";
    assert_eq!(check_alone(sum), expected(&[("N0015", 4)]), "no operator joins two strings, R-112");
}

/// P6 induces `==` over a struct and a union, R-237, and no order.
#[test]
fn an_equality_of_structs_and_unions_waits_for_its_phase() {
    let program = |declaration: &str, parameter: &str, operator: &str| {
        format!(
            "scope main;\n\nconst f := fn(a: {parameter}, b: Point) -> b8 {{\n    return a {operator} b;\n}};\n\n\
             const Point := {declaration};\n"
        )
    };
    for declaration in ["struct { x: u32; }", "union { near: u32; far; }"] {
        for (parameter, operator) in [("Point", "=="), ("Point", "!="), ("*Point", "==")] {
            let source = program(declaration, parameter, operator);
            let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
            assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P6\n"), "{source}");
        }
        for operator in ["<", "+"] {
            let source = program(declaration, "Point", operator);
            assert_eq!(check_alone(&source), expected(&[("N0015", 4)]), "{source}");
        }
    }
}

const NESTED_SCOPE: &str = "scope main;

const outer := fn(count: u32) -> u32 {
    const LIMIT: u32 = 2;
    let hidden: u32 = 1;
    const inner := fn() -> u32 {
        return LIMIT;
    };
    return inner() + hidden;
};
";

#[test]
fn r210_function_sees_its_constants_and_no_enclosing_local() {
    let (code, diagnostics) = check_source(NESTED_SCOPE);
    assert_eq!((code, diagnostics.len()), (0, 0), "an inner function sees an enclosing constant: {diagnostics:?}");
    for name in ["hidden", "count"] {
        let source = NESTED_SCOPE.replace("return LIMIT;", &format!("return {name};"));
        let (code, diagnostics) = check_source(&source);
        assert_eq!((code, diagnostics.len()), (1, 1), "the enclosing `{name}` is no name here: {diagnostics:?}");
        let line = line_of(source.as_bytes(), &format!("return {name};"));
        assert_eq!(primary_line(&diagnostics[0]), Some(line), "the error is at the use");
    }
}

const SHADOW_ALLOWED: &str = "scope main;

const Sample := union {
    counted: u32;
    missing;
};

const shadow := fn(count: u32, flag: b8, sample: Sample) -> u32 {
    let base: u32 = 1;
    switch flag {
        case true: {
            let count: u32 = 2;
            let base: u32 = 3;
            return count + base;
        };
        case false: {};
    }
    switch sample {
        case .counted(count): {
            return count;
        };
        case .missing: {};
    }
    return count + base;
};
";

const SHADOW_MUTABLE: &str = "scope main;

const shadow := fn(flag: b8) -> u32 {
    let mut total: u32 = 1;
    switch flag {
        case true: {
            let total: u32 = 2;
            return total;
        };
        case false: {};
    }
    total = total + 1;
    return total;
};
";

const SHADOW_MUTABLE_BY_PATTERN: &str = "scope main;

const Sample := union {
    counted: u32;
    missing;
};

const shadow := fn(sample: Sample) -> u32 {
    let mut count: u32 = 1;
    switch sample {
        case .counted(count): {
            return count;
        };
        case .missing: {};
    }
    count = count + 1;
    return count;
};
";

const BOUND_TWICE: &str = "scope main;

const twice := fn() -> u32 {
    let value: u32 = 1;
    let value: u32 = 2;
    return value;
};
";

const SHADOW_CONSTANT: &str = "scope main;

const scale := fn(value: u32) -> u32 {
    return value + value;
};

const shadow := fn() -> u32 {
    let scale: u32 = 5;
    return scale;
};
";

#[test]
fn r210_shadowing_only_parameters_and_read_only_locals() {
    let (code, diagnostics) = check_source(SHADOW_ALLOWED);
    assert_eq!((code, diagnostics.len()), (0, 0), "an inner let or payload binding shadows: {diagnostics:?}");
    let cases = [
        (SHADOW_MUTABLE, "let mut total", "let total", "shadowing an outer let mut"),
        (SHADOW_MUTABLE_BY_PATTERN, "let mut count", ".counted(count)", "a binding shadowing an outer let mut"),
        (BOUND_TWICE, "let value: u32 = 1", "let value: u32 = 2", "binding one name twice in one block"),
        (SHADOW_CONSTANT, "const scale", "let scale", "shadowing a constant"),
    ];
    for (source, first, second, what) in cases {
        let (code, diagnostics) = check_source(source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
        let lines = span_lines(&diagnostics[0]);
        for needle in [first, second] {
            assert!(lines.contains(&line_of(source.as_bytes(), needle)), "{what} names `{needle}`: {diagnostics:?}");
        }
    }
}

const LOCAL_NAMED_AS_PRELUDE_TYPE: &str = "scope main;

const Row := struct {
    walk: u32;
    next: u32;
};

const Row.within := fn(row: *Row, more: u32) -> u32 {
    return row.walk + more;
};

const Row.chosen := fn(Range: Row) -> u32 {
    let first := Range.walk;
    let second: u32 = Range.next;
    return first + second + Range.within(4);
};
";

/// The prelude attaches `walk`, `next` and `within` to its own `Range`, and none of them is the local's, R-210.
#[test]
fn a_member_of_a_local_named_as_a_type_of_the_prelude_is_the_locals() {
    let (code, diagnostics) = check_source(LOCAL_NAMED_AS_PRELUDE_TYPE);
    assert_eq!((code, diagnostics.len()), (0, 0), "the local's fields and its method: {diagnostics:?}");
}

const PAYLOADS: &str = "scope main;

const Pair := struct {
    low: u32;
    high: u32;
};

const Sample := union {
    counted: u32;
    pair: Pair;
    pointed: *Pair;
    missing;
};

const first := fn(sample: Sample) -> u32 {
    return switch sample {
        case .counted(count): { count };
        case .pair(pair): { pair.high };
        case .pointed(pointer): { pointer.low };
        case .missing: { 0 };
    };
};
";

const PAYLOAD_MISTYPED: &str = "scope main;

const Sample := union {
    counted: u32;
    flagged: b8;
    missing;
};

const flag := fn(sample: Sample) -> b8 {
    return switch sample {
        case .counted(count): { count };
        case .flagged(flagged): { flagged };
        case .missing: { false };
    };
};
";

const VARIANT_UNKNOWN: &str = "scope main;

const Sample := union {
    counted: u32;
    missing;
};

const first := fn(sample: Sample) -> u32 {
    return switch sample {
        case .counted(count): { count };
        case .absent: { 0 };
        case .missing: { 0 };
    };
};
";

#[test]
fn r211_switch_binds_each_variant_payload_by_its_type() {
    let (code, diagnostics) = check_source(PAYLOADS);
    assert_eq!((code, diagnostics.len()), (0, 0), "each arm binds its variant's payload: {diagnostics:?}");
    let (code, diagnostics) = check_source(PAYLOAD_MISTYPED);
    assert_eq!((code, diagnostics.len()), (1, 1), "a u32 payload is no b8: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(line_of(PAYLOAD_MISTYPED.as_bytes(), ".counted(count)")));
}

#[test]
fn r211_switch_names_only_declared_variants() {
    let (code, diagnostics) = check_source(VARIANT_UNKNOWN);
    assert_eq!((code, diagnostics.len()), (1, 1), "a value is one of its declared variants: {diagnostics:?}");
    assert_eq!(
        primary_line(&diagnostics[0]),
        Some(line_of(VARIANT_UNKNOWN.as_bytes(), ".absent")),
        "the error is at the arm"
    );
}

const ANGLES_OVER_VALUES: &str = "scope main;

const both := fn(left: b8, right: b8) -> b8 {
    return left;
};

const ordered := fn(a: u32, b: u32, c: u32, d: u32) -> b8 {
    return both(a < b, c > d);
};
";

const ANGLES_OVER_TYPES: &str = "scope main;

const both := fn(left: b8, right: b8) -> b8 {
    return left;
};

const ordered := fn() -> b8 {
    return both(u32 < u64, s32 > s64);
};
";

#[test]
fn r221_angle_brackets_stand_only_in_operators() {
    let (code, diagnostics) = check_source(ANGLES_OVER_VALUES);
    assert_eq!((code, diagnostics.len()), (0, 0), "`a < b, c > d` is two comparisons: {diagnostics:?}");
    let syntax_code = {
        let (_, broken) = check_source(&ANGLES_OVER_TYPES.replace("u32 < u64", "u32 <"));
        checker_codes(&broken).remove(0)
    };
    let comparisons = ["u32 < u64", "s32 > s64"];
    let sources = [
        ANGLES_OVER_TYPES.to_owned(),
        ANGLES_OVER_TYPES.replace(comparisons[0], "true"),
        ANGLES_OVER_TYPES.replace(comparisons[1], "true"),
    ];
    for source in &sources {
        let (code, diagnostics) = check_source(source);
        assert_eq!(code, 1, "over types they stay comparisons, which no type has: {diagnostics:?}");
        assert!(!diagnostics.is_empty(), "the refused comparison is reported");
        let places = comparisons.iter().filter(|comparison| source.contains(**comparison)).map(|comparison| {
            let (line, column) = position(source.as_bytes(), comparison);
            (line, column..column + comparison.len() as u64)
        });
        let places: Vec<(u64, std::ops::Range<u64>)> = places.collect();
        for (diagnostic, error_code) in diagnostics.iter().zip(checker_codes(&diagnostics)) {
            assert_ne!(error_code, syntax_code, "the program parses, no bracket opened: {diagnostic:?}");
            let (line, column, text) = primary_site(diagnostic);
            let end = column + text.len() as u64;
            let within =
                places.iter().any(|(at, columns)| *at == line && columns.contains(&column) && end <= columns.end);
            assert!(within, "each error lies within one comparison: {diagnostic:?}");
        }
    }
}

/// One `const` of type `type_name` holding `literal` on line 3, and the 1-based byte column of the literal.
fn constant_source(type_name: &str, literal: &str) -> (Vec<u8>, u64) {
    let declaration = format!("const value: {type_name} = ");
    let column = declaration.len() as u64 + 1;
    (format!("scope main;\n\n{declaration}{literal};\n").into_bytes(), column)
}

#[test]
fn r262_number_literals_take_their_exact_values() {
    let platform = platform_with_std(Seed(0));
    let exact = b"scope main;\n\nconst decimal: u8 = 255;\nconst hexadecimal: u8 = 0xFF;\nconst octal: u8 = 0o377;\n\
const binary: u8 = 0b1111_1111;\nconst separated: u32 = 1_000_000;\nconst grouped: u16 = 0xFF_FF;\n\
const widest: u64 = 18_446_744_073_709_551_615;\nconst exponent: u64 = 1e9;\nconst scaled: u8 = 2.5e1;\n\
const hexadecimal_float: u8 = 0x1.8p3;\nconst zero: u8 = 0;\n";
    let (_, code, diagnostics) = check_run(&platform, exact);
    assert_eq!((code, diagnostics.len()), (0, 0), "every literal its type holds exactly checks: {diagnostics:?}");
    let inexact: &[(&str, &str)] = &[
        ("u8", "256"),
        ("u8", "0x100"),
        ("u8", "0o400"),
        ("u8", "0b1_0000_0000"),
        ("u64", "18_446_744_073_709_551_616"),
        ("u8", "2.5"),
        ("u8", "0x1p-1"),
        ("u64", "1e-9"),
    ];
    for (type_name, literal) in inexact {
        let (source, column) = constant_source(type_name, literal);
        let (_, code, diagnostics) = check_run(&platform, &source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} into {type_name} is one error: {diagnostics:?}");
        assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at {literal}");
    }
    let named: &[(&str, &str, &[&str])] = &[("u8", "12.75", &["12", "13"]), ("u8", "1e3", &["255"])];
    for (type_name, literal, nearest) in named {
        let (source, column) = constant_source(type_name, literal);
        let (_, code, diagnostics) = check_run(&platform, &source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{literal} into {type_name} is one error: {diagnostics:?}");
        assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at {literal}");
        let message = diagnostics[0]["message"].as_str().expect("a message");
        for value in *nearest {
            assert!(message.contains(value), "{literal} into {type_name} names the nearest value {value}: {message}");
        }
    }
}

/// The code of the one error `literal` into `type_name` gives, which stands at the literal.
fn literal_error_code(platform: &Platform, type_name: &str, literal: &str) -> String {
    let (source, column) = constant_source(type_name, literal);
    let (_, code, diagnostics) = check_run(platform, &source);
    let shown = &literal[..literal.len().min(16)];
    assert_eq!((code, diagnostics.len()), (1, 1), "{shown} into {type_name} is one error: {diagnostics:?}");
    assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at {shown}");
    diagnostics[0]["code"].as_str().expect("a code").to_owned()
}

#[test]
fn r262_literals_within_and_past_the_value_bounds_are_one_error_at_the_literal() {
    let platform = platform_with_std(Seed(0));
    let integer_range = literal_error_code(&platform, "u8", "0x100");
    let float_range = literal_error_code(&platform, "u8", "1e3");
    let inexact = literal_error_code(&platform, "u64", "1e-9");
    let widest = format!("0x8{}", "0".repeat(16_383));
    assert_eq!(literal_error_code(&platform, "u64", &widest), integer_range, "2^65535, 65,536 bits, is a value");
    assert_eq!(literal_error_code(&platform, "u64", "1e30000"), float_range, "10^30000 is a value");
    assert_eq!(literal_error_code(&platform, "u64", "1e-30000"), inexact, "10^-30000 is a value");
    let past_widest = format!("0x1{}", "0".repeat(16_384));
    for literal in [past_widest.as_str(), "1e40000", "1e-40000"] {
        literal_error_code(&platform, "u64", literal);
    }
    // A tiny decimal rounds to zero in an `f64`, so only the bound refuses one there.
    let (within, _) = constant_source("f64", "1e-30000");
    let (_, code, diagnostics) = check_run(&platform, &within);
    assert_eq!((code, diagnostics.len()), (0, 0), "10^-30000 rounds into f64: {diagnostics:?}");
    literal_error_code(&platform, "f64", "1e-40000");
}

#[test]
fn r262_decimal_floats_round_into_float_types_and_the_rest_are_exact_or_name_the_nearest() {
    let platform = platform_with_std(Seed(0));
    let held = b"scope main;\n\nconst tenth: f32 = 0.1;\nconst odd: f32 = 16777217.0;\nconst tiny: f32 = 1e-50;\n\
const largest: f32 = 3.4028235e38;\nconst even: f32 = 16777216;\nconst hexadecimal: f32 = 0x1.FFFFFEp127;\n\
const smallest: f32 = 0x1p-126;\nconst wide: f64 = 0.1;\nconst odd_wide: f64 = 16777217;\nconst NS: u64 = 1e9;\n";
    let (_, code, diagnostics) = check_run(&platform, held);
    assert_eq!((code, diagnostics.len()), (0, 0), "rounded decimals and exact literals check: {diagnostics:?}");
    for (type_name, literal) in [("f32", "1e39"), ("f32", "0x1.FFFFFFp0"), ("f32", "0x1p128"), ("f64", "1e309")] {
        literal_error_code(&platform, type_name, literal);
    }
    let (source, column) = constant_source("f32", "16777217");
    let (_, code, diagnostics) = check_run(&platform, &source);
    assert_eq!((code, diagnostics.len()), (1, 1), "16777217 into f32 is one error: {diagnostics:?}");
    assert_eq!(primary_positions(&diagnostics), [(3, column)], "the error is at 16777217");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    for value in ["16777216", "16777218"] {
        assert!(message.contains(value), "16777217 into f32 names the nearest value {value}: {message}");
    }
}
// ------------------------------------------------------------------------------------------------------ P1a's gate

const INVENTORY_PATH: &str = "/project/inventory.nl";

const INVENTORY: &[u8] = b"scope inventory;\n\npub const capacity := fn() -> u32 {\n    return weight_limit() * 2;\n};\n\nconst weight_limit := fn() -> u32 {\n    return 40;\n};\n";

const SYMBOLS_DIRECTORY: &str = "target/p1a_gate/r025";

const SYMBOLS_SHAPES: &[u8] = b"scope shapes;\n\npub const area := fn(width: u32, height: u32) -> u32 {\n    return width * height;\n};\n\npub const touch := fn(flag: b8) {};\n";

const SYMBOLS_MAIN: &[u8] = b"scope main;\n\nconst shapes := scope \"geometry/shapes\";\n\nconst sum := fn(left: u32, right: u32) -> u32 {\n    return left + right;\n};\n\nconst count := fn(text: String) -> u64 {\n    return text.count;\n};\n\nconst main := fn() {\n    let total := sum(shapes.area(2, 3), 4);\n    let length := count(\"symbols\");\n    shapes.touch(true);\n};\n";

/// `SYMBOLS_MAIN` with `sum` over `u64`, and a new function beside `area`.
const SYMBOLS_MAIN_CHANGED: &[u8] = b"scope main;\n\nconst shapes := scope \"geometry/shapes\";\n\nconst sum := fn(left: u64, right: u64) -> u64 {\n    return left + right;\n};\n\nconst count := fn(text: String) -> u64 {\n    return text.count;\n};\n\nconst main := fn() {\n    let total := sum(u64.(shapes.area(2, 3)), 4);\n    let length := count(\"symbols\");\n    shapes.touch(shapes.even(2));\n};\n";

const SYMBOLS_SHAPES_CHANGED: &[u8] = b"scope shapes;\n\npub const area := fn(width: u32, height: u32) -> u32 {\n    return width * height;\n};\n\npub const even := fn(value: u32) -> b8 {\n    return (value % 2) == 0;\n};\n\npub const touch := fn(flag: b8) {};\n";

/// The symbols both builds keep: `<scope path>.<name>(<parameter types>) -> <return type>`, R-025.
const SYMBOLS_KEPT: &[&str] = &[
    "main.main() -> void",
    "main.count(language.core.String) -> u64",
    "geometry.shapes.area(u32, u32) -> u32",
    "geometry.shapes.touch(b8) -> void",
];

/// The 1-based line and byte column of the first `needle` in `source`, R-140.
pub fn position(source: &[u8], needle: &str) -> (u64, u64) {
    let offset = source.windows(needle.len()).position(|window| window == needle.as_bytes()).expect("the needle is in");
    let line_start = source[..offset].iter().rposition(|byte| *byte == b'\n').map_or(0, |newline| newline + 1);
    let line = source[..offset].iter().filter(|byte| **byte == b'\n').count() + 1;
    (line as u64, (offset - line_start + 1) as u64)
}

#[test]
fn r022_unexported_declaration_stays_in_its_module() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(INVENTORY_PATH), INVENTORY).expect("the simulated file system writes");
    let exported = b"scope main;\n\nconst inventory := scope \"inventory\";\n\nconst main := fn() {\n    let bound := inventory.capacity();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, exported);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a pub declaration is seen, and uses its own module's: {diagnostics:?}"
    );
    let unexported = b"scope main;\n\nconst inventory := scope \"inventory\";\n\nconst main := fn() {\n    let bound := inventory.weight_limit();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unexported);
    assert_eq!((code, diagnostics.len()), (1, 1), "a declaration without pub stays in its module: {diagnostics:?}");
    let (line, column) = position(unexported, "weight_limit");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(line), Some(column)), "at the name: {span}");
    assert_eq!(span["text"], "weight_limit");
}

/// Builds `main` and `shapes` as a project under `SYMBOLS_DIRECTORY` at `threads` and returns the executable's symbols.
fn symbols_built(main: &[u8], shapes: &[u8], threads: &str) -> BTreeSet<String> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let main_path = format!("{SYMBOLS_DIRECTORY}/main.nl");
    let executable_path = format!("{SYMBOLS_DIRECTORY}/out/bin/main");
    platform.files.write(Path::new(&main_path), main).expect("the project writes");
    let shapes_path = format!("{SYMBOLS_DIRECTORY}/geometry/shapes.nl");
    platform.files.write(Path::new(&shapes_path), shapes).expect("the project writes");
    if platform.files.exists(Path::new(&executable_path)) {
        platform.files.remove_file(Path::new(&executable_path)).expect("the last executable is removed");
    }
    let arguments = ["build", main_path.as_str(), "-compiler_threads", threads].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    assert_eq!(code, 0, "nya build: {}", String::from_utf8_lossy(&console.output()));
    let listed = platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from("llvm-nm"),
            arguments: ["--defined-only", "--format=just-symbols", executable_path.as_str()]
                .map(str::to_owned)
                .to_vec(),
            directory: None,
            environment: Vec::new(),
        })
        .expect("llvm-nm of the pinned LLVM runs");
    assert_eq!(listed.code, Some(0), "llvm-nm: {}", String::from_utf8_lossy(&listed.stderr));
    String::from_utf8(listed.stdout).expect("symbols are UTF-8").lines().map(str::to_owned).collect()
}

#[test]
fn r025_function_symbols_carry_scope_path_and_signature() {
    let first = symbols_built(SYMBOLS_MAIN, SYMBOLS_SHAPES, "1");
    for symbol in SYMBOLS_KEPT.iter().chain(&["main.sum(u32, u32) -> u32"]) {
        assert!(first.contains(*symbol), "the executable holds `{symbol}`: {first:?}");
    }
    let again = symbols_built(SYMBOLS_MAIN, SYMBOLS_SHAPES, "2");
    assert_eq!(again, first, "two builds of one program name the same symbols");
    let changed = symbols_built(SYMBOLS_MAIN_CHANGED, SYMBOLS_SHAPES_CHANGED, "2");
    for symbol in SYMBOLS_KEPT {
        assert!(changed.contains(*symbol), "an edit elsewhere keeps `{symbol}`: {changed:?}");
    }
    assert!(changed.contains("geometry.shapes.even(u32) -> b8"), "the new function has its symbol: {changed:?}");
    assert!(changed.contains("main.sum(u64, u64) -> u64"), "a changed signature is a changed symbol: {changed:?}");
    assert!(!changed.contains("main.sum(u32, u32) -> u32"), "the old signature's symbol is gone: {changed:?}");
}

/// The nanoseconds a Chrome trace spent in each group of span names: the duration of every span of a group's name
/// that no span of any group's name encloses, its `B` and `E` events paired per thread, and how many such spans each
/// group has; and last the same for every outermost span, the command's whole traced work.
fn group_nanoseconds(trace: &serde_json::Value, groups: &[&[&str]]) -> Vec<(u64, u64)> {
    let mut totals = vec![(0u64, 0u64); groups.len() + 1];
    let group_of = |name: &str| groups.iter().position(|group| group.contains(&name));
    let mut open: Vec<(serde_json::Value, Option<usize>, f64)> = Vec::new();
    for event in trace["traceEvents"].as_array().into_iter().flatten() {
        let thread = event["tid"].clone();
        let microseconds = event["ts"].as_f64().unwrap_or_default();
        match event["ph"].as_str() {
            Some("B") => open.push((thread, group_of(event["name"].as_str().unwrap_or_default()), microseconds)),
            Some("E") => {
                let Some(index) = open.iter().rposition(|(open_thread, _, _)| *open_thread == thread) else { continue };
                let (_, group, began) = open.remove(index);
                let duration_ns = ((microseconds - began) * 1000.0) as u64;
                let enclosed = open.iter().any(|(open_thread, other, _)| *open_thread == thread && other.is_some());
                if let (Some(group), false) = (group, enclosed) {
                    totals[group].0 += 1;
                    totals[group].1 += duration_ns;
                }
                if !open.iter().any(|(open_thread, _, _)| *open_thread == thread) {
                    totals[groups.len()].0 += 1;
                    totals[groups.len()].1 += duration_ns;
                }
            }
            _ => {}
        }
    }
    totals
}

/// How many spans named `name` a Chrome trace opens, enclosed or not.
fn span_count(trace: &serde_json::Value, name: &str) -> u64 {
    let events = trace["traceEvents"].as_array().into_iter().flatten();
    events.filter(|event| event["ph"] == "B" && event["name"] == name).count() as u64
}

/// R-014's wall clauses over 1M generated lines at P1b's mix, on the reference machine alone: the frontend under 1 s
/// and the body check under 0.7 s on one core, timed from `nya check`'s trace. Per change both are held to the
/// instruction counts of their stage rows, `tests/checklist.rs`.
#[test]
fn r014_frontend_over_a_million_generated_lines_under_one_second_on_one_core() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let corpus = ["develop", "corpus", "-lines", CORPUS_LINES, "-seed", CORPUS_SEED].map(str::to_owned);
    assert_eq!(cli::run(&corpus, &platform), 0, "nya develop corpus writes 1M lines");
    let arguments =
        ["check", CORPUS_PATH, "-compiler_threads", "1", "-compiler_trace", CORPUS_TRACE_PATH].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    assert_eq!(code, 0, "the generated corpus checks: {}", String::from_utf8_lossy(&console.output()));
    let trace = RealFileSystem::new().read(Path::new(CORPUS_TRACE_PATH)).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let totals = group_nanoseconds(&trace, &[BODY_QUERIES, CODE_QUERIES]);
    let ((bodies, body_ns), (_, code_ns), (_, traced_ns)) = (totals[0], totals[1], totals[2]);
    assert!(bodies > 0, "the corpus's bodies are checked");
    let lines: u64 = CORPUS_LINES.parse().expect("CORPUS_LINES is a number");
    let expansions = span_count(&trace, "expansion");
    assert!(
        expansions >= lines / TEMPLATE_LINES,
        "P1b's corpus mix, one template use per {TEMPLATE_LINES} lines, expands {} over {lines} lines, not {expansions}",
        lines / TEMPLATE_LINES
    );
    let clause = "r014_frontend_over_a_million_generated_lines_under_one_second_on_one_core";
    if wall_time_clause_runs(clause, &Platform::real()) {
        let frontend_ns = traced_ns.saturating_sub(body_ns + code_ns);
        assert!(frontend_ns < FRONTEND_NS_MAX, "the frontend took {frontend_ns} ns over 1M lines on one core");
        assert!(body_ns < BODY_CHECK_NS_MAX, "the body check took {body_ns} ns over 1M lines on one core");
    }
}

/// The primary span of a `diagnostic` event, its one.
pub fn primary_of(diagnostic: &serde_json::Value) -> &serde_json::Value {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries spans");
    let primaries: Vec<&serde_json::Value> = spans.iter().filter(|span| span["primary"] == true).collect();
    assert_eq!(primaries.len(), 1, "one primary span: {diagnostic}");
    primaries[0]
}

/// The line and text of a `diagnostic` event's primary span.
fn primary_line_and_text(diagnostic: &serde_json::Value) -> (Option<u64>, Option<String>) {
    let primary = primary_of(diagnostic);
    (primary["line"].as_u64(), primary["text"].as_str().map(str::to_owned))
}

#[test]
fn r142_independent_errors_all_reported_in_one_run() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst first := fn() -> u32 {\n    return 1 +;\n};\n\nconst second := fn() -> u32 {\n    return unknown_name;\n};\n\nconst third := fn(flag: b8) -> u32 {\n    return flag;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1);
    let mut lines: Vec<Option<u64>> =
        diagnostics.iter().map(|diagnostic| primary_line_and_text(diagnostic).0).collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        vec![Some(4), Some(8), Some(12)],
        "a parse error and two check errors, each once: {diagnostics:?}"
    );
}

#[test]
fn r142_value_whose_type_failed_is_silent_downstream() {
    let platform = platform_with_std(Seed(0));
    let unknown = b"scope main;\n\nconst total := fn(count: u32) -> u32 {\n    let base := count + missing;\n    let doubled := base * 2;\n    let shifted := doubled - base;\n    return shifted;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unknown);
    assert_eq!((code, diagnostics.len()), (1, 1), "the unknown name alone: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]), (Some(4), Some("missing".to_owned())));
    let mismatched = b"scope main;\n\nconst total := fn(count: u32, flag: b8) -> u32 {\n    let base := count + flag;\n    let doubled := base * 2;\n    return doubled;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, mismatched);
    assert_eq!((code, diagnostics.len()), (1, 1), "the operator fitting no operands alone: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(4));
}

/// A recursive function without a `limit` clause, which compiles with R-067's warning.
const RECURSIVE: &[u8] = b"scope main;\n\nconst countdown := fn(count: u32) -> u32 {\n    if count == 0 {\n        return 0;\n    }\n    return countdown(count - 1);\n};\n";

#[test]
fn r144_warning_passes_check_fails_strict_and_is_silenced_only_by_its_form() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, RECURSIVE);
    assert_eq!((code, diagnostics.len()), (0, 1), "the warning never stops `nya check`: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "warning");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3), "the warning is at the recursive function");
    let (_, code, strict) = check_run_with(&platform, RECURSIVE, &["release"]);
    assert_eq!((code, strict.len()), (1, 1), "the warning fails `nya check release`: {strict:?}");
    assert_eq!(strict[0]["severity"], "warning", "`nya check release` fails on the warning as it is: {strict:?}");
    let bounded = String::from_utf8_lossy(RECURSIVE).replace("-> u32 {\n    if", "-> u32\nlimit none\n{\n    if");
    let (_, code, diagnostics) = check_run_with(&platform, bounded.as_bytes(), &["release"]);
    assert_eq!((code, diagnostics.len()), (0, 0), "`limit none`, the form it asks for, silences it: {diagnostics:?}");
}

/// `RECURSIVE` with a `main` calling it, so it builds to an executable.
const RECURSIVE_MAIN: &[u8] = b"scope main;\n\nconst countdown := fn(count: u32) -> u32 {\n    if count == 0 {\n        return 0;\n    }\n    return countdown(count - 1);\n};\n\nconst main := fn() {\n    let rest := countdown(3);\n};\n";
/// Where the build of `RECURSIVE_MAIN` reads its source on the real platform, and where it writes its executable.
const RECURSIVE_BUILD_PATH: &str = "target/diagnostics/r144_warning_build/main.nl";
const RECURSIVE_EXECUTABLE_PATH: &str = "target/diagnostics/r144_warning_build/out/bin/main";

/// The directory the build of `RECURSIVE_MAIN` writes to.
const RECURSIVE_BUILD_DIRECTORY: &str = "target/diagnostics/r144_warning_build";

/// Removes every file under its directory when dropped, so the build leaves no output behind, passing or failing.
struct BuildOutputRemoval {
    directory: &'static str,
}

/// Removes every file under `directory`, depth first.
fn files_remove(files: &RealFileSystem, directory: &Path) {
    let Ok(entries) = files.read_dir(directory) else { return };
    for entry in entries {
        if files.read_dir(&entry).is_ok() {
            files_remove(files, &entry);
        } else {
            files.remove_file(&entry).expect("the build's output is removed");
        }
    }
}

impl Drop for BuildOutputRemoval {
    fn drop(&mut self) {
        files_remove(&RealFileSystem::new(), Path::new(self.directory));
    }
}

#[test]
fn r144_warning_never_stops_a_build_in_any_mode() {
    let files = RealFileSystem::new();
    let _removal = BuildOutputRemoval { directory: RECURSIVE_BUILD_DIRECTORY };
    files.write(Path::new(RECURSIVE_BUILD_PATH), RECURSIVE_MAIN).expect("the program writes");
    for mode in ["debug", "dev", "release", "profile"] {
        let executable = Path::new(RECURSIVE_EXECUTABLE_PATH);
        if files.exists(executable) {
            files.remove_file(executable).expect("the last executable is removed");
        }
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..Platform::real() };
        let arguments = ["build", RECURSIVE_BUILD_PATH, mode, "-format", "json"].map(str::to_owned);
        let code = cli::run(&arguments, &platform);
        let diagnostics: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["event"] == "diagnostic")
            .collect();
        assert_eq!((code, diagnostics.len()), (0, 1), "`{mode}` builds with the warning: {diagnostics:?}");
        assert_eq!(diagnostics[0]["severity"], "warning", "`{mode}` reports the warning: {diagnostics:?}");
        assert!(files.exists(executable), "`{mode}` writes {RECURSIVE_EXECUTABLE_PATH}");
    }
}

/// The gate, `cargo xtask ci`, a method of each step and `steps_run`, which runs them.
const CI_PATH: &str = "xtask/src/ci.rs";

/// Each method of the gate with its name, the text from its line to the next method.
fn ci_methods(source: &str) -> Vec<(String, String)> {
    let mut methods: Vec<(String, String)> = Vec::new();
    for line in source.lines() {
        if let Some((name, _)) = line.strip_prefix("    fn ").and_then(|rest| rest.split_once(['(', '<'])) {
            methods.push((name.to_owned(), String::new()));
        }
        if let Some((_, body)) = methods.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    methods
}

#[test]
fn r144_ci_runs_nya_check_strict_over_examples_and_std() {
    let source = RealFileSystem::new().read(Path::new(CI_PATH)).expect("the gate reads");
    let methods = ci_methods(&String::from_utf8_lossy(&source));
    // The step's code, comments left out, gives `nya` the word `check` and then the word `release`, each its own text.
    let checks_release = |body: &str| {
        let code: String = body.lines().filter(|line| !line.trim_start().starts_with("//")).collect();
        let check = code.find("\"check\"");
        check.is_some_and(|start| code[start..].contains("\"release\""))
    };
    let strict: Vec<&(String, String)> = methods.iter().filter(|(_, body)| checks_release(body)).collect();
    let [(step, body)] = strict.as_slice() else {
        panic!("one step of the gate runs the built `nya check release`: {strict:?}")
    };
    for sources in ["examples", "lib/std"] {
        assert!(body.contains(sources), "`{step}` checks `{sources}/` as `nya check release` does: {body}");
    }
    let (_, run) = methods.iter().find(|(name, _)| name == "steps_run").expect("the gate runs its steps");
    assert!(run.contains(&format!("self.{step}(")), "`steps_run` runs `{step}`, so a warning fails the gate: {run}");
    assert!(body.contains("self.fail("), "`{step}` counts a warning as a failure: {body}");
}

#[test]
fn r380_unknown_name_read_five_times_on_one_line_is_one_diagnostic() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst total := fn() -> u32 {\n    return missing + missing + missing + missing + missing;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]), (Some(4), Some("missing".to_owned())));
}

#[test]
fn r380_fold_error_then_typed_is_one_diagnostic() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst ordered := fn(low: s32, middle: s32, high: s32) -> b8 {\n    let result := low < middle < high;\n    return result;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "the chain of a non-associative group, once: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(4));
}

#[test]
fn r380_non_block_body_is_one_diagnostic() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst answer := fn() -> u32 42;\n\nconst main := fn() {\n    let value := answer();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "a bare body after `->`, and no missing `return`: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3));
}

#[test]
fn r380_break_in_an_error_body_is_one_diagnostic() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst stop := fn() -> u32 break;\n\nconst main := fn() {\n    let value := stop();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "the non-block body alone, no `break` outside a loop and no missing `return`: {diagnostics:?}"
    );
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3));
}

#[test]
fn r380_missing_import_names_are_one_diagnostic() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst absent := scope \"std/absent\";\n\nconst main := fn() {\n    absent.println(\"one\");\n    absent.print_error(\"two\");\n    absent.println(\"three\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "the import, once, and its names silent: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3));
}

#[test]
fn r380_missing_path_imported_twice_is_reported_once() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst absent := scope \"std/absent\";\nconst missing := scope \"std/absent\";\n\nconst main := fn() {\n    absent.println(\"one\");\n    missing.println(\"two\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one path, one diagnostic: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3), "at the path's first import");
}

/// `apply` over a `u32` and a step whose signature it states, lines 1 to 5, then `main` from line 7.
const APPLY_DECLARATION: &[&str] = &[
    "scope main;",
    "",
    "const apply := fn(value: u32, step: fn(value: u32) -> u32) -> u32 {",
    "    return step(value);",
    "};",
];

/// The declarations, then `const main := fn() { <statements> };` after a blank line, each line ended by a newline.
pub fn with_main(declarations: &[&str], statements: &[&str]) -> String {
    let mut lines: Vec<&str> = declarations.to_vec();
    lines.extend(["", "const main := fn() {"]);
    lines.extend(statements);
    lines.push("};");
    lines.iter().flat_map(|line| [line, "\n"]).collect()
}

#[test]
fn r219_literal_without_types_takes_them_from_the_parameter_signature() {
    let platform = platform_with_std(Seed(0));
    let typed = with_main(
        APPLY_DECLARATION,
        &[
            "    let offset: u32 = 2;",
            "    let next := apply(3, fn(value) value + 1);",
            "    let shifted := apply(3, fn[offset](value) value + offset);",
            "    let braced := apply(3, fn(value) {",
            "        return value * 2;",
            "    });",
        ],
    );
    let (_, code, diagnostics) = check_run(&platform, typed.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "each literal takes `fn(value: u32) -> u32`: {diagnostics:?}");
    let placeless = with_main(APPLY_DECLARATION, &["    let step := fn(value) value + 1;"]);
    let (_, code, diagnostics) = check_run(&platform, placeless.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "nothing gives the literal its types: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (8, 17, "fn(value) value + 1"), "the error is at the literal");
    let uncaptured = with_main(
        APPLY_DECLARATION,
        &["    let offset: u32 = 2;", "    let shifted := apply(3, fn(value) value + offset);"],
    );
    let (_, code, diagnostics) = check_run(&platform, uncaptured.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "captures stay explicit: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (9, 47, "offset"), "the error is at the uncaptured name");
}

#[test]
fn r219_literal_at_an_overloaded_callee_takes_the_types_of_the_chosen_candidate() {
    let platform = platform_with_std(Seed(0));
    let mut declarations: Vec<&str> = APPLY_DECLARATION.to_vec();
    declarations.extend([
        "",
        "const apply := fn(value: String, step: fn(value: String) -> String) -> String {",
        "    return step(value);",
        "};",
    ]);
    let chosen = with_main(
        &declarations,
        &["    let next := apply(3, fn(value) value + 1);", "    let same := apply(\"cat\", fn(value) value);"],
    );
    let (_, code, diagnostics) = check_run(&platform, chosen.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "the first argument chooses, the literal follows: {diagnostics:?}");
    let mistyped = with_main(&declarations, &["    let next := apply(\"cat\", fn(value) value + 1);"]);
    let (_, code, diagnostics) = check_run(&platform, mistyped.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "the literal checks once, as `fn(value: String)`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!(
        (line, column, text.as_str()),
        (12, 40, "value + 1"),
        "the error is in the literal's body, never at the call: no `String + 1` exists"
    );
}

/// `Result`, `?`, `!`, `|>` and `f"..."` in a file that imports nothing, lines 1 to 30.
const PRELUDE_USES: &[&str] = &[
    "scope main;",
    "",
    "const half := fn(value: u32) -> ?u32 {",
    "    if value % 2 == 1 {",
    "        return .none;",
    "    }",
    "    return value / 2;",
    "};",
    "",
    "const parse := fn(value: u32) -> Result(u32, union { odd; }) {",
    "    if value % 2 == 1 {",
    "        return .error(.odd);",
    "    }",
    "    return value / 2;",
    "};",
    "",
    "const quarter := fn(value: u32) -> ?u32 {",
    "    let halved := half(value)?;",
    "    return halved |> half()?;",
    "};",
    "",
    "const eighth := fn(value: u32) -> Result(u32, union { odd; }) {",
    "    let halved := parse(value)!;",
    "    let quartered := halved |> parse()!;",
    "    return parse(quartered)!;",
    "};",
    "",
    "const describe := fn(value: u32) -> String {",
    "    return f\"value {value}\";",
    "};",
];

#[test]
fn r258_prelude_gives_result_propagation_unwrap_pipe_and_format_without_import() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &program(PRELUDE_USES));
    assert_eq!((code, diagnostics.len()), (0, 0), "the prelude needs no import: {diagnostics:?}");
    for (shadowing, name) in [
        (["scope main;", "", "const Result := struct {", "    value: u32;", "};"], "Result"),
        (["scope main;", "", "const f := fn() -> u32 {", "    return 1;", "};"], "f"),
    ] {
        let (_, code, diagnostics) = check_run(&platform, &program(&shadowing));
        assert_eq!((code, diagnostics.len()), (1, 1), "binding `{name}` shadows the prelude: {diagnostics:?}");
        let (line, column, text) = primary_site(&diagnostics[0]);
        assert_eq!((line, column, text.as_str()), (3, 7, name), "the error is at the file's binding");
        let mut places = span_places(&diagnostics[0]);
        places.sort();
        let prelude = ("core.nl".to_owned(), core_line_declaring(name));
        assert_eq!(places, vec![prelude, (MAIN.to_owned(), 3)], "it names both bindings, R-210: {diagnostics:?}");
    }
}

/// The 1-based line of the checkout's language/core.nl that declares `pub const <name> :=`.
fn core_line_declaring(name: &str) -> u64 {
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    let core = String::from_utf8(core).expect("language/core.nl is UTF-8");
    let declaration = format!("pub const {name} :=");
    let index = core.lines().position(|line| line.trim_start().starts_with(&declaration));
    let index = index.unwrap_or_else(|| panic!("language/core.nl declares `{declaration}`"));
    u64::try_from(index + 1).expect("a line number fits u64")
}

const PROJECT_DIRECTORY: &str = "/project";
/// The file name of a project's main file, which `check_run` reads from `/project`.
pub const MAIN: &str = "main.nl";

/// `nya check -format json` over `/project/main.nl` on `platform`, each other `(file name, source)` of `files` written
/// beside it first: the exit code and the diagnostic events.
pub fn project_check_on(platform: &Platform, files: &[(&str, &str)]) -> (u8, Vec<serde_json::Value>) {
    let mut main = None;
    for &(name, source) in files {
        if name == MAIN {
            main = Some(source);
            continue;
        }
        let path = Path::new(PROJECT_DIRECTORY).join(name);
        platform.files.write(&path, source.as_bytes()).expect("the simulated file system writes");
    }
    let main = main.expect("a project holds main.nl");
    let (_, code, diagnostics) = check_run(platform, main.as_bytes());
    (code, diagnostics)
}

/// `project_check_on` over a fresh simulated platform holding `std`.
pub fn project_check(files: &[(&str, &str)]) -> (u8, Vec<serde_json::Value>) {
    project_check_on(&platform_with_std(Seed(0)), files)
}

/// The 1-based line of the file `file` of `files` that first holds `needle`.
pub fn line_in(files: &[(&str, &str)], file: &str, needle: &str) -> u64 {
    let (_, source) = files.iter().find(|(name, _)| *name == file).expect("the file is one of the project's");
    let index = source.lines().position(|line| line.contains(needle)).expect("the needle is in the file");
    u64::try_from(index + 1).expect("a line number fits u64")
}

/// The file name and line of a span, the name being the last segment of its `file`.
pub fn span_place(span: &serde_json::Value) -> (String, u64) {
    let file = span["file"].as_str().unwrap_or_default();
    let name = file.rsplit('/').next().unwrap_or_default().to_owned();
    (name, span["line"].as_u64().unwrap_or_default())
}

/// The file name and line of every span of `diagnostic`, in its order.
pub fn span_places(diagnostic: &serde_json::Value) -> Vec<(String, u64)> {
    diagnostic["spans"].as_array().map(|spans| spans.iter().map(span_place).collect()).unwrap_or_default()
}

/// The file name and line of the primary span of `diagnostic`.
pub fn primary_place(diagnostic: &serde_json::Value) -> Option<(String, u64)> {
    let spans = diagnostic["spans"].as_array()?;
    spans.iter().find(|span| span["primary"] == true).map(span_place)
}

/// Asserts `files` check with exit 0 and no diagnostic at all, a warning included.
pub fn assert_project_clean(files: &[(&str, &str)], why: &str) {
    let (code, diagnostics) = project_check(files);
    assert_eq!((code, diagnostics.len()), (0, 0), "{why}: {diagnostics:?}");
}

/// Asserts `diagnostics` from a check that exited with `code` are one error, its primary span on the line of `file`
/// holding `needle`; returns that error.
pub fn assert_one_error(
    (code, diagnostics): (u8, Vec<serde_json::Value>),
    files: &[(&str, &str)],
    file: &str,
    needle: &str,
    why: &str,
) -> serde_json::Value {
    assert_eq!((code, diagnostics.len()), (1, 1), "{why}: {diagnostics:?}");
    let diagnostic = diagnostics.into_iter().next().expect("one diagnostic");
    assert_eq!(diagnostic["severity"], "error", "{why}: {diagnostic:?}");
    let place = (file.to_owned(), line_in(files, file, needle));
    assert_eq!(primary_place(&diagnostic), Some(place), "{why}: at `{needle}` in {file}: {diagnostic:?}");
    diagnostic
}

/// Asserts `files` check to one error at the line of `file` holding `needle`; returns that error.
pub fn assert_project_one_error(files: &[(&str, &str)], file: &str, needle: &str, why: &str) -> serde_json::Value {
    assert_one_error(project_check(files), files, file, needle, why)
}

/// One diagnostic placed: its severity, its primary span's file name and line, and every span's, sorted.
pub type Located = (String, (String, u64), Vec<(String, u64)>);

/// `nya check` over `files` as `project_check` runs it: the exit code, each diagnostic placed, sorted by primary span,
/// and the diagnostic events.
pub fn project_located(files: &[(&str, &str)]) -> (u8, Vec<Located>, Vec<serde_json::Value>) {
    let (code, diagnostics) = project_check(files);
    let mut located: Vec<Located> = diagnostics
        .iter()
        .map(|diagnostic| {
            let severity = diagnostic["severity"].as_str().unwrap_or_default().to_owned();
            let primary = primary_place(diagnostic).unwrap_or_default();
            let mut spans = span_places(diagnostic);
            spans.sort();
            (severity, primary, spans)
        })
        .collect();
    located.sort();
    (code, located, diagnostics)
}

/// The file name and line of the line of `file` of `files` that first holds `needle`.
pub fn place(files: &[(&str, &str)], file: &str, needle: &str) -> (String, u64) {
    (file.to_owned(), line_in(files, file, needle))
}

/// An error at `primary` whose spans are exactly `spans`, the primary one among them.
pub fn error_at(primary: (String, u64), spans: &[(String, u64)]) -> Located {
    let mut spans = spans.to_vec();
    spans.sort();
    ("error".to_owned(), primary, spans)
}

/// The severity and primary place of each diagnostic of `located`, in its order.
pub fn primaries(located: &[Located]) -> Vec<(String, (String, u64))> {
    located.iter().map(|(severity, primary, _)| (severity.clone(), primary.clone())).collect()
}

/// The severity and primary place of an error at the line of `file` holding `needle`.
pub fn error_line(files: &[(&str, &str)], file: &str, needle: &str) -> (String, (String, u64)) {
    ("error".to_owned(), place(files, file, needle))
}

/// `nya run -format json` over `source` written to `path` on the real platform: the exit code and the text of each
/// `output` event of `stream`, in order.
pub fn run_output(path: &str, source: &str, stream: &str) -> (u8, Vec<String>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    platform.files.write(Path::new(path), source.as_bytes()).expect("the program writes");
    let arguments = ["run", path, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let texts = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == stream)
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    (code, texts)
}

const R063_HELPERS: &str = r#"scope helpers;

const BONUS := 2;

pub const restore := fn(amount: u32, bonus: u32 = BONUS) -> u32 {
    return amount + bonus;
};
"#;

const R063_DEFAULTS: &str = r#"scope main;

const helpers := scope "helpers";

const BONUS := "seven";

const Money := struct {
    cents: u64;
};

const Money.(_ + _) := fn(left: Money, right: Money, rounding: u64 = 0) -> Money {
    return .{ cents = left.cents + right.cents + rounding };
};

const heal := fn(amount: u32, bonus: u32 = amount) -> u32 {
    return amount + bonus;
};

const spawn := fn(health: u32, armor: u32 = 1, speed: u32 = armor + 1) -> u32 {
    return health + armor + speed;
};

const use_defaults := fn(left: Money, right: Money) {
    let doubled := heal(5);
    let explicit := heal(5, 1);
    let total := left + right;
    let rounded := (_ + _)(left, right, 1);
    let restored := helpers.restore(3);
    let fresh := spawn(10);
    let armored := spawn(10, 2);
    let full := spawn(10, 2, 3);
};
"#;

const R063_REFUSED: &str = r#"scope main;

const meta := scope "std/meta";

const heal := fn(amount: u32, bonus: u32 = 1) -> u32 {
    return amount + bonus;
};

const misplaced := fn(amount: u32 = 1, target: u32) -> u32 {
    return amount + target;
};

const location_of := fn(site: meta.Location) -> meta.Location {
    return site;
};

const nested := fn(amount: u32, site: meta.Location = location_of(meta.caller())) -> u32 {
    return amount;
};

const use_defaults := fn() {
    let action := heal;
    let short := action(5);
    let full := action(5, 1);
    let here := meta.caller();
};
"#;

#[test]
fn r063_trailing_defaults_are_left_out_and_resolve_where_declared() {
    let files = [(MAIN, R063_DEFAULTS), ("helpers.nl", R063_HELPERS)];
    let (code, located, _) = project_located(&files);
    assert_eq!(
        (code, located),
        (0, vec![]),
        "a default reading `amount`, a run of two left out, an operator's left to its default and passed by name, \
         `BONUS` resolved in helpers, where it is an integer, never main's String"
    );
    let files = [(MAIN, R063_REFUSED)];
    let (code, located, _) = project_located(&files);
    let expected = vec![
        error_line(&files, MAIN, "const misplaced"),
        error_line(&files, MAIN, "const nested"),
        error_line(&files, MAIN, "let short"),
        error_line(&files, MAIN, "let here"),
    ];
    assert_eq!(
        (code, primaries(&located)),
        (1, expected),
        "a default before a plain parameter, `meta.caller()` inside a default but not all of it, a function value \
         missing its defaulted argument, `meta.caller()` outside a default"
    );
}

const R063_CALLER_PATH: &str = "target/frontend/r063_caller/main.nl";
const R063_CALLER: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Money := struct {
    cents: u64;
};

const Money.(_ + _) := fn(left: Money, right: Money, site: meta.Location = meta.caller()) -> meta.Location {
    return site;
};

const Narrow := struct {
    value: u32;
};

const Spot := struct {
    site: meta.Location;
};

@implicit
const to_spot := fn(narrow: Narrow, site: meta.Location = meta.caller()) -> Spot {
    return .{ site = site };
};

const spot_of := fn(spot: Spot) -> meta.Location {
    return spot.site;
};

const location_here := fn(site: meta.Location = meta.caller()) -> meta.Location {
    return site;
};

const report := fn(holds: b8, text: String) {
    if holds {
        io.println(text);
    } else {
        io.println("elsewhere");
    }
};

const main := fn() {
    let first := location_here();
    let second := location_here();
    report(first.line == 44 and second.line == 45, "at each call");
    let money: Money = .{ cents = 1 };
    let added := money + money;
    report(added.line == 48 and added.column == 24, "at the operator's symbol");
    let narrow: Narrow = .{ value = 1 };
    let converted := spot_of(narrow);
    report(converted.line == 51 and converted.column == 30, "at the wrap site");
};
"#;

#[test]
fn r063_caller_default_is_the_call_the_operator_or_the_wrap_site() {
    let (code, texts) = run_output(R063_CALLER_PATH, R063_CALLER, "stdout");
    assert_eq!(
        (code, texts),
        (
            0,
            vec!["at each call\n".to_owned(), "at the operator's symbol\n".to_owned(), "at the wrap site\n".to_owned()]
        ),
        "each `site` is its own call's line, an operator use's symbol and a conversion's argument"
    );
}

/// The line of each `// error` comment in `source`, counted from 1.
fn marked_error_lines(source: &str) -> Vec<u64> {
    let marked = source.lines().zip(1..).filter(|(line, _)| line.contains("// error"));
    marked.map(|(_, number)| number).collect()
}

/// `nya check` over `source` as `/project/main.nl`: exit 1 with one error on each line `source` marks `// error`, each
/// with its primary span in `main.nl` on that line, or exit 0 with no diagnostic when it marks none.
fn assert_errors_at_marks(platform: &Platform, source: &str) {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    let mut found: Vec<(Option<&str>, bool, Option<u64>)> = diagnostics
        .iter()
        .map(|diagnostic| {
            let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
            let span = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
            let in_main = span["file"].as_str().is_some_and(|file| file.ends_with("main.nl"));
            (diagnostic["severity"].as_str(), in_main, span["line"].as_u64())
        })
        .collect();
    found.sort_by_key(|(_, _, line)| *line);
    let lines = marked_error_lines(source);
    let expected: Vec<(Option<&str>, bool, Option<u64>)> =
        lines.iter().map(|line| (Some("error"), true, Some(*line))).collect();
    let expected_code = if lines.is_empty() { 0 } else { 1 };
    assert_eq!((code, found), (expected_code, expected), "{diagnostics:?}");
}

/// `source` with every `certain` edit of `diagnostic` applied, last span first.
fn certain_edits_applied(source: &str, diagnostic: &serde_json::Value) -> String {
    let edits = diagnostic["edits"].as_array().expect("a diagnostic carries its edits");
    let mut certain: Vec<(usize, usize, &str)> = edits
        .iter()
        .filter(|edit| edit["applicability"] == "certain")
        .map(|edit| {
            let start = edit["span"]["byte_start"].as_u64().expect("an edit has a start");
            let end = edit["span"]["byte_end"].as_u64().expect("an edit has an end");
            let text = edit["text"].as_str().expect("an edit has its text");
            (usize::try_from(start).expect("a start fits"), usize::try_from(end).expect("an end fits"), text)
        })
        .collect();
    certain.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut edited = source.to_owned();
    for (start, end, text) in certain {
        edited.replace_range(start..end, text);
    }
    edited
}

const UNTYPED_FOLD_SOURCE: &str = r#"scope main;

const QUEUE_COUNT_MAX := 64;
const UNTYPED := 3 + 1;
const TYPED := u8.(3) + 1;

const fold := fn() {
    let small: u8 = QUEUE_COUNT_MAX;
    let wide: u64 = QUEUE_COUNT_MAX;
    let signed: s8 = UNTYPED;
    let crossed: s8 = TYPED; // error: a constant over a typed operand is a u8
    let shifted: u8 = (1 << 200) >> 198;
    let truncated: u8 = 7 / 2 - 3;
    let truncated_below: u8 = 7 / 2 - 4; // error: 7 / 2 is 3
    let toward_zero: u8 = -7 / 2 + 3;
    let toward_zero_below: u8 = -7 / 2 + 2; // error: -7 / 2 is -3
    let remainder: u8 = -7 % 2 + 1;
    let remainder_below: u8 = -7 % 2; // error: -7 % 2 is -1
    let complement: u8 = ~0 + 1;
    let complement_below: u8 = ~0; // error: ~0 is -1
    let masked: u8 = -1 & 255;
    let masked_above: u8 = -1 & 256; // error: -1 & 256 is 256
    let joined: u8 = (-256 | 255) + 1;
    let joined_below: u8 = -256 | 255; // error: -256 | 255 is -1
    let flipped: u8 = -1 ^ -2;
    let flipped_below: u8 = -1 ^ 1; // error: -1 ^ 1 is -2
    let ordered: b1 = 3 < 4;
    let logic: b1 = true and not false;
    let either: b1 = false or true;
};
"#;

const UNTYPED_FOLD_ERROR_SOURCE: &str = r#"scope main;

const fold := fn() {
    let quotient: u8 = 1 / 0; // error: division by zero
};
"#;

const UNTYPED_FLOAT_FOLD_SOURCE: &str = r#"scope main;

const fold := fn() {
    let rational: u8 = 7 / 2.0 * 2 - 7;
    let fraction: u8 = 7 / 2.0; // error: 7 / 2.0 is 3.5
};
"#;

const UNTYPED_FLOAT_FOLD_ERROR_SOURCE: &str = r#"scope main;

const fold := fn() {
    let remainder: f64 = 7.5 % 2; // error: % with a float operand
    let ratio: f64 = 1.0 / 0; // error: division by zero
};
"#;

/// The primary span of `diagnostic` as its byte range.
fn primary_byte_range(diagnostic: &serde_json::Value) -> (u64, u64) {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    let span = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
    let start = span["byte_start"].as_u64().expect("a span has a start");
    let end = span["byte_end"].as_u64().expect("a span has an end");
    (start, end)
}

/// The byte range of the one occurrence of `expression` in `source` and the offset of `operator` in it.
fn operator_at(source: &str, expression: &str, operator: &str) -> (u64, u64, u64) {
    assert_eq!(source.matches(expression).count(), 1, "{expression:?} stands once in the source");
    let start = source.find(expression).expect("the expression is in the source");
    let operator_offset = start + expression.find(operator).expect("the operator is in the expression");
    let widen = |offset: usize| u64::try_from(offset).expect("an offset fits");
    (widen(start), widen(start + expression.len()), widen(operator_offset))
}

/// Asserts `source` checks to the errors its marks state, each over the operator of its `(expression, operator)` in
/// `refused`, in source order, and inside that expression.
fn assert_errors_at_operators(platform: &Platform, source: &str, refused: &[(&str, &str)]) {
    assert_errors_at_marks(platform, source);
    let (_, _, diagnostics) = check_run(platform, source.as_bytes());
    let mut spans: Vec<(u64, u64)> = diagnostics.iter().map(primary_byte_range).collect();
    spans.sort_unstable();
    let operators: Vec<(u64, u64, u64)> =
        refused.iter().map(|(expression, operator)| operator_at(source, expression, operator)).collect();
    assert_eq!(spans.len(), operators.len(), "{diagnostics:?}");
    for ((start, end), (expression_start, expression_end, operator)) in spans.into_iter().zip(operators) {
        assert!(
            expression_start <= start && start <= operator && operator < end && end <= expression_end,
            "the error spans {start}..{end}, inside {expression_start}..{expression_end} and over the operator at \
             {operator}: {diagnostics:?}"
        );
    }
}

#[test]
fn r261_untyped_operators_fold_exactly_and_stay_untyped() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FOLD_SOURCE);
    assert_errors_at_operators(&platform, UNTYPED_FOLD_ERROR_SOURCE, &[("1 / 0", "/")]);
}

#[test]
fn r261_untyped_float_operators_fold_exactly_and_take_no_remainder() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FLOAT_FOLD_SOURCE);
    assert_errors_at_operators(&platform, UNTYPED_FLOAT_FOLD_ERROR_SOURCE, &[("7.5 % 2", "%"), ("1.0 / 0", "/")]);
}

const UNTYPED_PLACE_SOURCE: &str = r#"scope main;

const NS: u64 = 1e9;

const scale := fn(value: u16) -> u16 {
    return value;
};

const place := fn(count: u8) {
    let sum := count + 250;
    let back: u8 = sum;
    let over := count + 300; // error: 300 takes u8 from the other operand
    let fits := scale(60000);
    let narrow: u16 = fits;
    let past := scale(70000); // error: 70000 takes u16 from the parameter
    let big: u8 = 256; // error: u8 cannot hold 256
    let negative: u32 = -1; // error: u32 cannot hold -1
    let half: u32 = 0.5; // error: u32 cannot hold 0.5
    let billion: u64 = 1e9;
    let integer_zero: u8 = -0;
};
"#;

const UNTYPED_FLOAT_PLACE_SOURCE: &str = r#"scope main;

const f32.(_ & _) := fn(left: f32, right: f32) -> f32 {
    return left;
};

const place := fn() {
    let masked := 0.5 & 0.25;
    let single: f32 = masked;
    let tenth: f32 = 0.1;
    let negative_zero: u8 = -0.0;
};
"#;

const UNTYPED_NO_OVERLOAD_SOURCE: &str = r#"scope main;

const place := fn() {
    let masked := 0.5 & 0.25; // error: no & over floats is attached
};
"#;

#[test]
fn r261_untyped_literal_takes_the_type_its_place_operand_or_parameter_gives() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_PLACE_SOURCE);
}

#[test]
fn r261_untyped_float_takes_the_type_its_place_or_only_overload_gives() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FLOAT_PLACE_SOURCE);
    assert_errors_at_marks(&platform, UNTYPED_NO_OVERLOAD_SOURCE);
}

const UNTYPED_DEFAULT_SOURCE: &str = r#"scope main;

const pick := fn(value: u8) -> u8 {
    return value;
};

const pick := fn(value: s32) -> s32 {
    return value;
};

const root := fn(value: f32) -> f32 {
    return value;
};

const root := fn(value: f64) -> f64 {
    return value;
};

const f32.(_ & _) := fn(left: f32, right: f32) -> f32 {
    return left;
};

const f64.(_ & _) := fn(left: f64, right: f64) -> f64 {
    return left;
};

const defaults := fn() {
    let offset := -1;
    let offset_wide: s64 = offset;
    let offset_unsigned: u32 = offset; // error: -1 alone is an s32
    let total := 1 + 2;
    let total_small: u8 = total; // error: 1 + 2 alone is an s32
    let ratio := 1.5;
    let ratio_precise: f64 = ratio;
    let ratio_single: f32 = ratio; // error: 1.5 alone is an f64
    let large := 3000000000; // error: s32 cannot hold 3000000000
    let picked := pick(1);
    let picked_signed: s32 = picked;
    let picked_small: u8 = picked; // error: pick(1) defaults to the s32 overload
    let rooted := root(2.0);
    let rooted_precise: f64 = rooted;
    let rooted_single: f32 = rooted; // error: root(2.0) defaults to the f64 overload
    let masked := 0.5 & 0.25;
    let masked_precise: f64 = masked;
    let masked_single: f32 = masked; // error: 0.5 & 0.25 defaults to the f64 overload
    let mut frames := 0; // error: a let mut from untyped literals states its type
    let mut ticks: u64 = 0;
};
"#;

#[test]
fn r261_untyped_literal_defaults_to_s32_and_f64_where_nothing_decides() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_DEFAULT_SOURCE);
}

const UNTYPED_RANGE_SOURCE: &str = r#"scope main;

const walk := fn() {
    for index in 0..4 {
        let narrow: u8 = index;
    }
};
"#;

const UNTYPED_RANGE_FIXED_SOURCE: &str = r#"scope main;

const walk := fn() {
    for index in u8.(0)..4 {
        let narrow: u8 = index;
    }
};
"#;

#[test]
fn r261_range_of_untyped_literals_walks_s32_and_the_help_types_it() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, UNTYPED_RANGE_SOURCE.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "an s32 loop variable used as u8 is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"].as_str(), Some("error"));
    assert_eq!(
        certain_edits_applied(UNTYPED_RANGE_SOURCE, &diagnostics[0]),
        UNTYPED_RANGE_FIXED_SOURCE,
        "the certain help types the range"
    );
    assert_errors_at_marks(&platform, UNTYPED_RANGE_FIXED_SOURCE);
}

const BOOLEAN_VOID_SOURCE: &str = r#"scope main;

const Empty := struct {};

const Marked := struct {
    marker: void;
    count: u32;
};

const Holder := struct(T: type) {
    item: T;
    count: u32;
};

const tick := fn() {
};

const tock := fn() -> void {
    return tick();
};

const values := fn() {
    let flag := true;
    let flag_wide: b8 = flag;
    let small: b1 = true;
    let small_read: b8 = small;
    let off: b1 = false;
    let returned: void = tick();
    let unit: void = .{};
    let empty: Empty = .{};
    let marked: Marked = .{ marker = .{}, count = 1 };
    let markers: void[2] = .{ .{}, .{} };
    let held: Holder(void) = .{ item = .{}, count = 2 };
    let held_empty: Holder(Empty) = .{ item = .{}, count = 3 };
};
"#;

const BOOLEAN_VOID_ERROR_SOURCE: &str = r#"scope main;

const tick := fn() {
};

const values := fn() {
    let flag := true;
    let flag_small: b1 = flag; // error: an unplaced true is a b8
    let number: u8 = true; // error: a boolean takes only b1 or b8
    let count: u32 = tick(); // error: a function without -> returns void
};
"#;

#[test]
fn r115_booleans_take_b1_or_b8_and_void_stands_wherever_a_type_does() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, BOOLEAN_VOID_SOURCE);
    assert_errors_at_marks(&platform, BOOLEAN_VOID_ERROR_SOURCE);
}

const DISTINCT_INHERIT_SOURCE: &str = r#"scope main;

const Tally := struct {
    count: u32;
};

const Tally.total := fn(tally: *Tally) -> u32 {
    return tally.count;
};

const Tally.keep := fn(tally: Tally, maybe: ?Tally) -> ?Tally {
    return maybe;
};

const Tally.first_of := fn(pair: Tally[2]) -> Tally {
    return pair[0];
};

const Tally.bump := fn(tally: *mut Tally) -> *mut Tally {
    return tally;
};

const Tally.label := fn(tally: Tally) -> u32 {
    return tally.count;
};

const Tally.merge := fn(left: Tally, right: Tally) -> Tally {
    return .{ count = left.count + right.count };
};

const Score := distinct Tally;

const Score.label := fn(score: Score) -> b8 {
    return true;
};

const Score.bonus := fn(score: Score) -> u32 {
    return 1;
};

const inherit := fn(score: Score, other: Score, tally: Tally, maybe: ?Tally, tallies: Tally[2], scores: Score[2]) {
    let total: u32 = score.total();
    let kept: ?Score = score.keep(maybe);
    let first: Score = Score.first_of(tallies);
    let label: b8 = score.label();
    let bonus: u32 = score.bonus();
    let merged: Score = score.merge(other);
    let merged_base := score.merge(tally); // error: the second parameter Tally became Score
    let merged_raw: Tally = score.merge(other); // error: the returned Tally became Score
    let kept_base: ?Tally = score.keep(maybe); // error: the returned ?Tally became ?Score
    let first_wrong := Score.first_of(scores); // error: Tally[2] stays Tally[2]
    let raw: Tally = score; // error: a Score is no Tally
    let mut held: Score = score;
    let bumped: *mut Score = held.bump();
    let bumped_base: *mut Tally = held.bump(); // error: the returned *mut Tally became *mut Score
};
"#;

const DISTINCT_OPERATOR_SOURCE: &str = r#"scope main;

const Meters := distinct u32;
const Seconds := distinct u32;

const (_ * _) := fn(factor: s8, length: u32) -> u32 {
    return length;
};

const Meters.doubled := fn(length: Meters) -> Meters {
    return length + length;
};

const measure := fn(length: Meters, other: Meters, time: Seconds, raw: u32, factor: s8) {
    let sum: Meters = length + other;
    let product: Meters = length * other;
    let twice: Meters = length * 2;
    let doubled: Meters = length.doubled();
    let top: Meters = Meters.maximum;
    let scaled: u32 = factor * raw;
    let mixed := length + time; // error: a Meters never adds to a Seconds
    let free := factor * length; // error: a free operator over the base is not inherited
    let back: u32 = length; // error: a Meters is no u32
    let sibling: Seconds = length; // error: a Meters is no Seconds
    let into: Meters = raw; // error: a u32 is no Meters
    let top_raw: u32 = Meters.maximum; // error: Meters.maximum is a Meters
};
"#;

const DISTINCT_PHANTOM_SOURCE: &str = r#"scope main;

const Euro := struct {};
const Dollar := struct {};
const Money := distinct(Currency: type) s64;

const spend := fn(euros: Money(Euro), dollars: Money(Dollar)) {
    let more: Money(Euro) = euros * 2;
    let total: Money(Euro) = Money(Euro).(250) + Money(Euro).(100);
    let summed: Money(Euro) = euros + total;
    let mixed := euros + dollars; // error: Money(Euro) and Money(Dollar) are two types
    let held: Money(Euro) = dollars; // error: a Money(Dollar) is no Money(Euro)
};
"#;

/// The clause that a `distinct` gives a foreign type a shape membership, R-222, has no observable before shape
/// membership is checked, through `requires` at P5, R-154, and shapes at P6, R-223; their gates check it.
#[test]
fn r033_distinct_type_inherits_attachments_with_itself_substituted() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, DISTINCT_INHERIT_SOURCE);
    assert_errors_at_marks(&platform, DISTINCT_OPERATOR_SOURCE);
    assert_errors_at_marks(&platform, DISTINCT_PHANTOM_SOURCE);
}

const BESTIARY: &str = r"scope bestiary;

pub const Player := struct {
    health: u32;
    armor: u32;
};

pub const Enemy := distinct Player;

pub const enemy_from := fn(player: Player) -> Enemy {
    return Enemy.(player);
};
";

const DISTINCT_STRUCT_SOURCE: &str = r#"scope main;

const .{ Player, Enemy, enemy_from } := scope "bestiary";

const Boss := distinct Player;

const Duel := struct {
    first: *Player;
};

const Feud := distinct Duel;

const fight := fn(player: Player, pointer: *mut Enemy, base: *Player) {
    let mut enemy: Enemy = .{ health = 3, armor = 1 };
    let built := Enemy.{ health = 3, armor = 1 };
    let same: Enemy = built;
    let left: u32 = built.health - built.armor;
    enemy.health = 7;
    pointer.armor += 1;
    let from_base: Enemy = enemy_from(player);
    let back: Player = Player.(enemy);
    let boss: Boss = .{ health = left, armor = left };
    let mut feud: Feud = .{ first = base };
    feud.first = base;
    let health_wrong: b8 = built.health; // error: the field keeps the base's type, u32
    let missing := built.mana; // error: the base has no such field
    let player_wrong: Player = enemy; // error: an Enemy is no Player
    let enemy_wrong: Enemy = player; // error: a Player is no Enemy
    feud.first = pointer; // error: the field stays a *Player, and an *mut Enemy is none
};
"#;

const DISTINCT_FIELD_CLASH_SOURCE: &str = r#"scope main;

const Player := struct {
    health: u32;
};

const Enemy := distinct Player;

const Enemy.health := fn(enemy: *Enemy) -> u32 { // error: Enemy has the base's field health
    return 0;
};
"#;

#[test]
fn r033_distinct_of_a_struct_keeps_every_field() {
    let platform = platform_with_std(Seed(0));
    let bestiary = Path::new(PROJECT_DIRECTORY).join("bestiary.nl");
    platform.files.write(&bestiary, BESTIARY.as_bytes()).expect("the simulated file system writes");
    assert_errors_at_marks(&platform, DISTINCT_STRUCT_SOURCE);
    assert_errors_at_marks(&platform, DISTINCT_FIELD_CLASH_SOURCE);
}

const DISTINCT_DEFAULT_SOURCE: &str = r#"scope main;

const Player := struct {
    health: u32;
    armor: u32 = 5;
};

const Enemy := distinct Player;

const Crate := distinct struct {
    count: u32 = 1;
};

const spawn := fn() {
    let enemy := Enemy.{ health = 3 };
    let armor: u32 = enemy.armor;
    let crate: Crate = .{};
    let missing: Enemy = .{ armor = 1 }; // error: health has no default, as in Player
};
"#;

#[test]
fn r033_distinct_of_a_struct_keeps_every_default() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, DISTINCT_DEFAULT_SOURCE);
}

const UNITS_PATH: &str = "/project/units.nl";

const UNITS_SOURCE: &str = r#"scope units;

pub const Meters := distinct u32;
pub const Feet := distinct u32;
pub const Points := pub distinct u32;
pub const Wrapped := distinct(T: type) T;
pub const Sum := pub distinct(T: type) T;

pub const Tally := struct {
    count: u32;
};

pub const Meters.(_) := fn(length: Feet) -> Meters {
    return Meters.(u32.(length) * 3 / 10);
};

pub const meters_from := fn(count: u32) -> Meters {
    return Meters.(count);
};

pub const wrapped_from := fn(count: u32) -> Wrapped(u32) {
    return Wrapped(u32).(count);
};
"#;

const UNITS_CONVERT_SOURCE: &str = r#"scope main;

const .{ Meters, Feet, Points, Wrapped, Sum, Tally, meters_from, wrapped_from } := scope "units";

const Yards := distinct u32;

const Tally.(_) := fn(length: Yards) -> Tally {
    return .{ count = u32.(length) };
};

const convert := fn(feet: Feet, yards: Yards, length: Meters, raw: u32) {
    let from_feet: Meters = Meters.(feet);
    let from_yards: Tally = Tally.(yards);
    let literal: Meters = Meters.(100);
    let placed: Meters = 5;
    let product: Meters = Meters.(250) * 2;
    let twice: Meters = length * 2;
    let base: u32 = u32.(length);
    let points: Points = Points.(raw);
    let made: Meters = meters_from(raw);
    let guarded: Meters = Meters.(raw); // error: a run time u32 converts into Meters only in units
    let wrapped: Wrapped(u32) = wrapped_from(raw);
    let wrapped_guarded := Wrapped(u32).(raw); // error: only units, which declares Wrapped, converts into Wrapped(u32)
    let summed: Sum(u32) = Sum(u32).(raw);
};
"#;

const UNITS_THIRD_PARTY_SOURCE: &str = r#"scope main;

const .{ Feet, Tally } := scope "units";

const Tally.(_) := fn(length: Feet) -> Tally { // error: main declares neither Tally nor Feet
    return .{ count = 0 };
};
"#;

/// The simulated platform of `platform_with_std` holding `units.nl` beside `main.nl`.
fn platform_with_units(seed: Seed) -> Platform {
    let platform = platform_with_std(seed);
    platform.files.write(Path::new(UNITS_PATH), UNITS_SOURCE.as_bytes()).expect("the simulated file system writes");
    platform
}

#[test]
fn r044_distinct_converts_from_run_time_values_only_in_its_module_unless_pub() {
    let platform = platform_with_units(Seed(0));
    assert_errors_at_marks(&platform, UNITS_CONVERT_SOURCE);
}

#[test]
fn r044_conversion_operator_only_from_the_target_or_source_scope() {
    let platform = platform_with_units(Seed(0));
    assert_errors_at_marks(&platform, UNITS_THIRD_PARTY_SOURCE);
}

const CONVERSION_SOURCE: &str = r#"scope main;

const Tally := struct {
    count: u32;
};

const Meters := distinct u32;

const convert := fn(length: Meters, count: u32) {
    let inside: Meters = Meters.(count);
    let base: u32 = u32.(length);
    let signed_wide: s64 = s64.(count);
    let typed := u8.(200);
    let typed_back: u8 = typed;
    let wide: u64 = length; // error: a distinct type stays out of widening
    let built := Tally.(.{ count = 1 }); // error: a .{ ... } is never converted
    let signed := s32.(count); // error: u32 to s32 is a std/convert call
    let overflow := u8.(300); // error: u8 cannot hold 300
    let shaped := Tally.(5); // error: a Tally takes no integer literal
};
"#;

#[test]
fn r044_conversions_are_explicit_and_only_widening_or_declared() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, CONVERSION_SOURCE);
}

const FLOAT_CONVERSION_SOURCE: &str = r#"scope main;

const convert := fn(count: u32, ratio: f64, single: f32, small: u8) {
    let precise: f64 = f64.(single);
    let counted: f64 = f64.(count);
    let small_single: f32 = f32.(small);
    let literal: f32 = f32.(1.5);
    let narrow := f32.(ratio); // error: f64 to f32 is a std/convert call
    let rounded := f32.(count); // error: u32 to f32 may round, a std/convert call
};
"#;

#[test]
fn r044_float_conversions_are_only_those_that_keep_every_value() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, FLOAT_CONVERSION_SOURCE);
}

/// `nya <words> -format json` on a fresh simulated platform holding `std` and every `(file name, source)` of `files`
/// under `/project`: the exit code and every event the run prints.
pub fn project_events(files: &[(&str, &str)], words: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    for &(name, source) in files {
        let path = Path::new(PROJECT_DIRECTORY).join(name);
        platform.files.write(&path, source.as_bytes()).expect("the simulated file system writes");
    }
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    (code, events)
}

/// The path of the file `file` of a project, as `project_events` writes it.
pub fn project_path(file: &str) -> String {
    format!("{PROJECT_DIRECTORY}/{file}")
}

/// `<path>:<line>:<column>`, 1-based, of the first `needle` in the file `file` of `files`, plus `offset` bytes: the
/// location `nya query -at` takes.
pub fn location_in(files: &[(&str, &str)], file: &str, needle: &str, offset: usize) -> String {
    let (_, source) = files.iter().find(|(name, _)| *name == file).expect("the file is one of the project's");
    let start = source.find(needle).expect("the needle is in the file") + offset;
    let before = &source[..start];
    let line = before.matches('\n').count() + 1;
    let column = start - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
    format!("{}:{line}:{column}", project_path(file))
}

/// The `(file name, line)` of every span in R-336's form that `events` hold, at any depth, in the order met.
pub fn event_places(events: &[serde_json::Value]) -> Vec<(String, u64)> {
    let mut pending: Vec<&serde_json::Value> = events.iter().rev().collect();
    let mut places = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Object(fields) => {
                if fields.get("file").is_some_and(serde_json::Value::is_string) && fields.contains_key("line") {
                    places.push(span_place(value));
                }
                pending.extend(fields.values().rev());
            }
            serde_json::Value::Array(items) => pending.extend(items.iter().rev()),
            _ => {}
        }
    }
    places
}

/// A library declaring `Price`, the fixture of the import and visibility tests.
pub const MONEY: &str = r"scope money;

pub const Price := struct {
    cents: s64;
};

pub const unit := fn() -> Price {
    return .{ cents = 250 };
};
";

/// A library declaring a free `(_ * _)` over `money.Price`, R-192.
pub const SCALE: &str = r#"scope scale;

const money := scope "money";

pub const (_ * _) := fn(count: s64, price: money.Price) -> money.Price {
    return .{ cents = count * price.cents };
};
"#;

/// A library declaring the precedence group `merge` between `add` and `compare`, R-269.
pub const MERGING: &str = r#"scope merging;

const meta := scope "std/meta";

pub const PRECEDENCE := meta.precedence_groups(.{
    .merge = .{ lower_than = .{ .add }, higher_than = .{ .compare } },
});
"#;

/// The function every R-116 error case below is a body of, its parameters one of each operand kind.
fn r116_probe(body: &str) -> String {
    format!(
        "scope main;\n\nconst probe := fn(small: u8, count: u32, wide: u64, signed: s32, other: s32) {{\n{body}\n}};\n"
    )
}

const R116_OPERATORS: &str = r"scope main;

const mix := fn(count: u32, signed: s32) -> u32 {
    let mut total: u32 = count +% 250;
    total = total -% 3;
    total = total *% 7;
    let third := count / 3;
    total += count;
    total -= third;
    total *= 2;
    total /= 3;
    total %= 5;
    total &= 255;
    total |= 1;
    total ^= 2;
    let negative := -signed;
    let flipped := ~count;
    return total + third / 2;
};
";

#[test]
fn r116_integer_operators_check_by_their_rules() {
    assert_project_clean(
        &[(MAIN, R116_OPERATORS)],
        "wrapping, unsigned division and every compound assignment but the shifts check",
    );
    let division = r116_probe("    let quotient := signed / other;");
    let files = [(MAIN, division.as_str())];
    let error = assert_project_one_error(&files, MAIN, "signed / other", "`/` on signed integers");
    assert_message_names(&error, &DIVISIONS);
    let remainder = r116_probe("    let remainder := signed % other;");
    let files = [(MAIN, remainder.as_str())];
    let error = assert_project_one_error(&files, MAIN, "signed % other", "`%` on signed integers");
    assert_message_names(&error, &REMAINDERS);
    let typed: [(&str, &str, &[&str; 3], &str); 4] = [
        (
            "scope main;\n\nconst OFFSET: s32 = -7;\nconst HALF: s32 = OFFSET / 2;\n",
            "OFFSET / 2",
            &DIVISIONS,
            "`/` on a typed signed constant",
        ),
        (
            "scope main;\n\nconst OFFSET: s32 = -7;\nconst REST: s32 = OFFSET % 2;\n",
            "OFFSET % 2",
            &REMAINDERS,
            "`%` on a typed signed constant",
        ),
        (
            "scope main;\n\nconst halve := fn($count: s32) -> s32 {\n    return count / 2;\n};\n\nconst HALF: s32 = halve(-7);\n",
            "count / 2",
            &DIVISIONS,
            "`/` on a `$` parameter of a signed type",
        ),
        (
            "scope main;\n\nconst rest := fn($count: s32) -> s32 {\n    return count % 2;\n};\n\nconst REST: s32 = rest(-7);\n",
            "count % 2",
            &REMAINDERS,
            "`%` on a `$` parameter of a signed type",
        ),
    ];
    for (source, needle, names, why) in typed {
        let files = [(MAIN, source)];
        let error = assert_project_one_error(&files, MAIN, needle, why);
        assert_message_names(&error, names);
    }
    let cases: &[(&str, &str, &str)] = &[
        ("    let negative := -count;", "-count", "prefix `-` on an unsigned integer"),
        ("    let masked := signed & other;", "signed & other", "`&` on a signed integer"),
        ("    let flipped := ~signed;", "~signed", "`~` on a signed integer"),
        ("    let mut total: u32 = count;\n    total +%= 1;", "total +%= 1", "`+%=` is no compound assignment"),
    ];
    for &(body, needle, why) in cases {
        let source = r116_probe(body);
        assert_project_one_error(&[(MAIN, source.as_str())], MAIN, needle, why);
    }
}

const R116_SHIFTS: &str = r"scope main;

const shift := fn(small: u8, count: u32, wide: u64) -> u32 {
    let shifted: u32 = count << wide;
    let by_literal := count >> 3;
    let mut total: u32 = shifted + by_literal;
    total <<= small;
    total >>= 1;
    let mask: u64 = 1 << wide;
    return total;
};
";

#[test]
fn r116_shift_takes_any_unsigned_amount_and_has_its_left_operand_type() {
    assert_project_clean(
        &[(MAIN, R116_SHIFTS)],
        "a shift by any unsigned, a literal amount, `<<=`, `>>=` and a literal left operand the expected type picks",
    );
    let cases: &[(&str, &str, &str)] = &[
        ("    let shifted := count << -1;", "count << -1", "a negative literal shift amount"),
        ("    let narrow: u8 = count << small;", "count << small", "a shift has its left operand's type"),
    ];
    for &(body, needle, why) in cases {
        let source = r116_probe(body);
        assert_project_one_error(&[(MAIN, source.as_str())], MAIN, needle, why);
    }
    let unplaced = r116_probe("    let mask := 1 << wide;");
    let files = [(MAIN, unplaced.as_str())];
    let error = assert_project_one_error(&files, MAIN, "1 << wide", "an untyped left operand, nothing expected");
    assert_eq!(assert_one_edit(&error, "1", "u64.(1)"), "certain", "the help is certain: {error:?}");
}

/// The functions R-116's error on a signed `/` names, and those it names on a signed `%`.
const DIVISIONS: [&str; 3] = ["math.div_truncate", "math.div_floor", "math.div_euclid"];
const REMAINDERS: [&str; 3] = ["math.rem_truncate", "math.rem_floor", "math.rem_euclid"];

/// Asserts the message of `diagnostic` names each of `names`.
fn assert_message_names(diagnostic: &serde_json::Value, names: &[&str]) {
    let message = diagnostic["message"].as_str().unwrap_or_default();
    for name in names {
        assert!(message.contains(name), "the error names `{name}`: {message}");
    }
}

/// Asserts `diagnostic` offers exactly one edit, replacing the span whose text is `span` with `text`; returns its
/// applicability, one of R-141's two.
pub fn assert_one_edit(diagnostic: &serde_json::Value, span: &str, text: &str) -> String {
    let edits = diagnostic["edits"].as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "one edit: {diagnostic:?}");
    assert_eq!(
        (edits[0]["span"]["text"].as_str(), edits[0]["text"].as_str()),
        (Some(span), Some(text)),
        "the edit: {diagnostic:?}"
    );
    let applicability = edits[0]["applicability"].as_str().unwrap_or_default().to_owned();
    assert!(["certain", "suggested"].contains(&applicability.as_str()), "an applicability of R-141: {diagnostic:?}");
    applicability
}

const R116_FLOATS: &str = r"scope main;

const ratio := fn(left: f64, right: f64, small: f32) -> f64 {
    let quotient := left / right;
    let negated := -left;
    let mut total := quotient * right + negated - left;
    total /= 2.0;
    if left < right and left <= right and right > left and right >= left and left != right {
        total = total + 1.0;
    }
    let halved: f32 = small / 2.0;
    return total;
};
";

#[test]
fn r116_float_operators_check_and_floats_take_no_remainder() {
    assert_project_clean(&[(MAIN, R116_FLOATS)], "`+ - * /`, prefix `-`, `/=` and the comparisons on floats");
    let remainder = "scope main;\n\nconst rest := fn(left: f64, right: f64) -> f64 {\n    return left % right;\n};\n";
    let files = [(MAIN, remainder)];
    assert_project_one_error(&files, MAIN, "left % right", "floats have no `%`");
}

const R249_MASKS: &str = r"scope main;

const Mask := struct {
    bits: u32;
};

const Mask.(_ & _) := fn(left: Mask, right: Mask) -> Mask {
    return .{ bits = left.bits & right.bits };
};

const Mask.(_ | _) := fn(left: Mask, right: Mask) -> Mask {
    return .{ bits = left.bits | right.bits };
};

const Mask.(_ ^ _) := fn(left: Mask, right: Mask) -> Mask {
    return .{ bits = left.bits ^ right.bits };
};

const Mask.(~_) := fn(mask: Mask) -> Mask {
    return .{ bits = ~mask.bits };
};

const combine := fn(left: Mask, right: Mask) -> Mask {
    let both := left & right;
    let either := left | right;
    let differ := both ^ either;
    let mut flipped := ~differ;
    flipped &= left;
    return flipped | both & right;
};

const built := fn() -> u32 {
    let table: u32[3] = .{ 1, 2, 3 };
    let view: Slice(*u32) = .{ 4, 5, 6 };
    return table[0] + view[2];
};
";

#[test]
fn r249_bitwise_operators_attach_to_a_type_like_the_rest() {
    assert_project_clean(
        &[(MAIN, R249_MASKS)],
        "a type attaching `& | ^ ~` takes them and `&=`, and `Array` and `Slice` build from `.{ }` literals",
    );
    let unattached = "scope main;\n\nconst Bare := struct {\n    bits: u32;\n};\n\nconst merge := fn(left: Bare, right: Bare) -> Bare {\n    return left | right;\n};\n";
    let files = [(MAIN, unattached)];
    assert_project_one_error(&files, MAIN, "left | right", "a type attaching no `|` has none");
}

const R258_PRELUDE: &str = r#"scope main;

const io := scope "std/io";

const pick := fn(found: ?u16, fallback: Option(u16)) -> Branch(u16, void) {
    let mut chosen: u16 = 0;
    let mut present: b8 = false;
    switch found {
        case .some(port): {
            chosen = port;
            present = true;
        };
        case .none: {};
    }
    if not present {
        switch fallback {
            case .some(port): {
                chosen = port;
                present = true;
            };
            case .none: {};
        }
    }
    let result: Branch(u16, void) = switch present {
        case true: { .proceed(chosen) };
        case false: { .stop(.{}) };
    };
    return result;
};

const order_of := fn(left: u32, right: u32) -> Order {
    if left < right {
        return .less;
    }
    if left == right {
        return Order.equal;
    }
    return .greater;
};

const halt := fn() -> noreturn {
    loop {}
};

const sum := fn(values: Slice(*u16), found: ?u16) -> u16 {
    let .some(start) := found else {
        return 0;
    };
    let mut total: u16 = start;
    for value in values {
        total += *value;
    }
    let span: Range(u16) = 0..total;
    for step in span {
        assert step < total;
    }
    let closed: RangeInclusive(u16) = 1..=start;
    for step in closed {
        total += step;
    }
    while total > 100 {
        total -= 1;
    }
    if found is .none {
        total = 0;
    }
    if let .some(port) := found {
        total += port;
    }
    let mut next: ?u16 = found;
    while let .some(port) := next {
        total += port;
        next = .none;
    }
    let wanted: u16 = 7;
    if (wanted in values) and (total > 0 or start == 1) {
        total += values[0];
    }
    return total;
};

const table := fn() -> u64 {
    let counts: u16[3] = .{ 1, 2, 3 };
    let same: Array(u16, 3) = counts;
    let middle: u16 = same[1];
    let wide: u64 = middle;
    let wider: u64 = widen(counts[2]);
    return wide + wider;
};

const label := fn() -> String {
    return "port";
};

const main := fn() {
    let found: ?u16 = .some(8080);
    let picked := pick(found, .none);
    io.println("picked");
};
"#;

/// The 1-based line of language/core.nl's declaration marked `@lang(.<item>)`, the line after the mark, R-401.
fn core_line_marked(item: &str) -> u64 {
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    let core = String::from_utf8(core).expect("language/core.nl is UTF-8");
    let mark = format!("@lang(.{item})");
    let index = core.lines().position(|line| line.trim() == mark).expect("language/core.nl marks the item");
    u64::try_from(index + 2).expect("a line number fits u64")
}

#[test]
fn r258_prelude_is_seen_without_import_and_only_std_core() {
    assert_project_clean(
        &[(MAIN, R258_PRELUDE)],
        "the prelude's types, `Order` and its values, `Slice`, `Range`, `RangeInclusive`, `Array`, `T[N]`, `String`, \
         `widen`, `..=`, indexing, the free `in` over a slice and its control forms need no line",
    );
    for (name, item, shadowing) in [
        ("String", "string", "scope main;\n\nconst String := struct {\n    bytes: u64;\n};\n"),
        ("void", "void", "scope main;\n\nconst void := struct {};\n"),
    ] {
        let files = [(MAIN, shadowing)];
        let needle = format!("const {name}");
        let error = assert_project_one_error(&files, MAIN, &needle, "binding a prelude name shadows it");
        let prelude = ("core.nl".to_owned(), core_line_marked(item));
        let places = span_places(&error);
        assert!(places.contains(&prelude), "the error names the prelude's `{name}` at {prelude:?}: {places:?}");
    }
    let cases: &[(&str, &str, &str)] = &[
        (
            "scope main;\n\nconst main := fn() {\n    io.println(\"picked\");\n};\n",
            "io.println",
            "the rest of std is imported",
        ),
        (
            "scope main;\n\nconst same := fn(value: u32) -> Self {\n    return value;\n};\n",
            "-> Self",
            "`Self` names nothing outside a shape's attached declarations",
        ),
    ];
    for &(source, needle, why) in cases {
        assert_project_one_error(&[(MAIN, source)], MAIN, needle, why);
    }
}

const R276_CHAINS: &str = r"scope main;

const Entry := struct {
    port: ?u16;
};

const entry_port := fn(found: ?Entry) -> u16 {
    let mut result: u16 = 0;
    switch found {
        case .some(entry) if let .some(port) := entry.port and port > 1024: {
            result = port;
        };
        case _: {};
    }
    return result;
};

const first_port := fn(found: ?u16, ready: b8, open: b8) -> u16 {
    let mut result: u16 = 1;
    if let .some(port) := found and port > 1024 and ready {
        result = port;
    } else {
        result = 2;
    }
    if let true := (ready and open) {
        result = 3;
    } else {
        result = 4;
    }
    if let .some(port) := found and (ready and open) {
        result = port;
    }
    if let .some(port) := found {
        result = port + 1;
    }
    return result;
};
";

#[test]
fn r276_let_chain_binds_left_to_right_and_its_value_ends_at_and() {
    assert_project_clean(
        &[(MAIN, R276_CHAINS)],
        "let-chains in a guard and in `if let`, a parenthesized `and` among them, and an `if let` without `else` \
         whose generated arm never warns",
    );
    let reversed = R276_CHAINS.replace(
        "if let .some(port) := entry.port and port > 1024",
        "if port > 1024 and let .some(port) := entry.port",
    );
    let files = [(MAIN, reversed.as_str())];
    assert_project_one_error(&files, MAIN, "if port > 1024 and let", "an entry reads only the names before it");
    let alternative = R276_CHAINS.replace("found and port > 1024 and ready", "found or ready");
    let files = [(MAIN, alternative.as_str())];
    let error = assert_project_one_error(&files, MAIN, "found or ready", "a top-level `or` after the value");
    assert_one_edit(&error, "found or ready", "(found or ready)");
}

/// The message a phase's not yet supported construct reports, which a type error never carries.
const NOT_SUPPORTED: &str = "not supported yet";

#[test]
fn r101_boolean_operators_take_b8_only() {
    let platform = platform_with_std(Seed(0));
    let clean = function_source("first: b8, second: b8, third: b8", "b8", "(first and not second) or third");
    let (_, code, diagnostics) = check_run(&platform, clean.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "`and`, `or` and `not` over `b8` check: {diagnostics:?}");
    let wrong: &[(&str, &str)] = &[
        ("count: u32, flag: b8", "count and flag"),
        ("count: u32, flag: b8", "flag and count"),
        ("count: u32, flag: b8", "count or flag"),
        ("count: u32, flag: b8", "flag or count"),
        ("count: u32, flag: b8", "not count"),
        ("count: u64, flag: b8", "flag and count == count and not count"),
    ];
    for (parameters, expression) in wrong {
        let source = function_source(parameters, "b8", expression);
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "`{expression}` is one error: {diagnostics:?}");
        let operand = expression.rfind("count").expect("the expression names `count`") as u64;
        let span = primary_span(&diagnostics[0]);
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64()),
            (Some(4), Some(BODY_EXPRESSION_COLUMN + operand)),
            "the error on `{expression}` is at its operand that is no `b8`: {span}"
        );
        let message = diagnostics[0]["message"].as_str().expect("a message");
        assert!(!message.contains(NOT_SUPPORTED), "`{expression}` is a type error: {message}");
    }
}

#[test]
fn r101_and_or_and_not_are_never_redefined() {
    let platform = platform_with_std(Seed(0));
    let redefined: &[(&str, &str)] = &[
        ("(_ and _)", "fn(left: b8, right: b8) -> b8 {\n    return left;\n}"),
        ("(_ or _)", "fn(left: b8, right: b8) -> b8 {\n    return right;\n}"),
        ("(not _)", "fn(value: b8) -> b8 {\n    return value;\n}"),
        ("(_ and _)", "fn(left: u32, right: u32) -> u32 {\n    return left;\n}"),
        ("(_ or _)", "fn(left: u32, right: u32) -> u32 {\n    return right;\n}"),
        ("(not _)", "fn(value: u32) -> u32 {\n    return value;\n}"),
    ];
    for (name, function) in redefined {
        let source = format!("scope main;\n\nconst {name} := {function};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(
            (code, diagnostics.len()),
            (1, 1),
            "declaring `{name}` as `{function}` is one error: {diagnostics:?}"
        );
        let span = primary_span(&diagnostics[0]);
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64()),
            (Some(3), Some(7)),
            "the error is at the name `{name}` of the declaration: {span}"
        );
        let message = diagnostics[0]["message"].as_str().expect("a message");
        assert!(!message.contains(NOT_SUPPORTED), "declaring `{name}` is refused, not deferred: {message}");
    }
}

/// `nya check` over `source` on a simulated platform holding `std`: the exit code and the diagnostic events.
fn check_text(source: &str) -> (u8, Vec<serde_json::Value>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

/// The file and line of a diagnostic's first span.
fn diagnostic_location(diagnostic: &serde_json::Value) -> (Option<&str>, Option<u64>) {
    let span = &diagnostic["spans"][0];
    (span["file"].as_str(), span["line"].as_u64())
}

const GENERIC_STACK: &str = "scope main;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity];
    top: T;
    count: u64;
};

const top_of := fn(stack: Stack(u32, 16)) -> u32 {
    return stack.top;
};

const top_again := fn(stack: Stack(u32, 16)) -> u32 {
    return top_of(stack);
};
";

const GENERIC_STACK_OTHER_CAPACITY: &str = "scope main;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity];
    top: T;
    count: u64;
};

const top_of := fn(stack: Stack(u32, 16)) -> u32 {
    return stack.top;
};

const top_small := fn(stack: Stack(u32, 8)) -> u32 {
    return top_of(stack);
};
";

const GENERIC_STACK_OTHER_ELEMENT: &str = "scope main;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity];
    top: T;
    count: u64;
};

const top_of := fn(stack: Stack(u64, 16)) -> u32 {
    return stack.top;
};
";

#[test]
fn r051_generic_struct_instantiates_once_per_set_of_type_and_value_arguments() {
    let (code, diagnostics) = check_text(GENERIC_STACK);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Stack(u32, 16)` written twice is one instance: {diagnostics:?}");
    let (code, diagnostics) = check_text(GENERIC_STACK_OTHER_CAPACITY);
    assert_eq!((code, diagnostics.len()), (1, 1), "`Stack(u32, 8)` is another instance: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_STACK_OTHER_CAPACITY, "return top_of(stack);"))),
        "the error is at the argument"
    );
    let (code, diagnostics) = check_text(GENERIC_STACK_OTHER_ELEMENT);
    assert_eq!((code, diagnostics.len()), (1, 1), "`top` of `Stack(u64, 16)` is a u64, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_STACK_OTHER_ELEMENT, "return stack.top;"))),
        "the error is at the field read"
    );
}

const GENERIC_SHAPE: &str = "scope main;

const Shape := union(T: type) {
    circle: T;
    point;
};

const radius := fn(shape: Shape(u32)) -> u32 {
    return switch shape {
        case .circle(value): { value };
        case .point: { 0 };
    };
};

const radius_again := fn(shape: Shape(u32)) -> u32 {
    return radius(shape);
};
";

const GENERIC_SHAPE_WIDE: &str = "scope main;

const Shape := union(T: type) {
    circle: T;
    point;
};

const radius := fn(shape: Shape(u64)) -> u32 {
    switch shape {
        case .circle(value): {
            return value;
        };
        case .point: {};
    }
    return 0;
};
";

const GENERIC_SHAPE_OTHER_INSTANCE: &str = "scope main;

const Shape := union(T: type) {
    circle: T;
    point;
};

const radius := fn(shape: Shape(u32)) -> u32 {
    return switch shape {
        case .circle(value): { value };
        case .point: { 0 };
    };
};

const radius_flag := fn(shape: Shape(b8)) -> u32 {
    return radius(shape);
};
";

#[test]
fn r051_generic_union_instantiates_over_its_type_parameter() {
    let (code, diagnostics) = check_text(GENERIC_SHAPE);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Shape(u32)` binds its payload as a u32: {diagnostics:?}");
    let (code, diagnostics) = check_text(GENERIC_SHAPE_WIDE);
    assert_eq!((code, diagnostics.len()), (1, 1), "the payload of `Shape(u64)` is a u64, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_SHAPE_WIDE, "return value;"))),
        "the error is at the payload's return"
    );
    let (code, diagnostics) = check_text(GENERIC_SHAPE_OTHER_INSTANCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "`Shape(b8)` is no `Shape(u32)`: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_SHAPE_OTHER_INSTANCE, "return radius(shape);"))),
        "the error is at the argument"
    );
}

const BOUND_FROM_ARGUMENT: &str = "scope main;

const Box := struct(T: type) {
    item: T;
};

const unbox := fn(box: Box($T)) -> T {
    return box.item;
};

const number := fn(box: Box(u32)) -> u32 {
    return unbox(box);
};

const flag := fn(box: Box(b8)) -> b8 {
    return unbox(box);
};
";

const BOUND_FROM_ARGUMENT_WIDE: &str = "scope main;

const Box := struct(T: type) {
    item: T;
};

const unbox := fn(box: Box($T)) -> T {
    return box.item;
};

const number := fn(box: Box(u64)) -> u32 {
    return unbox(box);
};
";

#[test]
fn r051_dollar_type_in_a_parameter_binds_from_the_argument_type() {
    let (code, diagnostics) = check_text(BOUND_FROM_ARGUMENT);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Box($T)` binds `T` from each argument: {diagnostics:?}");
    let (code, diagnostics) = check_text(BOUND_FROM_ARGUMENT_WIDE);
    assert_eq!((code, diagnostics.len()), (1, 1), "`unbox` of a `Box(u64)` returns a u64, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(BOUND_FROM_ARGUMENT_WIDE, "return unbox(box);"))),
        "the error is at the call's return"
    );
}

const OPTION_BUILT_AND_READ: &str = "scope main;

const first_unless_equal := fn(low: u32, high: u32) -> ?u32 {
    return if low == high { .none } else { .some(low) };
};

const or_zero := fn(found: Option(u32)) -> u32 {
    return switch found {
        case .some(value): { value };
        case .none: { 0 };
    };
};

const found_or_zero := fn(low: u32, high: u32) -> u32 {
    return or_zero(first_unless_equal(low, high));
};
";

const OPTION_OTHER_PAYLOAD: &str = "scope main;

const rewrap := fn(found: ?u64) -> Option(u32) {
    return found;
};
";

const OPTION_VARIANT_UNKNOWN: &str = "scope main;

const or_zero := fn(found: ?u32) -> u32 {
    return switch found {
        case .some(value): { value };
        case .nothing: { 0 };
        case .none: { 0 };
    };
};
";

#[test]
fn r034_question_type_is_std_core_option_built_by_variant_and_read_by_switch() {
    let (code, diagnostics) = check_text(OPTION_BUILT_AND_READ);
    assert_eq!((code, diagnostics.len()), (0, 0), "`?u32` is `Option(u32)`, built and switched: {diagnostics:?}");
    let (code, diagnostics) = check_text(OPTION_OTHER_PAYLOAD);
    assert_eq!((code, diagnostics.len()), (1, 1), "`?u64` is no `Option(u32)`, u64 never narrows: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(OPTION_OTHER_PAYLOAD, "return found;"))),
        "the error is at the return"
    );
    let (code, diagnostics) = check_text(OPTION_VARIANT_UNKNOWN);
    assert_eq!((code, diagnostics.len()), (1, 1), "`Option` has exactly `none` and `some`: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(OPTION_VARIANT_UNKNOWN, "case .nothing"))),
        "the error is at the arm"
    );
}

const LIBRARY_UNION_MIRRORED: &str = "scope main;

const Maybe := union(T: type) {
    nothing;
    just: T;
};

const from_option := fn(option: ?u32) -> Maybe(u32) {
    return switch option {
        case .some(value): { .just(value) };
        case .none: { .nothing };
    };
};

const to_option := fn(maybe: Maybe(u32)) -> ?u32 {
    return switch maybe {
        case .just(value): { .some(value) };
        case .nothing: { .none };
    };
};
";

const LIBRARY_UNION_PAYLOAD_MISTYPED: &str = "scope main;

const Maybe := union(T: type) {
    nothing;
    just: T;
};

const from_option := fn(option: ?b8) -> Maybe(u32) {
    switch option {
        case .some(value): {
            return .just(value);
        };
        case .none: {};
    }
    return .nothing;
};
";

#[test]
fn r211_option_is_an_ordinary_union_whose_payload_is_its_instance_type() {
    let (code, diagnostics) = check_text(LIBRARY_UNION_MIRRORED);
    assert_eq!((code, diagnostics.len()), (0, 0), "`?u32` reads and builds as a program's own union: {diagnostics:?}");
    let (code, diagnostics) = check_text(LIBRARY_UNION_PAYLOAD_MISTYPED);
    assert_eq!((code, diagnostics.len()), (1, 1), "the payload of `?b8` is a b8, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(LIBRARY_UNION_PAYLOAD_MISTYPED, "return .just(value);"))),
        "the error is at the payload's return"
    );
}

/// `source` checks with no diagnostic.
pub fn assert_checks(platform: &Platform, source: &[u8], what: &str) {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

/// `source` fails the check with exactly one error, on `line`.
pub fn assert_one_error_at(platform: &Platform, source: &[u8], line: u64, what: &str) {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(line), "{what}: the error is on line {line}");
}

/// The 1-based line of `source` holding the first occurrence of `needle`.
pub fn line_containing(source: &str, needle: &str) -> u64 {
    let offset = source.find(needle).unwrap_or_else(|| panic!("`{needle}` stands in the source"));
    source[..offset].bytes().filter(|byte| *byte == b'\n').count() as u64 + 1
}

/// `scope main;`, the `std/meta` import and `body` after them.
pub fn with_meta(body: &str) -> String {
    format!("scope main;\n\nconst meta := scope \"std/meta\";\n\n{body}")
}

/// A function building the array `s32[4]` holding 1, 2, 3 and 4 through `meta.storage_literal`, R-280, the one way
/// P1b builds an array.
pub const NUMBERS: &str = "const numbers := fn() -> s32[4] {
    return meta.storage_literal(s32[4], .{ items = meta.storage_literal(meta.storage(s32, 4), .{ 1, 2, 3, 4 }) });
};

";

#[test]
fn r113_address_of_an_indexed_element_is_mut_only_through_mut() {
    let platform = platform_with_std(Seed(0));
    let taken = with_meta(&format!(
        "{NUMBERS}const read_first := fn(values: *s32[4]) -> *s32 {{
    return &values[0];
}};

const write_first := fn(values: *mut s32[4]) -> *mut s32 {{
    return &mut values[0];
}};

const write_slice := fn(values: Slice(*mut s32)) -> *mut s32 {{
    return &mut values[0];
}};

const main := fn() {{
    let mut values: s32[4] = numbers();
    let reading: *s32 = &values[1];
    let writing: *mut s32 = &mut values[2];
    *writing = 5;
    let first := read_first(&values);
    let written := write_first(&mut values);
    let through := write_slice(values[..]);
}};
"
    ));
    assert_checks(&platform, taken.as_bytes(), "`&` and `&mut` take an indexed element's pointer");
    let let_local = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let reading: *s32 = &values[1];
    let writing: *mut s32 = &mut values[2];
}};
"
    ));
    assert_one_error_at(
        &platform,
        let_local.as_bytes(),
        line_containing(&let_local, "&mut values[2]"),
        "`&mut` on an element of a `let` array",
    );
    let read_pointer = with_meta(
        "const write_first := fn(values: *s32[4]) -> *mut s32 {
    return &mut values[0];
};
",
    );
    assert_one_error_at(
        &platform,
        read_pointer.as_bytes(),
        line_containing(&read_pointer, "&mut values[0]"),
        "`&mut` on an element through a `*` pointer",
    );
    let read_slice = with_meta(
        "const write_first := fn(values: Slice(*s32)) -> *mut s32 {
    return &mut values[0];
};
",
    );
    assert_one_error_at(
        &platform,
        read_slice.as_bytes(),
        line_containing(&read_slice, "&mut values[0]"),
        "`&mut` on an element of a reading slice",
    );
}

#[test]
fn r277_array_and_slice_types_are_std_core_types() {
    let platform = platform_with_std(Seed(0));
    let types = with_meta(&format!(
        "{NUMBERS}const Reading := struct {{
    sensor: u32;
    value: s64;
}};

const sum := fn(values: Slice(*s32)) -> s32 {{
    let mut total: s32 = 0;
    for index in 0..values.count {{
        total = total + values[index];
    }}
    return total;
}};

const clear := fn(values: Slice(*mut s32)) {{
    for index in 0..values.count {{
        values[index] = 0;
    }}
}};

const last := fn(values: *s32[4]) -> s32 {{
    return values[3];
}};

const rows := fn(grid: *u8[3][4]) -> u8[4] {{
    return grid[2];
}};

const columns := fn(grid: *(u8[3])[4]) -> u8[3] {{
    return grid[3];
}};

const deepest := fn(cube: *u8[1][2][3][4]) -> u8 {{
    return cube[0][1][2][3];
}};

const named := fn(readings: Array(Reading, 2)) -> Reading[2] {{
    return readings;
}};

const main := fn() {{
    let mut values: s32[4] = numbers();
    let same: Array(s32, 4) = values;
    let count: u64 = values.count;
    let total := sum(values[..]);
    clear(values[..]);
    let ending := last(&values);
}};
"
    ));
    assert_checks(
        &platform,
        types.as_bytes(),
        "`T[N]`, `Array`, `Slice`, nesting and `.count` as language/core declares them",
    );
    let narrow_count = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let count: u32 = values.count;
}};
"
    ));
    assert_one_error_at(
        &platform,
        narrow_count.as_bytes(),
        line_containing(&narrow_count, "let count: u32"),
        "an array's `count` is its `u64` parameter",
    );
    let row_order = with_meta(
        "const rows := fn(grid: *u8[3][4]) -> u8[3] {
    return grid[2];
};
",
    );
    assert_one_error_at(
        &platform,
        row_order.as_bytes(),
        line_containing(&row_order, "return grid[2];"),
        "`u8[3][4]` is three rows of four",
    );
    let pointers = with_meta(&format!(
        "{NUMBERS}const last := fn(values: (*s32)[4]) -> s32 {{
    return values[3];
}};

const main := fn() {{
    let values: s32[4] = numbers();
    let ending := last(&values);
}};
"
    ));
    assert_one_error_at(
        &platform,
        pointers.as_bytes(),
        line_containing(&pointers, "last(&values)"),
        "`(*s32)[4]` is four pointers, not a pointer to four",
    );
    let fifth = with_meta(
        "const deepest := fn(cube: *u8[1][2][3][4][5]) -> u8 {
    return 0;
};
",
    );
    assert_one_error_at(
        &platform,
        fifth.as_bytes(),
        line_containing(&fifth, "u8[1][2][3][4][5]"),
        "a fifth index is an error",
    );
    let reading_slice = with_meta(
        "const clear := fn(values: Slice(*s32)) {
    values[0] = 0;
};
",
    );
    assert_one_error_at(
        &platform,
        reading_slice.as_bytes(),
        line_containing(&reading_slice, "values[0] = 0;"),
        "a `Slice(*T)` only reads",
    );
    let parameter_field = with_meta(
        "const Counted := struct(T: type, count: u64) {
    first: T;
    count: u64;
};
",
    );
    assert_one_error_at(
        &platform,
        parameter_field.as_bytes(),
        line_containing(&parameter_field, "    count: u64;"),
        "a field named like a type parameter",
    );
    let not_pointer = with_meta(
        "const sum := fn(values: Slice(s32)) -> s32 {
    return 0;
};
",
    );
    let line = line_containing(&not_pointer, "Slice(s32)");
    assert_one_error_at(&platform, not_pointer.as_bytes(), line, "`Slice(P)` requires `meta.kind(P) is .pointer`");
}

/// `T[_]` takes `N` from its literal, a list through `Array`'s `(.{ _ })` hook, R-280, so it checks from P5, where the
/// hooks land.
#[test]
fn r277_an_inferred_length_takes_its_count_from_the_literal() {
    let platform = platform_with_std(Seed(0));
    let inferred = with_meta(
        "const last := fn(values: *s32[4]) -> s32 {
    return values[3];
};

const main := fn() {
    let values: s32[_] = .{ 1, 2, 3, 4 };
    let count: u64 = values.count;
    let ending := last(&values);
};
",
    );
    assert_checks(&platform, inferred.as_bytes(), "`s32[_]` takes its count 4 from the literal and is an `s32[4]`");
    let other_count = with_meta(
        "const last := fn(values: *s32[3]) -> s32 {
    return values[2];
};

const main := fn() {
    let values: s32[_] = .{ 1, 2, 3, 4 };
    let ending := last(&values);
};
",
    );
    assert_one_error_at(
        &platform,
        other_count.as_bytes(),
        line_containing(&other_count, "last(&values)"),
        "`s32[_]` from a literal of four is no `s32[3]`",
    );
}

#[test]
fn r277_question_type_is_option_and_a_postfix_binds_tighter_than_a_prefix() {
    let platform = platform_with_std(Seed(0));
    let optional = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let maybe: ?s32[4] = .some(numbers());
    let same: Option(s32[4]) = maybe;
    let none: ?s32[4] = .none;
}};
"
    ));
    assert_checks(&platform, optional.as_bytes(), "`?s32[4]` is `Option(s32[4])`");
    let prefix_first = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let maybe: ?s32[4] = .some(numbers());
    let other: (?s32)[4] = maybe;
}};
"
    ));
    let line = line_containing(&prefix_first, "let other");
    assert_one_error_at(&platform, prefix_first.as_bytes(), line, "`?s32[4]` is an optional array, not `(?s32)[4]`");
}

/// The 8 bits of a `b1[8]`, every one `false`, built through `meta.storage_literal`, R-280.
const FLAGS: &str = "const flags_clear := fn() -> b1[8] {
    return meta.storage_literal(b1[8], .{ items = meta.storage_literal(meta.storage(b1, 8), .{ false, false, false, false, false, false, false, false }) });
};

";

#[test]
fn r277_a_bit_array_is_packed_read_and_written_by_value_with_no_slice() {
    let platform = platform_with_std(Seed(0));
    let packed = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let mut flags: b1[8] = flags_clear();
    flags[3] = true;
    let one: b1 = flags[3];
    let count: u64 = flags.count;
}};
"
    ));
    assert_checks(&platform, packed.as_bytes(), "`b1[8]` reads a `b1` by index and writes one through `(_[_] = _)`");
    let sliced = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let flags: b1[8] = flags_clear();
    let view := flags[..];
}};
"
    ));
    let line = line_containing(&sliced, "flags[..]");
    assert_one_error_at(&platform, sliced.as_bytes(), line, "`Array(b1, N)` has no `Slice`");
    let addressed = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let flags: b1[8] = flags_clear();
    let bit := &flags[3];
}};
"
    ));
    let line = line_containing(&addressed, "&flags[3]");
    assert_one_error_at(&platform, addressed.as_bytes(), line, "a bit of `b1[8]` is a value, never a place");
    let started = with_meta(&format!(
        "{FLAGS}const main := fn() {{
    let flags: b1[8] = flags_clear();
    let start := meta.storage_start(&flags.items);
}};
"
    ));
    let line = line_containing(&started, "meta.storage_start");
    assert_one_error_at(&platform, started.as_bytes(), line, "`meta.storage(b1, count)` has no `meta.storage_start`");
}

/// `source` fails the check with exactly one error, its span starting at `line` and `column` and its message naming
/// `cause`, so an error there for another reason fails.
fn assert_one_error_naming(platform: &Platform, source: &[u8], (line, column): (u64, u64), cause: &str, what: &str) {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!(
        (span["line"].as_u64(), span["column"].as_u64()),
        (Some(line), Some(column)),
        "{what}: the error starts at {line}:{column}: {diagnostics:?}"
    );
    let message = diagnostics[0]["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains(cause), "{what}: the message names {cause}: {message}");
}

#[test]
fn r059_for_walks_integer_ranges() {
    const RANGE_WALKS: &[u8] = br"scope main;

const total := fn(count: u32) -> u32 {
    let mut sum: u32 = 0;
    for index in 0..count {
        sum = sum + index;
    }
    for index in 0..=count {
        sum = sum + index;
    }
    let again: Range(u32) = (0..count).walk();
    for index in (0..count).walk() {
        sum = sum + index;
    }
    return sum;
};
";
    const RANGE_BINDING_IS_ITS_INTEGER: &[u8] = br"scope main;

const label := fn(count: u32) {
    for index in 0..count {
        let text: String = index;
    }
};
";
    const INCLUSIVE_BINDING_IS_ITS_INTEGER: &[u8] = br"scope main;

const label := fn(count: u32) {
    for index in 0..=count {
        let text: String = index;
    }
};
";
    const FLOAT_RANGE_DOES_NOT_WALK: &[u8] = br"scope main;

const sweep := fn(low: f64, high: f64) {
    for value in low..high {}
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, RANGE_WALKS, "`for` walks `0..count` and `0..=count`, and a range's walk is the range");
    assert_one_error_at(&platform, RANGE_BINDING_IS_ITS_INTEGER, 5, "a `u32` range binding used as a `String`");
    assert_one_error_at(&platform, INCLUSIVE_BINDING_IS_ITS_INTEGER, 5, "a `u32` `..=` binding used as a `String`");
    assert_one_error_naming(
        &platform,
        FLOAT_RANGE_DOES_NOT_WALK,
        (4, 5),
        "walk",
        "`for` over a `Range(f64)`, which walks no float, an error at the `for`",
    );
}

#[test]
fn r059_for_walks_a_type_attaching_walk() {
    const ATTACHED_WALK: &[u8] = br"scope main;

const Team := struct {
    size: u32;
};

const Team.walk := fn(team: *Team) -> Range(u32) {
    return 0..team.size;
};

const total := fn(count: u32) -> u32 {
    let mut sum: u32 = 0;
    let team: Team = .{ size = count };
    for member in team {
        sum = sum + member;
    }
    return sum;
};
";
    const WALK_MISSING: &[u8] = br"scope main;

const Team := struct {
    size: u32;
};

const total := fn(team: Team) -> u32 {
    for member in team {}
    return team.size;
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, ATTACHED_WALK, "`for` walks a `Team` through the `walk` it attaches");
    assert_one_error_naming(
        &platform,
        WALK_MISSING,
        (8, 5),
        "walk",
        "`for` over a type that attaches no `walk`, an error at the `for`",
    );
}

#[test]
fn r059_for_walks_a_character_range() {
    const CHARACTER_RANGE_WALKS: &[u8] = br"scope main;

const last := fn() -> char {
    let mut found: char = 'a';
    for letter in 'a'..='z' {
        found = letter;
    }
    return found;
};
";
    const CHARACTER_BINDING_IS_ITS_CHAR: &[u8] = br"scope main;

const label := fn() {
    for letter in 'a'..='z' {
        let code: u32 = letter;
    }
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, CHARACTER_RANGE_WALKS, "`for` walks the `RangeInclusive(char)` of `'a'..='z'`");
    assert_one_error_at(&platform, CHARACTER_BINDING_IS_ITS_CHAR, 5, "a `char` range binding used as a `u32`");
}

#[test]
fn r059_for_walks_a_slice_yielding_element_pointers() {
    const SLICE_WALKS: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const total := fn(readings: Slice(*Reading)) -> s64 {
    let mut sum: s64 = 0;
    for reading in readings {
        let pointer: *Reading = reading;
        sum = sum + pointer.value;
    }
    return sum;
};

const clear := fn(readings: Slice(*mut Reading)) {
    for reading in readings {
        let pointer: *mut Reading = reading;
        pointer.value = 0;
    }
};
";
    const SLICE_BINDING_IS_ITS_ELEMENT: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const label := fn(readings: Slice(*Reading)) {
    for reading in readings {
        let text: String = reading.value;
    }
};
";
    const SLICE_READ_ONLY: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const clear := fn(readings: Slice(*Reading)) {
    for reading in readings {
        reading.value = 0;
    }
};
";
    const SLICE_BINDING_IS_NOT_MUT: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const label := fn(readings: Slice(*Reading)) {
    for reading in readings {
        let copy: *mut Reading = reading;
    }
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, SLICE_WALKS, "`for` walks a `Slice(*Reading)` and writes through a `Slice(*mut Reading)`");
    assert_one_error_at(
        &platform,
        SLICE_BINDING_IS_ITS_ELEMENT,
        10,
        "a `*Reading` binding's `s64` field as a `String`",
    );
    assert_one_error_naming(
        &platform,
        SLICE_READ_ONLY,
        (10, 9),
        "`reading`",
        "a write through a `Slice(*Reading)` binding names the binding",
    );
    assert_one_error_naming(
        &platform,
        SLICE_BINDING_IS_NOT_MUT,
        (10, 34),
        "`*mut Reading`",
        "a `*Reading` binding taken as a `*mut Reading` names the type it needs",
    );
}

#[test]
fn r185_attached_function_is_called_through_its_receiver() {
    const ATTACHED_CALLS: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Reading.doubled := fn(reading: *Reading) -> s64 {
    return reading.value + reading.value;
};

const Reading.sum := fn(reading: Reading) -> s64 {
    return reading.value;
};

const scaled := fn(reading: *Reading, factor: s64) -> s64 {
    return reading.value * factor;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() -> s64 {
    let reading: Reading = .{ sensor = 1, value = 2 };
    let pointers := reading.doubled() + Reading.doubled(&reading) + scaled(&reading, 3);
    let values := reading.sum() + Reading.sum(reading) + sample().sum();
    return pointers + values;
};
";
    const FREE_STAYS_FREE: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const scaled := fn(reading: *Reading, factor: s64) -> s64 {
    return reading.value * factor;
};

const total := fn() -> s64 {
    let reading: Reading = .{ sensor = 1, value = 2 };
    return reading.scaled(3);
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(
        &platform,
        ATTACHED_CALLS,
        "`*Reading` and by-value `Reading` receivers, called on a value, on the type and on a call",
    );
    assert_one_error_at(
        &platform,
        FREE_STAYS_FREE,
        14,
        "a free function called as an attachment of its first parameter",
    );
}

#[test]
fn r185_batch_attaches_to_slice_and_a_slice_call_finds_only_slice() {
    const BATCH_ATTACHMENT: &[u8] = br"scope main;

const Entity := struct {
    health: u32;
};

const Slice.damage := fn(entities: Slice(*mut Entity), amount: u32) {
    for entity in entities {
        entity.health = entity.health - amount;
    }
};

const strike := fn(entities: Slice(*mut Entity)) {
    entities.damage(1);
    Slice.damage(entities, 2);
};
";
    const SLICE_CALL_ON_ELEMENT_ATTACHMENT: &[u8] = br"scope main;

const Entity := struct {
    health: u32;
};

const Entity.doubled := fn(entity: *Entity) -> u32 {
    return entity.health + entity.health;
};

const total := fn(entities: Slice(*Entity)) -> u32 {
    return entities.doubled();
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, BATCH_ATTACHMENT, "`entities.damage(1)` and `Slice.damage(entities, 2)` call the batch");
    assert_one_error_at(
        &platform,
        SLICE_CALL_ON_ELEMENT_ATTACHMENT,
        12,
        "`entities.doubled()` on a `Slice(*Entity)` where only `Entity` attaches `doubled`",
    );
}

#[test]
fn r185_mut_receiver_takes_mut_only_from_a_mut_place() {
    const MUT_RECEIVER: &[u8] = br"scope main;

const Counter := struct {
    count: u32;
};

const Counter.bump := fn(counter: *mut Counter) {
    counter.count = counter.count + 1;
};

const twice := fn(counter: *mut Counter) {
    counter.bump();
    counter.bump();
};

const bumped := fn() -> u32 {
    let mut counter: Counter = .{ count = 0 };
    counter.bump();
    Counter.bump(&mut counter);
    twice(&mut counter);
    return counter.count;
};
";
    const MUT_RECEIVER_ON_LET: &[u8] = br"scope main;

const Counter := struct {
    count: u32;
};

const Counter.bump := fn(counter: *mut Counter) {
    counter.count = counter.count + 1;
};

const bumped := fn() -> u32 {
    let counter: Counter = .{ count = 0 };
    counter.bump();
    return counter.count;
};
";
    const MUT_RECEIVER_ON_READ_POINTER: &[u8] = br"scope main;

const Counter := struct {
    count: u32;
};

const Counter.bump := fn(counter: *mut Counter) {
    counter.count = counter.count + 1;
};

const peek := fn(counter: *Counter) -> u32 {
    counter.bump();
    return counter.count;
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, MUT_RECEIVER, "a `*mut` receiver from a `let mut` local and from a `*mut` parameter");
    assert_one_error_naming(
        &platform,
        MUT_RECEIVER_ON_LET,
        (13, 5),
        "`counter` must be `let mut`",
        "a `*mut` receiver from a `let` local names the local",
    );
    assert_one_error_naming(
        &platform,
        MUT_RECEIVER_ON_READ_POINTER,
        (12, 5),
        "`counter`",
        "a `*mut` receiver from a `*Counter` names the pointer",
    );
}

#[test]
fn r185_constructor_attachment_serves_every_type_it_builds() {
    const CONSTRUCTOR_ATTACHMENT: &[u8] = br"scope main;

const Pair := struct(T: type) {
    first: T;
    second: T;
};

const Pair.swap := fn(pair: *mut Pair($T)) {
    let first := pair.first;
    pair.first = pair.second;
    pair.second = first;
};

const swapped := fn() -> u64 {
    let mut numbers: Pair(u32) = .{ first = 1, second = 2 };
    numbers.swap();
    let mut sizes: Pair(u64) = .{ first = 3, second = 4 };
    sizes.swap();
    return sizes.first;
};
";
    const CONSTRUCTOR_ATTACHMENT_ELSEWHERE: &[u8] = br"scope main;

const Pair := struct(T: type) {
    first: T;
    second: T;
};

const Boxed := struct(T: type) {
    value: T;
};

const Pair.swap := fn(pair: *mut Pair($T)) {
    let first := pair.first;
    pair.first = pair.second;
    pair.second = first;
};

const swapped := fn() -> u32 {
    let mut boxed: Boxed(u32) = .{ value = 1 };
    boxed.swap();
    return boxed.value;
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, CONSTRUCTOR_ATTACHMENT, "`Pair.swap` serves `Pair(u32)` and `Pair(u64)`");
    assert_one_error_at(&platform, CONSTRUCTOR_ATTACHMENT_ELSEWHERE, 20, "`Pair.swap` called on a `Boxed(u32)`");
}

#[test]
fn r185_receiver_not_a_place_is_a_temporary() {
    const TEMPORARY_RECEIVER: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Reading.doubled := fn(reading: *Reading) -> s64 {
    return reading.value + reading.value;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() -> s64 {
    return sample().doubled();
};
";
    const ADDRESS_OF_A_VALUE: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() -> s64 {
    let pointer := &sample();
    return pointer.value;
};
";
    const MUT_RECEIVER_ON_A_VALUE: &[u8] = br"scope main;

const Reading := struct {
    sensor: u32;
    value: s64;
};

const Reading.reset := fn(reading: *mut Reading) {
    reading.value = 0;
};

const sample := fn() -> Reading {
    return .{ sensor = 1, value = 2 };
};

const total := fn() {
    sample().reset();
};
";
    let platform = platform_with_std(Seed(0));
    assert_checks(&platform, TEMPORARY_RECEIVER, "`sample().doubled()` passes a temporary to a `*Reading` receiver");
    assert_one_error_at(&platform, ADDRESS_OF_A_VALUE, 13, "`&` written by hand over a call's value");
    assert_one_error_at(&platform, MUT_RECEIVER_ON_A_VALUE, 17, "a `*mut` receiver from a call's value");
}

/// The error diagnostics of `nya check` over `source`, after its exit code; warnings are left out.
fn errors_of(platform: &Platform, source: &[u8]) -> (u8, Vec<serde_json::Value>) {
    let (_, code, diagnostics) = check_run(platform, source);
    (code, diagnostics.into_iter().filter(|diagnostic| diagnostic["severity"] == "error").collect())
}

/// Asserts `source` checks to exactly one error, on `line`; returns it.
fn one_error_on(platform: &Platform, source: &[u8], line: u64, case: &str) -> serde_json::Value {
    let (code, mut errors) = errors_of(platform, source);
    assert_eq!((code, errors.len()), (1, 1), "{case} is one error: {errors:?}");
    assert_eq!(errors[0]["spans"][0]["line"].as_u64(), Some(line), "{case}: the error is on line {line}");
    errors.remove(0)
}

#[test]
fn r056_return_break_and_continue_in_a_deferred_statement_are_errors() {
    let platform = platform_with_std(Seed(0));
    let cases: [(&str, &[u8], u64); 3] = [
        ("`return` in a defer", b"scope main;\n\nconst leave := fn() {\n    defer return;\n};\n", 4),
        (
            "`break` in a defer",
            b"scope main;\n\nconst leave := fn() {\n    let count: u64 = 2;\n    for index in 0..count {\n        defer break;\n    }\n};\n",
            6,
        ),
        (
            "`continue` in a defer",
            b"scope main;\n\nconst leave := fn() {\n    let count: u64 = 2;\n    for index in 0..count {\n        defer continue;\n    }\n};\n",
            6,
        ),
    ];
    for (case, source, line) in cases {
        one_error_on(&platform, source, line, case);
    }
}

#[test]
fn r056_error_and_success_defers_need_a_fallible_return() {
    let platform = platform_with_std(Seed(0));
    for kind in ["error", "success"] {
        let source = format!(
            "scope main;\n\nconst count := fn() -> u64 {{\n    let mut value: u64 = 1;\n    defer(.{kind}) value = 2;\n    return value;\n}};\n"
        );
        one_error_on(&platform, source.as_bytes(), 5, &format!("`defer(.{kind})` returning a `u64`"));
    }
    let fallible = b"scope main;\n\nconst Outcome := struct {\n    failed: b8;\n};\n\nconst Outcome.is_failure := fn(outcome: *Outcome) -> b8 {\n    return outcome.failed;\n};\n\nconst attempt := fn(value: *mut u64) -> Outcome {\n    defer(.error) *value = 0;\n    defer(.success) *value = 1;\n    return .{ failed = true };\n};\n";
    let (code, errors) = errors_of(&platform, fallible);
    assert_eq!((code, errors.len()), (0, 0), "a return type with `is_failure` takes both: {errors:?}");
}

/// A form whose leading word is `tail`, declared on line 3 after `scope main;` and a blank line.
const TAIL_FORM: &str =
    "scope main;\n\nconst (tail _ twice) := fn(value: u64) -> u64 {\n    return value + value;\n};\n";

/// A use of `TAIL_FORM`'s form.
const TAIL_FORM_USE: &str = "\nconst doubled := fn() -> u64 {\n    let value := tail 3 twice;\n    return value;\n};\n";

#[test]
fn r390_tail_is_reserved_as_if_is() {
    let platform = platform_with_std(Seed(0));
    one_error_on(&platform, TAIL_FORM.as_bytes(), 3, "a form opening at `tail` without `@override_syntax`");
    let overridden =
        format!("{}{TAIL_FORM_USE}", TAIL_FORM.replacen("scope main;\n", "scope main;\n@override_syntax\n", 1));
    let (code, errors) = errors_of(&platform, overridden.as_bytes());
    assert_eq!((code, errors.len()), (0, 0), "`@override_syntax` after the scope line frees `tail`: {errors:?}");
}

const GOLDEN_DIRECTORY: &str = "tests/diagnostics";

/// Each `tail` R-390 refuses at P3: the case, the reason of R-390's list it breaks, the program and the line of its
/// `tail`.
const REFUSED_TAILS: &[(&str, &str, &[u8], u64)] = &[
    ("an operand that is not a call", "call", b"scope main;\n\nconst next := fn(count: u64) -> u64 {\n    return tail count + 1;\n};\n", 4),
    (
        "a `@c_import` callee",
        "convention",
        b"scope main;\n\n@c_import const labs: fn(value: s64) -> s64;\n\nconst magnitude := fn(value: s64) -> s64 {\n    return tail labs(value);\n};\n",
        6,
    ),
    (
        "a `defer` live at the return",
        "cleanup",
        b"scope main;\n\nconst record := fn(digits: *mut u64) {\n    *digits = *digits + 1;\n};\n\nconst countdown := fn(count: u64, digits: *mut u64) -> u64 {\n    defer record(digits);\n    if count == 0 {\n        return 0;\n    }\n    return tail countdown(count - 1, digits);\n};\n",
        12,
    ),
    (
        "a callee of other parameter types",
        "signature",
        b"scope main;\n\nconst widen := fn(count: u32) -> u64 {\n    return u64.(count);\n};\n\nconst forward := fn(count: u32, extra: u32) -> u64 {\n    return tail widen(count);\n};\n",
        8,
    ),
    (
        "a callee of another return type",
        "signature",
        b"scope main;\n\nconst same := fn(count: u32) -> u32 {\n    return count;\n};\n\nconst widened := fn(count: u32) -> u64 {\n    return tail same(count);\n};\n",
        8,
    ),
    (
        "`&` of a local",
        "frame",
        b"scope main;\n\nconst read := fn(place: *u64) -> u64 {\n    return *place;\n};\n\nconst reread := fn(place: *u64) -> u64 {\n    let local: u64 = *place;\n    return tail read(&local);\n};\n",
        9,
    ),
    (
        "`&mut` of a local",
        "frame",
        b"scope main;\n\nconst bump := fn(count: *mut u64) -> u64 {\n    *count += 1;\n    return *count;\n};\n\nconst bump_copy := fn(count: *mut u64) -> u64 {\n    let mut local: u64 = *count;\n    return tail bump(&mut local);\n};\n",
        10,
    ),
    (
        "a slice of a local",
        "frame",
        b"scope main;\n\nconst first := fn(values: Slice(*u64)) -> u64 {\n    return 0;\n};\n\nconst first_of_copy := fn(values: Slice(*u64)) -> u64 {\n    let local: u64[2] = .{ 1, 2 };\n    return tail first(local[..]);\n};\n",
        9,
    ),
    (
        "a local passed as a `*T` receiver",
        "frame",
        b"scope main;\n\nconst Counter := struct {\n    count: u64;\n};\n\nconst Counter.value := fn(counter: *Counter) -> u64 {\n    return counter.count;\n};\n\nconst Counter.copied_value := fn(counter: *Counter) -> u64 {\n    let local: Counter = *counter;\n    return tail local.value();\n};\n",
        13,
    ),
    (
        "`&` of a parameter",
        "frame",
        b"scope main;\n\nconst read := fn(place: *u64, value: u64) -> u64 {\n    return *place + value;\n};\n\nconst read_value := fn(place: *u64, value: u64) -> u64 {\n    return tail read(&value, value);\n};\n",
        8,
    ),
    (
        "a slice of a parameter",
        "frame",
        b"scope main;\n\nconst first := fn(values: u64[2], view: Slice(*u64)) -> u64 {\n    return values[0] + view[0];\n};\n\nconst first_of_own := fn(values: u64[2], view: Slice(*u64)) -> u64 {\n    return tail first(values, values[..]);\n};\n",
        8,
    ),
    (
        "a local passed as a `*T` operand",
        "frame",
        b"scope main;\n\nconst Counter := struct {\n    count: u64;\n};\n\nconst Counter.(-_) := fn(counter: *Counter) -> u64 {\n    return counter.count;\n};\n\nconst Counter.negated_copy := fn(counter: *Counter) -> u64 {\n    let local: Counter = *counter;\n    return tail -local;\n};\n",
        13,
    ),
    (
        "`tail` that is not a `return` operand",
        "position",
        b"scope main;\n\nconst countdown := fn(count: u64) -> u64 {\n    if count == 0 {\n        return 0;\n    }\n    let next := tail countdown(count - 1);\n    return next;\n};\n",
        7,
    ),
];

#[test]
fn r390_refused_tail_gives_its_golden_error() {
    let platform = platform_with_std(Seed(0));
    let files = RealFileSystem::new();
    let mut codes: Vec<(&str, &str, String)> = Vec::new();
    for (case, reason, source, line) in REFUSED_TAILS {
        let error = one_error_on(&platform, source, *line, case);
        let code = error["code"].as_str().expect("the error has a code").to_owned();
        for extension in ["nl", "expected"] {
            let golden = Path::new(GOLDEN_DIRECTORY).join(format!("{code}.{extension}"));
            assert!(files.exists(&golden), "{case}: `{code}` has its golden {}", golden.display());
        }
        codes.push((case, reason, code));
    }
    // The error names its reason: two cases breaking different rules never share a code.
    for (index, (case, reason, code)) in codes.iter().enumerate() {
        for (other_case, other_reason, other_code) in &codes[index + 1..] {
            if reason != other_reason {
                assert_ne!(code, other_code, "{case} and {other_case} break different rules of R-390");
            }
        }
    }
    let accepted = b"scope main;\n\nconst countdown := fn(count: u64, steps: u64) -> u64 {\n    if count == 0 {\n        return steps;\n    }\n    return tail countdown(count - 1, steps + 1);\n};\n";
    let (code, errors) = errors_of(&platform, accepted);
    assert_eq!((code, errors.len()), (0, 0), "a `tail` meeting every rule checks: {errors:?}");
}

/// `countdown` with its recursive call wrapped in `meta.tail_call` as `WRAPPED_CALL` places it, R-267, R-390.
const PRIMITIVE_SOURCE: &str = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst record := fn(digits: *mut u64) {\n    *digits = *digits + 1;\n};\n\nconst countdown := fn(count: u64, digits: *mut u64) -> u64 {\n    if count == 0 {\n        return 0;\n    }\nBODY};\n";

/// Where `PRIMITIVE_SOURCE`'s body goes; its first line is line 13.
const PRIMITIVE_BODY: &str = "BODY";

#[test]
fn r390_tail_is_a_std_core_template_over_meta_tail_call() {
    let platform = platform_with_std(Seed(0));
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    let core = String::from_utf8(core).expect("language/core.nl is UTF-8");
    assert!(core.contains("const (tail _) := "), "language/core declares the template `(tail _)`, R-268");
    let program = |body: &str| PRIMITIVE_SOURCE.replace(PRIMITIVE_BODY, body);
    let accepted = program("    return meta.tail_call(countdown(count - 1, digits));\n");
    let (code, errors) = errors_of(&platform, accepted.as_bytes());
    assert_eq!((code, errors.len()), (0, 0), "`meta.tail_call` as a `return` operand checks: {errors:?}");
    // Each refusal of the primitive has the code of the same refusal written with `tail`.
    // Each case: its body, `X` standing for the call, and the line of the call.
    let refusals = [
        ("not a `return` operand", "    let next := X;\n    return next;\n", 13),
        ("a `defer` live at the return", "    defer record(digits);\n    return X;\n", 14),
    ];
    for (case, body, line) in refusals {
        let primitive = program(&body.replace('X', "meta.tail_call(countdown(count - 1, digits))"));
        let template = program(&body.replace('X', "tail countdown(count - 1, digits)"));
        let primitive_error = one_error_on(&platform, primitive.as_bytes(), line, case);
        let template_error = one_error_on(&platform, template.as_bytes(), line, case);
        assert_eq!(primitive_error["code"], template_error["code"], "{case}: `tail` is `meta.tail_call` underneath");
    }
}

/// The line of `source` that starts with `prefix` after its indentation.
fn line_starting_with<'a>(source: &'a str, prefix: &str) -> &'a str {
    source.lines().find(|line| line.trim_start().starts_with(prefix)).unwrap_or_else(|| panic!("a line {prefix:?}"))
}

/// Checks `source` and requires exactly one error, its primary span on the line holding `marker`; returns its message.
pub fn one_error_at(platform: &Platform, source: &str, marker: &str) -> String {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`{marker}` is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "`{marker}`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(source, marker)),
        "the error is at `{marker}`"
    );
    diagnostics[0]["message"].as_str().unwrap_or_default().to_owned()
}

/// Checks `source` and requires no diagnostic at all.
pub fn no_diagnostic(platform: &Platform, source: &str, what: &str) {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

const INTEGERS_128_VALID: &str = "scope main;

const ordered := fn(low: u64, high: u128, signed: s128, small: u32) -> b8 {
    let sum: u128 = high + low;
    let wide: s128 = low;
    let product := signed * small - wide;
    return sum >= high and product < wide;
};
";

const INTEGERS_128_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst mixed := fn(high: u128, signed: s128) -> b8 {\n    return high < signed;\n};\n",
        "return high < signed;",
    ),
    (
        "scope main;\n\nconst narrowed := fn(high: u128) -> u64 {\n    let narrow: u64 = high;\n    return narrow;\n};\n",
        "let narrow: u64 = high;",
    ),
    (
        "scope main;\n\nconst crossed := fn(signed: s128) -> u128 {\n    let unsigned: u128 = signed;\n    return unsigned;\n};\n",
        "let unsigned: u128 = signed;",
    ),
    (
        "scope main;\n\nconst counted := fn(high: u128) -> b8 {\n    let flag: b8 = high;\n    return flag;\n};\n",
        "let flag: b8 = high;",
    ),
];

const B8_VECTORS_VALID: &str = "scope main;

const math := scope \"std/math\";

const compared := fn(bytes: u8x64, others: u8x64, lanes: f32x4, more: f32x4, pair: u64x2) -> b8 {
    let narrow: b8x64 = math.lanes_less(bytes, others);
    let wide: b8x4 = math.lanes_less(lanes, more);
    let two: b8x2 = math.lanes_less(pair, pair);
    let same := narrow == math.lanes_less(others, bytes);
    let different := wide != math.lanes_less(more, lanes);
    return (math.all(narrow) and math.any(wide)) or (same and different and math.any(two));
};
";

/// Each source makes `masks` by a lane-wise comparison, then does one thing a `b8` vector does not have.
const B8_VECTORS_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst summed := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.all(masks + masks);\n};\n",
        "return math.all(masks + masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst ordered := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return masks < masks;\n};\n",
        "return masks < masks;",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst masked := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.any(masks & masks);\n};\n",
        "return math.any(masks & masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst joined := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return masks and masks;\n};\n",
        "return masks and masks;",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst negated := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.all(not masks);\n};\n",
        "return math.all(not masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst merged := fn(lanes: u32x4) -> b8 {\n    let masks := math.lanes_less(lanes, lanes);\n    return math.any(masks | masks);\n};\n",
        "return math.any(masks | masks);",
    ),
    (
        "scope main;\n\nconst math := scope \"std/math\";\n\nconst written := fn() -> b8 {\n    let made: b8x4 = .{ true, false, true, true };\n    return math.all(made);\n};\n",
        "let made: b8x4 = .{ true, false, true, true };",
    ),
];

#[test]
fn r030_128_bit_integers_and_b8_vectors_check() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, INTEGERS_128_VALID, "u128 and s128 join and widen as the narrower integers do");
    for (source, marker) in INTEGERS_128_INVALID {
        one_error_at(&platform, source, marker);
    }
    no_diagnostic(&platform, B8_VECTORS_VALID, "b8x2 to b8x64 come from lane-wise comparisons, read by all and any");
    for (source, marker) in B8_VECTORS_INVALID {
        one_error_at(&platform, source, marker);
    }
}

const FLOATS_VALID: &str = "scope main;

const scaled := fn(count: u16, offset: s16, small: u32, signed: s32, ratio: f32, precise: f64) -> f64 {
    let product := count * ratio;
    let shifted := offset + ratio;
    let wide: f64 = product - shifted;
    let counted: f64 = small;
    let signed_wide: f64 = signed;
    return wide * precise + counted - signed_wide;
};
";

const FLOATS_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst mixed := fn(small: u32, ratio: f32) -> f32 {\n    return small * ratio;\n};\n",
        "return small * ratio;",
    ),
    (
        "scope main;\n\nconst narrowed := fn(precise: f64) -> f32 {\n    let narrow: f32 = precise;\n    return narrow;\n};\n",
        "let narrow: f32 = precise;",
    ),
    (
        "scope main;\n\nconst rounded := fn(count: u64) -> f64 {\n    let big: f64 = count;\n    return big;\n};\n",
        "let big: f64 = count;",
    ),
    (
        "scope main;\n\nconst rounded := fn(count: s32) -> f32 {\n    let big: f32 = count;\n    return big;\n};\n",
        "let big: f32 = count;",
    ),
    (
        "scope main;\n\nconst tested := fn(ratio: f32) -> b8 {\n    let flag: b8 = ratio;\n    return flag;\n};\n",
        "let flag: b8 = ratio;",
    ),
];

#[test]
fn r043_floats_widen_only_where_every_value_converts() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, FLOATS_VALID, "8 and 16 bit integers widen to f32, up to 32 bit to f64, f32 to f64");
    for (source, marker) in FLOATS_INVALID {
        one_error_at(&platform, source, marker);
    }
}

const VECTORS_VALID: &str = "scope main;

const math := scope \"std/math\";

const unsigned_lanes := fn(a: u32x4, b: u32x4) -> u32x4 {
    let quotient := a / b;
    let remainder := a % b;
    let mixed := (a & b) | (a ^ ~b);
    let wrapped := a +% b -% b *% b;
    return quotient + remainder + mixed + wrapped + 2 * a + a * 2;
};

const signed_lanes := fn(a: s32x4, b: s32x4, wide: f64x8, bytes: u8x64, words: s16x32, floats: f32x16) -> b8 {
    let sum := a * b - a + -b;
    let quotient := math.div_truncate(a, b);
    let halves := wide / wide * 0.5;
    return sum == quotient and halves == wide and bytes == bytes and words != words and floats == floats;
};

const swizzled := fn(position: f32x4, target: f32x2) -> f32x4 {
    let mut moved := position;
    moved.xy = target;
    moved.w += 1;
    moved[2] = position.x;
    let byte_index: u8 = 1;
    let signed_index: s32 = 2;
    moved[byte_index] += moved[signed_index];
    let reversed: f32x4 = moved.wzyx;
    let spread: f32x3 = position.xxx;
    return .{ reversed.xy + spread.yz, target };
};

const matrices := fn(m: f32x4x4, n: f32x4x4, v: f32x4, k: f32) -> f32x4 {
    let product := m * n + m - n;
    let scaled := product * k;
    let column: f32x4 = scaled[1];
    let entry: f32 = scaled[1][2];
    let row := v * m;
    return m * v + row + column * entry;
};

const compared := fn(m: f64x3x3, n: f64x3x3) -> b8 {
    let built: f32x2x2 = .{ .{ 1, 2 }, .{ 3, 4 } };
    let flat: f32x2x2 = .{ 1, 2, 3, 4 };
    return (m == n or m != n) and built == flat;
};
";

/// Each source does one thing R-045 leaves a vector or matrix without.
const VECTORS_INVALID: &[(&str, &str)] = &[
    ("scope main;\n\nconst divided := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a / b;\n};\n", "return a / b;"),
    ("scope main;\n\nconst remainder := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a % b;\n};\n", "return a % b;"),
    ("scope main;\n\nconst masked := fn(f: f32x4) -> f32x4 {\n    return f & f;\n};\n", "return f & f;"),
    ("scope main;\n\nconst masked := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a & b;\n};\n", "return a & b;"),
    ("scope main;\n\nconst merged := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a | b;\n};\n", "return a | b;"),
    ("scope main;\n\nconst toggled := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a ^ b;\n};\n", "return a ^ b;"),
    ("scope main;\n\nconst inverted := fn(a: s32x4) -> s32x4 {\n    return ~a;\n};\n", "return ~a;"),
    ("scope main;\n\nconst remainder := fn(f: f32x4) -> f32x4 {\n    return f % f;\n};\n", "return f % f;"),
    (
        "scope main;\n\nconst widened := fn(narrow: u16x4, wide: u32x4) -> u32x4 {\n    return narrow + wide;\n};\n",
        "return narrow + wide;",
    ),
    (
        "scope main;\n\nconst counted := fn(pair: f32x2, triple: f32x3) -> f32x3 {\n    return pair * triple;\n};\n",
        "return pair * triple;",
    ),
    (
        "scope main;\n\nconst repeated := fn(position: f32x4, target: f32x2) -> f32x4 {\n    let mut moved := position;\n    moved.xx = target;\n    return moved;\n};\n",
        "moved.xx = target;",
    ),
    (
        "scope main;\n\nconst addressed := fn(position: f32x4) -> b8 {\n    let pointer := &position.x;\n    return position.x == position.y;\n};\n",
        "let pointer := &position.x;",
    ),
    (
        "scope main;\n\nconst indexed := fn(position: f32x4) -> b8 {\n    let pointer := &position[1];\n    return position.x == position.y;\n};\n",
        "let pointer := &position[1];",
    ),
    (
        "scope main;\n\nconst columned := fn(m: f32x2x2) -> b8 {\n    let pointer := &m[1];\n    return m == m;\n};\n",
        "let pointer := &m[1];",
    ),
    (
        "scope main;\n\nconst colored := fn(position: f32x4) -> f32x3 {\n    let color: f32x3 = position.rgb;\n    return color;\n};\n",
        "let color: f32x3 = position.rgb;",
    ),
    (
        "scope main;\n\nconst textured := fn(position: f32x4) -> f32x2 {\n    let texture: f32x2 = position.st;\n    return texture;\n};\n",
        "let texture: f32x2 = position.st;",
    ),
    (
        "scope main;\n\nconst five := fn(position: f32x4) -> f32x4 {\n    let spread := position.xyzwx;\n    return spread;\n};\n",
        "let spread := position.xyzwx;",
    ),
    (
        "scope main;\n\nconst too_wide := fn(lanes: u8x128) -> b8 {\n    return lanes == lanes;\n};\n",
        "const too_wide := fn(lanes: u8x128) -> b8 {",
    ),
    (
        "scope main;\n\nconst single := fn(lane: u32x1) -> b8 {\n    return lane == lane;\n};\n",
        "const single := fn(lane: u32x1) -> b8 {",
    ),
    (
        "scope main;\n\nconst integral := fn(m: u32x4x4) -> b8 {\n    return m == m;\n};\n",
        "const integral := fn(m: u32x4x4) -> b8 {",
    ),
    (
        "scope main;\n\nconst oblong := fn(m: f32x2x3) -> b8 {\n    return m == m;\n};\n",
        "const oblong := fn(m: f32x2x3) -> b8 {",
    ),
    (
        "scope main;\n\nconst divided := fn(m: f32x4x4, n: f32x4x4) -> f32x4x4 {\n    return m / n;\n};\n",
        "return m / n;",
    ),
    ("scope main;\n\nconst ordered := fn(m: f32x4x4, n: f32x4x4) -> b8 {\n    return m < n;\n};\n", "return m < n;"),
];

#[test]
fn r045_vector_and_matrix_operators_follow_the_lane_type() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, VECTORS_VALID, "R-045's operators, swizzles, lane places, literals and matrices check");
    let message = one_error_at(&platform, VECTORS_INVALID[0].0, VECTORS_INVALID[0].1);
    assert!(message.contains("math.div_truncate"), "a signed vector `/` names math.div_truncate: {message}");
    for (source, marker) in &VECTORS_INVALID[1..] {
        one_error_at(&platform, source, marker);
    }
}

/// Vector shifts, which land with the shifts at P5, R-116, R-045: an unsigned vector shifts by an unsigned vector of
/// its lane count or by any unsigned scalar, and keeps its own type.
const VECTOR_SHIFTS_VALID: &str = "scope main;

const shifted := fn(a: u32x4, b: u32x4, count: u8) -> u32x4 {
    let by_lanes := a << b;
    return by_lanes >> count;
};
";

/// Each source shifts a vector where R-045 leaves it without one: a signed lane type, a float lane type and a count of
/// another lane count.
const VECTOR_SHIFTS_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst shifted := fn(a: s32x4, counts: u32x4) -> s32x4 {\n    return a << counts;\n};\n",
        "return a << counts;",
    ),
    (
        "scope main;\n\nconst shifted := fn(f: f32x4, counts: u32x4) -> f32x4 {\n    return f << counts;\n};\n",
        "return f << counts;",
    ),
    (
        "scope main;\n\nconst shifted := fn(a: u32x4, counts: u32x2) -> u32x4 {\n    return a << counts;\n};\n",
        "return a << counts;",
    ),
];

#[test]
fn r045_vector_shifts_follow_the_lane_type() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, VECTOR_SHIFTS_VALID, "an unsigned vector shifts by a vector or a scalar count");
    for (source, marker) in VECTOR_SHIFTS_INVALID {
        one_error_at(&platform, source, marker);
    }
}

const PLAIN_VALID: &str = "scope main;

const meta := scope \"std/meta\";

const Holder := struct {
    lanes: f32x3;
};

const viewed := fn(holder: Holder, matrix: f32x3x3, wide: f64x3x3) -> u64 {
    let held := holder;
    let columns := matrix;
    let wide_columns := wide;
    let held_bytes := meta.bytes(&held);
    let column_bytes := meta.bytes(&columns);
    let wide_bytes := meta.bytes(&wide_columns);
    return held_bytes.count + column_bytes.count + wide_bytes.count;
};
";

/// A struct with a `b8` field beside its vector is not `Plain`, R-331, so its bytes cannot be viewed.
const PLAIN_INVALID: &str = "scope main;

const meta := scope \"std/meta\";

const Flagged := struct {
    lanes: f32x3;
    flag: b8;
};

const viewed := fn(flagged: Flagged) -> u64 {
    let held := flagged;
    let bytes := meta.bytes(&held);
    return bytes.count;
};
";

#[test]
fn r045_a_struct_holding_a_three_lane_vector_and_a_matrix_are_plain() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, PLAIN_VALID, "a struct holding an f32x3, an f32x3x3 and an f64x3x3 are Plain");
    one_error_at(&platform, PLAIN_INVALID, "let bytes := meta.bytes(&held);");
}

const HALVES_VALID: &str = "scope main;

const convert := scope \"std/convert\";

const halves := fn(value: f32) -> f32 {
    let half: f16 = convert.round_nearest(f16, value);
    let back: f32 = convert.exact(f32, half);
    return back;
};

const repacked := fn(packed: f16x4) -> f16x4 {
    let copy: f16x4 = packed;
    return copy;
};
";

const HALVES_INVALID: &[(&str, &str)] = &[
    ("scope main;\n\nconst summed := fn(half: f16) -> f16 {\n    return half + half;\n};\n", "return half + half;"),
    ("scope main;\n\nconst negated := fn(half: f16) -> f16 {\n    return -half;\n};\n", "return -half;"),
    (
        "scope main;\n\nconst multiplied := fn(packed: f16x4) -> f16x4 {\n    return packed * packed;\n};\n",
        "return packed * packed;",
    ),
    (
        "scope main;\n\nconst compared := fn(packed: f16x4) -> b8 {\n    return packed == packed;\n};\n",
        "return packed == packed;",
    ),
];

#[test]
fn r199_f16_is_storage_converted_through_std_convert() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, HALVES_VALID, "f16 and f16x4 store, and f16 converts to and from f32 through std/convert");
    for (source, marker) in HALVES_INVALID {
        one_error_at(&platform, source, marker);
    }
}

/// The 1-based line of the first line of `source` holding `needle`.
fn text_line_of(source: &[u8], needle: &str) -> u64 {
    let source = std::str::from_utf8(source).expect("a test source is UTF-8");
    let index =
        source.lines().position(|line| line.contains(needle)).unwrap_or_else(|| panic!("`{needle}` is in the source"));
    u64::try_from(index + 1).expect("a line number fits")
}

/// `source` checks with no diagnostic.
fn assert_text_checks(platform: &Platform, source: &[u8], what: &str) {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

/// `source` fails the check with exactly one error, on the line holding `needle`; the error is returned.
fn assert_text_error_on(platform: &Platform, source: &[u8], needle: &str, what: &str) -> serde_json::Value {
    let (_, code, diagnostics) = check_run(platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{what}: {diagnostics:?}");
    let line = text_line_of(source, needle);
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(line), "{what}: the error is on line {line}");
    diagnostics[0].clone()
}

/// `source` with the `certain` edits of `diagnostic` applied, last span first.
pub fn text_certain_edits_applied(source: &[u8], diagnostic: &serde_json::Value) -> String {
    let mut edits: Vec<(usize, usize, String)> = diagnostic["edits"]
        .as_array()
        .expect("a diagnostic carries its edits")
        .iter()
        .filter(|edit| edit["applicability"] == "certain")
        .map(|edit| {
            let start = edit["span"]["byte_start"].as_u64().expect("an edit span has a start");
            let end = edit["span"]["byte_end"].as_u64().expect("an edit span has an end");
            let text = edit["text"].as_str().expect("an edit has a text").to_owned();
            (usize::try_from(start).expect("fits"), usize::try_from(end).expect("fits"), text)
        })
        .collect();
    assert!(!edits.is_empty(), "the error carries a certain edit: {diagnostic}");
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut edited = source.to_vec();
    for (start, end, text) in edits {
        edited.splice(start..end, text.into_bytes());
    }
    String::from_utf8(edited).expect("an edited source is UTF-8")
}

#[test]
fn r100_character_literal_is_an_untyped_scalar_value_defaulting_to_char() {
    const TAKES_ITS_PLACE: &[u8] = br"scope main;

const LETTER := 'a';

const characters := fn() -> u32 {
    let letter := 'a';
    let named: char = letter;
    let from_constant: char = LETTER;
    let byte: u8 = 'a';
    let wide: u32 = '\u{1F600}';
    let control: char = '\x7F';
    let emoji: char = '\u{1F600}';
    let single_quote: char = '\'';
    let newline: char = '\n';
    let next: u32 = 'a' + 1;
    let span: u8 = 'z' - 'a';
    return wide + next + u32.(span) + u32.(byte);
};
";
    const TWO_SCALARS: &[u8] = br"scope main;

const pair := fn() -> char {
    return 'ab';
};
";
    const ESCAPE_PAST_ASCII: &[u8] = br"scope main;

const high := fn() -> char {
    return '\x80';
};
";
    const SURROGATE: &[u8] = br"scope main;

const half := fn() -> char {
    return '\u{D800}';
};
";
    const PAST_THE_LAST_SCALAR: &[u8] = br"scope main;

const beyond := fn() -> char {
    return '\u{110000}';
};
";
    const PAST_THE_RANGE: &[u8] = br"scope main;

const narrow := fn() -> u16 {
    let c: u16 = '\u{1F600}';
    return c;
};
";
    const NOT_ASCII_INTO_U8: &[u8] = br"scope main;

const byte := fn() -> u8 {
    let c: u8 = '\u{E9}';
    return c;
};
";
    const INTEGER_INTO_CHAR: &[u8] = br"scope main;

const letter := fn() -> char {
    let c: char = 65;
    return c;
};
";
    const CONSTANT_ARITHMETIC_GIVES_AN_INTEGER: &[u8] = br"scope main;

const LETTER := 'a';

const next := fn() -> char {
    let n: char = LETTER + 1;
    return n;
};
";
    const CHARACTER_INTO_FLOAT: &[u8] = br"scope main;

const scale := fn() -> f32 {
    let f: f32 = 'a';
    return f;
};
";
    const ARITHMETIC_GIVES_AN_INTEGER: &[u8] = br"scope main;

const next := fn() -> char {
    let c: char = 'a' + 1;
    return c;
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(
        &platform,
        TAKES_ITS_PLACE,
        "a character literal takes `char`, `u8` or `u32` and folds as an integer",
    );
    assert_text_error_on(&platform, TWO_SCALARS, "'ab'", "`'ab'`, two scalar values in one character literal");
    assert_text_error_on(&platform, ESCAPE_PAST_ASCII, "'\\x80'", "`'\\x80'`, a `\\x` escape past `\\x7F`");
    assert_text_error_on(&platform, SURROGATE, "'\\u{D800}'", "`'\\u{D800}'`, a surrogate and no scalar value");
    assert_text_error_on(&platform, PAST_THE_LAST_SCALAR, "'\\u{110000}'", "`'\\u{110000}'`, past U+10FFFF");
    let range = assert_text_error_on(&platform, PAST_THE_RANGE, "let c: u16", "U+1F600 into `u16`");
    let message = range["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains("65535"), "the error names the range of `u16`: {message}");
    assert_text_error_on(&platform, NOT_ASCII_INTO_U8, "let c: u8", "a character past ASCII into `u8`");
    let integer = assert_text_error_on(&platform, INTEGER_INTO_CHAR, "let c: char", "`65` into `char`");
    let fixed = text_certain_edits_applied(INTEGER_INTO_CHAR, &integer);
    assert!(fixed.contains("let c: char = 'A';"), "the certain help writes `'A'`: {fixed}");
    let float = assert_text_error_on(&platform, CHARACTER_INTO_FLOAT, "let f: f32", "`'a'` into `f32`");
    let fixed = text_certain_edits_applied(CHARACTER_INTO_FLOAT, &float);
    assert!(fixed.contains("let f: f32 = 97.0;"), "the certain help writes `97.0`: {fixed}");
    assert_text_error_on(
        &platform,
        ARITHMETIC_GIVES_AN_INTEGER,
        "let c: char",
        "`'a' + 1`, an untyped integer, into `char`",
    );
    assert_text_error_on(
        &platform,
        CONSTANT_ARITHMETIC_GIVES_AN_INTEGER,
        "let n: char",
        "`LETTER + 1`, an integer, into `char`, though `LETTER` alone is a `char`",
    );
}

#[test]
fn r107_string_slices_by_byte_range_and_has_no_integer_index() {
    const BYTE_RANGE: &[u8] = r#"scope main;

const FIRST_TWO: String = "héllo"[0..3];

const rest := fn(line: String) -> String {
    return line[1..3];
};

const byte := fn(line: String) -> u8 {
    return line.bytes()[2];
};
"#
    .as_bytes();
    const INTEGER_INDEX: &[u8] = br"scope main;

const byte := fn(line: String) -> u8 {
    return line[2];
};
";
    const OFF_A_BOUNDARY: &[u8] = r#"scope main;

const CUT: String = "héllo"[0..2];
"#
    .as_bytes();
    const BYTES_ARE_NO_STRING: &[u8] = br"scope main;

const view := fn(line: String) -> String {
    let made: String = line.bytes();
    return made;
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, BYTE_RANGE, "a `String` slices by byte range and reads a byte through `bytes()`");
    let index = assert_text_error_on(&platform, INTEGER_INDEX, "return line[2];", "`line[2]`, an integer index");
    let fixed = text_certain_edits_applied(INTEGER_INDEX, &index);
    assert!(fixed.contains("return line.bytes()[2];"), "the fix writes `line.bytes()[2]`: {fixed}");
    let boundary = assert_text_error_on(&platform, OFF_A_BOUNDARY, "const CUT", "a constant slice inside `é`");
    let message = boundary["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains("bounds"), "the compile time trap names its kind `bounds`: {message}");
    assert_text_error_on(&platform, BYTES_ARE_NO_STRING, "let made", "a `Slice(*u8)` where a `String` is wanted");
}

#[test]
fn r108_char_compares_converts_and_has_no_arithmetic() {
    const COMPARES_AND_CONVERTS: &[u8] = br"scope main;

const classify := fn(c: char) -> u32 {
    let mut found: u32 = 0;
    if c == 'x' {
        found = 1;
    }
    if c < 'b' {
        found = 2;
    }
    let checked: ?char = char.from(c.value());
    let letters: RangeInclusive(char) = 'a'..='z';
    return found + c.value();
};
";
    const NO_ARITHMETIC: &[u8] = br"scope main;

const next := fn(c: char) -> char {
    return c + 1;
};
";
    const NO_HALF_OPEN_RANGE: &[u8] = br"scope main;

const letters := fn(first: char, last: char) {
    for letter in first..last {}
};
";
    const VALUE_IS_U32: &[u8] = br"scope main;

const narrow := fn(c: char) -> u8 {
    return c.value();
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(
        &platform,
        COMPARES_AND_CONVERTS,
        "`char` compares, converts through `value` and `char.from` and builds a `RangeInclusive(char)`",
    );
    assert_text_error_on(&platform, NO_ARITHMETIC, "return c + 1;", "`+` over a `char`");
    assert_text_error_on(&platform, NO_HALF_OPEN_RANGE, "first..last", "`..` over `char`, which attaches none");
    assert_text_error_on(&platform, VALUE_IS_U32, "return c.value();", "`char.value()`, a `u32`, as a `u8`");
}

#[test]
fn r109_string_walks_as_chars_and_its_bytes_as_a_u8_slice() {
    const WALKS: &[u8] = br"scope main;

const count := fn(line: String) -> u64 {
    let mut total: u64 = 0;
    for character in line {
        let scalar: char = character;
        total += 1;
    }
    let bytes: Slice(*u8) = line.bytes();
    for byte in line.bytes() {
        let value: u8 = byte;
        total += u64.(value);
    }
    return total;
};
";
    const CHARACTER_IS_NO_BYTE: &[u8] = br"scope main;

const count := fn(line: String) {
    for character in line {
        let byte: u8 = character;
    }
};
";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, WALKS, "`for` over a `String` binds `char`s, over `bytes()` `u8`s");
    assert_text_error_on(&platform, CHARACTER_IS_NO_BYTE, "let byte: u8", "a `String` walk's `char` as a `u8`");
}

/// Held unlisted until TODO.md's question on R-110's hash at P3 is answered: `hash` takes R-226's `hash.Hasher`, P6.
#[test]
fn r108_char_attaches_hash() {
    const HASH: &[u8] = b"scope main;\n\nconst CHAR_HASH := char.hash;\n";
    const NO_HASH: &[u8] = b"scope main;\n\nconst CHAR_HASH := char.hash;\n\nconst FLOAT_HASH := f64.hash;\n";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, HASH, "`char` attaches `Hashable`'s `hash`");
    assert_text_error_on(&platform, NO_HASH, "f64.hash", "`hash` of a float, which attaches none, beside `char`'s");
}

/// Held unlisted until TODO.md's question on R-110's hash at P3 is answered: `hash` takes R-226's `hash.Hasher`, P6.
#[test]
fn r110_string_attaches_hash() {
    const HASH: &[u8] = b"scope main;\n\nconst STRING_HASH := String.hash;\n";
    const NO_HASH: &[u8] = b"scope main;\n\nconst STRING_HASH := String.hash;\n\nconst FLOAT_HASH := f64.hash;\n";
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, HASH, "`String` attaches `Hashable`'s `hash`");
    assert_text_error_on(&platform, NO_HASH, "f64.hash", "`hash` of a float, which attaches none, beside `String`'s");
}

#[test]
fn r110_equality_over_strings_pointers_and_floats_and_none_over_slices() {
    const EQUATABLE: &[u8] = br#"scope main;

const meta := scope "std/meta";

const Meters := distinct u32;

const orders := fn(left: Order, right: Order) -> b8 {
    return left == right and left != .greater;
};

const absent := fn(maybe: ?*u32) -> b8 {
    let mut empty: b8 = false;
    switch maybe {
        case .none: {
            empty = true;
        };
        case .some(_): {};
    }
    return empty;
};

const same_text := fn(left: String, right: String) -> b8 {
    return left == right and left != "other";
};

const ordered := fn(left: String, right: String) -> b8 {
    return left.compare(&right) == .less;
};

const pointees := fn(left: *u32, right: *u32) -> b8 {
    return left == right and not meta.same(left, right);
};

const lengths := fn(left: Meters, right: Meters) -> b8 {
    return left == right;
};

const vectors := fn(left: f32x3, right: f32x3) -> b8 {
    return left == right;
};

const floats := fn(left: f64, right: f64) -> b8 {
    return left == right or left < right;
};
"#;
    const SLICES: &[u8] = br"scope main;

const same := fn(left: Slice(*u8), right: Slice(*u8)) -> b8 {
    return left == right;
};
";
    const OPTIONAL_POINTER: &[u8] = br"scope main;

const absent := fn(maybe: ?*u32) -> b8 {
    return maybe == .none;
};
";
    const FLOAT_COMPARE: &[u8] = br"scope main;

const ordered := fn(left: f64, right: f64) -> b8 {
    return left.compare(&right) == .less;
};
";
    const FLOAT_HASH: &[u8] = br"scope main;

const FLOAT_HASH := f64.hash;
";
    const FLOAT_PART: &[u8] = br"scope main;

const Sample := struct {
    value: f64;
};

const same := fn(left: Sample, right: Sample) -> b8 {
    return left == right;
};
";
    const POINTER_PART: &[u8] = br"scope main;

const Link := struct {
    next: *u32;
};

const same := fn(left: Link, right: Link) -> b8 {
    return left == right;
};
";
    const POINTER_PART_OWN_EQUALITY: &[u8] = br#"scope main;

const meta := scope "std/meta";

const Link := struct {
    next: *u32;
};

const Link.(_ == _) := fn(left: Link, right: Link) -> b8 {
    return meta.same(left.next, right.next);
};

const same := fn(left: Link, right: Link) -> b8 {
    return left == right;
};
"#;
    let platform = platform_with_std(Seed(0));
    assert_text_checks(
        &platform,
        EQUATABLE,
        "`==` over `String`s, enums, pointees, distinct types, vectors and floats, `compare`, `meta.same` and a \
         `?*T` tested by pattern",
    );
    assert_text_error_on(&platform, SLICES, "return left == right;", "`==` over slices, which are `@not(Equatable)`");
    assert_text_error_on(&platform, OPTIONAL_POINTER, "maybe == .none", "`==` over a `?*T`, tested by pattern");
    assert_text_error_on(&platform, FLOAT_COMPARE, "left.compare", "`compare` over a float, which attaches none");
    assert_text_error_on(&platform, FLOAT_HASH, "f64.hash", "`hash` of a float, which attaches none");
    assert_text_error_on(&platform, FLOAT_PART, "return left == right;", "`==` over a struct with a float part");
    assert_text_error_on(&platform, POINTER_PART, "return left == right;", "`==` over a struct with a pointer part");
    assert_text_checks(
        &platform,
        POINTER_PART_OWN_EQUALITY,
        "a struct with a pointer part compares through the `(_ == _)` its scope attaches",
    );
}

#[test]
fn r111_switch_over_string_takes_literal_cases_and_a_catch_all() {
    const LITERAL_CASES: &[u8] = br#"scope main;

const rank := fn(word: String) -> u32 {
    let mut found: u32 = 0;
    switch word {
        case "alpha": {
            found = 1;
        };
        case "beta": {
            found = 2;
        };
        case _: {};
    }
    return found;
};
"#;
    const INTEGER_CASE: &[u8] = br#"scope main;

const rank := fn(word: String) -> u32 {
    let mut found: u32 = 0;
    switch word {
        case 1: {
            found = 1;
        };
        case _: {};
    }
    return found;
};
"#;
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, LITERAL_CASES, "a `switch` over a `String` with literal cases and `case _`");
    assert_text_error_on(&platform, INTEGER_CASE, "case 1", "an integer case in a `switch` over a `String`");
}

#[test]
fn r112_strings_have_no_concatenation_operator_and_join_into_an_arena() {
    const JOINS: &[u8] = br#"scope main;

const arena := scope "std/arena";
const text := scope "std/text";

const whole := fn(memory: *mut arena.Arena, parts: Slice(*String)) -> String {
    let mut line: String = "out of memory";
    switch text.join(memory, parts) {
        case .value(joined): {
            line = joined;
        };
        case .error(_): {};
    }
    return line;
};
"#;
    const CONCATENATES: &[u8] = br#"scope main;

const whole := fn(left: String, right: String) -> String {
    return left + right;
};
"#;
    let platform = platform_with_std(Seed(0));
    assert_text_checks(&platform, JOINS, "`text.join(memory, parts)` gives a `String`, failing as an arena push does");
    assert_text_error_on(&platform, CONCATENATES, "return left + right;", "`+` over two `String`s");
}

/// `square` is named as an `Operation` value, in a registry entry; `tripled` only as a `$` argument.
const DISPATCH_SOURCE: &[u8] = b"scope main;

const registry := scope \"std/registry\";

const Operation := fn(value: u64) -> u64;

const square := fn(value: u64) -> u64 {
    return value * value;
};

const tripled := fn(value: u64) -> u64 {
    return value * 3;
};

const OPERATIONS: Slice(*registry.Entry(Operation)) = .{
    .{ name = \"square\", function = square },
};

const apply := fn(value: u64, $operation: Operation) -> u64 {
    return operation(value);
};

const applied := fn() -> u64 {
    return apply(7, tripled);
};

const dispatch := fn(name: String) -> u64 {
    if let .some(entry) := OPERATIONS.find(name) {
        return entry.function(7);
    }
    return 0;
};
";

/// A call through an `Operation` value reaches every function named as one, and a function passed only as a `$`
/// argument is not among them, R-263, R-340.
#[test]
fn r263_call_through_function_value_excludes_dollar_arguments() {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), DISPATCH_SOURCE).expect("the simulated file system writes");
    let arguments = ["query", "callees", "main.dispatch", "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    assert_eq!(code, 0, "nya query callees: {output}");
    assert!(output.contains("main.square"), "the call through the entry reaches `square`: {output}");
    assert!(!output.contains("main.tripled"), "`tripled`, named only as a `$` argument, is no target: {output}");
}

/// The 1-based line of the first occurrence of `needle` in `source`.
pub fn needle_line(source: &str, needle: &str) -> u64 {
    let offset = source.find(needle).unwrap_or_else(|| panic!("the program holds {needle:?}"));
    1 + source[..offset].bytes().filter(|byte| *byte == b'\n').count() as u64
}

/// `nya check` over `source` gives no diagnostic.
fn source_checks_clean(source: &str, what: &str) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

/// `nya check` over `source` gives exactly one error, on the line of `needle`, and returns it.
fn source_one_error_at(source: &str, needle: &str, what: &str) -> serde_json::Value {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{what}: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{what}: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(needle_line(source, needle)),
        "{what}: {diagnostics:?}"
    );
    diagnostics[0].clone()
}

/// `nya build` of `source` as `<CARGO_TARGET_TMPDIR>/frontend/<case>/main.nl` on the real platform, then its
/// executable `out/bin/main` run to its end: its exit code and raw output.
pub fn program_built_run(case: &str, source: &str) -> ProcessOutput {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("frontend").join(case);
    let source_path = directory.join("main.nl");
    let executable_path = directory.join("out").join("bin").join("main");
    platform.files.write(&source_path, source.as_bytes()).expect("the program writes");
    if platform.files.exists(&executable_path) {
        platform.files.remove_file(&executable_path).expect("the last executable is removed");
    }
    let path_text = source_path.to_str().expect("the target directory is UTF-8").to_owned();
    let code = cli::run(&["build".to_owned(), path_text, "-format".to_owned(), "json".to_owned()], &platform);
    assert_eq!(code, 0, "nya build of {case}: {}", String::from_utf8_lossy(&console.output()));
    let command = ProcessCommand {
        program: executable_path,
        arguments: Vec::new(),
        directory: Some(directory),
        environment: Vec::new(),
    };
    platform.processes.run(&crate::process::core_limited(&command)).expect("the executable runs")
}

/// `bytes[range]` equals `expected`, named by `what` on failure.
pub fn assert_bytes(output: &[u8], start: usize, expected: &[u8], what: &str) {
    let end = start + expected.len();
    assert!(output.len() >= end, "{what}: the output has {} bytes, fewer than {end}", output.len());
    assert_eq!(&output[start..end], expected, "{what}: bytes {start}..{end}");
}

const SIZE_STRUCT: &str = "scope main;\n\nconst Size := struct {\n    width: u32;\n    height: u32 = 1;\n};\n\n";

#[test]
fn r049_struct_literal_names_every_field_without_default() {
    let named =
        format!("{SIZE_STRUCT}const square := fn(side: u32) -> Size {{\n    return .{{ width = side }};\n}};\n");
    source_checks_clean(&named, "a field with a default may be left out");
    let both = format!(
        "{SIZE_STRUCT}const square := fn(side: u32) -> Size {{\n    return .{{ width = side, height = side }};\n}};\n"
    );
    source_checks_clean(&both, "a default field may be named");
    let missing =
        format!("{SIZE_STRUCT}const square := fn(side: u32) -> Size {{\n    return .{{ height = side }};\n}};\n");
    source_one_error_at(&missing, "return .{ height", "width has no default and is not named");
    let added = "scope main;\n\nconst Size := struct {\n    width: u32;\n    height: u32 = 1;\n    depth: u32;\n};\n\n\
const square := fn(side: u32) -> Size {\n    return .{ width = side };\n};\n";
    source_one_error_at(added, "return .{ width", "a field added without a default breaks the literal");
}

const VELOCITY_DECLARATIONS: &str = "scope main;

const Velocity := struct {
    x: u32;
    y: u32;
};

const Body := struct {
    velocity: Velocity = .{ x = 0, y = 0 };
};

const Direction := enum u8 {
    north;
    south;
};

const Velocity.sum := fn(velocity: Velocity) -> u32 {
    return velocity.x + velocity.y;
};

const speed := fn(velocity: Velocity) -> u32 {
    return velocity.x + velocity.y;
};
";

/// P1a's literals: named fields where a type is expected and after `T`, and variants with and without a payload.
const LITERAL_DECLARATIONS: &str = "scope main;

const Point := struct {
    x: u32;
    y: u32;
};

const Segment := struct {
    start: Point;
    end: Point;
};

const Sample := union {
    idle;
    counted: u32;
    located: Point;
};

const sum := fn(point: Point) -> u32 {
    return point.x + point.y;
};

const describe := fn(sample: Sample) {};
";

#[test]
fn r102_named_field_and_variant_literals_take_the_type_expected_where_they_stand() {
    let placed = format!(
        "{LITERAL_DECLARATIONS}
const origin := fn() -> Point {{
    return .{{ x = 0, y = 0 }};
}};

const idle := fn() -> Sample {{
    return .idle;
}};

const drift := fn(x: u32) -> u32 {{
    let mut point: Point = .{{ x = x, y = 2 }};
    point = .{{ y = x, x = 1 }};
    let segment: Segment = .{{ start = .{{ x = 1, y = 2 }}, end = point }};
    let typed := Point.{{ x = 3, y = x }};
    let mut sample: Sample = .idle;
    sample = .counted(25);
    describe(.idle);
    describe(.counted(x));
    describe(.located(.{{ x = 1, y = 2 }}));
    return (sum(.{{ x = 4, y = 5 }}) + Point.{{ x = 6, y = 7 }}.x) + (sum(typed) + segment.end.y);
}};
"
    );
    source_checks_clean(
        &placed,
        "a declared type, an assignment, a field, a parameter, a payload, a return type and `T.{ ... }`",
    );
    for (statement, what) in [
        ("let wrong: Point = .{ x = 1, y = 2, z = 3 };", "a declared type has no field z"),
        ("let wrong := sum(.{ x = 1, y = 2, z = 3 });", "a parameter's type has no field z"),
        ("let wrong := Point.{ x = 1, y = 2, z = 3 };", "the type written before the literal has no field z"),
        ("let wrong: Point = .{ x = 1 };", "a literal names every field without a default, R-049"),
        ("let wrong := Point.{ x = 1 };", "`T.{ ... }` names every field without a default, R-049"),
        ("let wrong: Point = .{ x = 1, y = true };", "a field takes its own type"),
        ("let wrong: Sample = .missing;", "the expected union has no variant missing"),
        ("let wrong: Sample = .counted;", "a variant with a payload is not a value without it"),
        ("let wrong: Sample = .idle(3);", "a variant without a payload takes none"),
        ("let wrong: Sample = .counted(true);", "a payload takes the variant's type"),
    ] {
        let source = format!("{LITERAL_DECLARATIONS}\nconst drift := fn() {{\n    {statement}\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
}

#[test]
fn r102_literal_takes_its_type_from_where_it_stands() {
    let placed = format!(
        "{VELOCITY_DECLARATIONS}
const drift := fn(x: u32, y: u32) -> Velocity {{
    let declared: Velocity = .{{ x = x, y = 1 }};
    let body: Body = .{{ velocity = .{{ x, y }} }};
    let total := speed(.{{ x = 2, y = 3 }}) + Velocity.{{ x = 4, y = 5 }}.sum() + declared.y + body.velocity.x;
    let lanes := f32x4.{{ 1.0, 2.0, 3.0, 4.0 }} + f32x4.{{ 4.0, 3.0, 2.0, 1.0 }};
    return .{{ x = total, y }};
}};

const heading := fn() -> Direction {{
    let first: Direction = .north;
    return .south;
}};
"
    );
    source_checks_clean(
        &placed,
        "a declared type, a field, a parameter, a return type, a receiver, an operand and an enum value",
    );
    let distinct = format!(
        "{VELOCITY_DECLARATIONS}
const Position := distinct Velocity;

const start := fn() -> Position {{
    return .{{ x = 1, y = 2 }};
}};

const moved := fn(x: u32) -> Position {{
    return .{{ x = x, y = 2 }};
}};
"
    );
    source_checks_clean(
        &distinct,
        "a literal where a distinct type is expected, a run time value in the declaring module",
    );
    for (statement, what) in [
        ("let wrong: Velocity = .{ x = 1, y = 2, z = 3 };", "a declared type has no field z"),
        ("let wrong := speed(.{ x = 1, y = 2, z = 3 });", "a parameter's type has no field z"),
        ("let wrong: Body = .{ velocity = .{ x = 1, y = 2, z = 3 } };", "a field's type has no field z"),
        ("let wrong: Direction = .west;", "the expected enum has no value west"),
    ] {
        let source =
            format!("{VELOCITY_DECLARATIONS}\nconst drift := fn() -> u32 {{\n    {statement}\n    return 0;\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
}

const ANONYMOUS_FUNCTIONS: &str = "
const same := fn(value: $T) -> T {
    return value;
};

const both := fn(first: $T, second: T) -> u32 {
    return 2;
};

const field_count := fn(value: $T) -> u32 {
    return 2;
};
";

#[test]
fn r102_literal_given_to_a_generic_is_one_structural_type_never_nominal() {
    let placed = format!(
        "{VELOCITY_DECLARATIONS}{ANONYMOUS_FUNCTIONS}
const shapes := fn(one: u32, two: u32) -> u32 {{
    let first := same(.{{ x = one, y = two }});
    let second := same(.{{ x = two, y = one }});
    let typed := same(Velocity.{{ x = one, y = two }});
    return both(first, second) + speed(typed);
}};

const labels := fn(small: u32, rounded: b8) -> u32 {{
    return field_count(.{{ small, rounded }});
}};
"
    );
    source_checks_clean(
        &placed,
        "one anonymous type for two literals, the short field form and `T.{ ... }` as a generic argument",
    );
    for (statement, what) in [
        ("let wrong: Velocity = same(.{ x = one, y = two });", "an anonymous struct never converts to a nominal one"),
        ("let wrong := speed(same(.{ x = one, y = two }));", "an anonymous struct is no Velocity argument"),
        (
            "let wrong := both(same(.{ x = one, y = two }), same(.{ y = two, x = one }));",
            "fields in another order are another type",
        ),
        (
            "let wrong := both(same(.{ x = one, y = two }), same(.{ x = one, y = flag }));",
            "fields of other types are another type",
        ),
    ] {
        let source = format!(
            "{VELOCITY_DECLARATIONS}{ANONYMOUS_FUNCTIONS}
const shapes := fn(one: u32, two: u32, flag: b8) -> u32 {{
    {statement}
    return 0;
}};
"
        );
        source_one_error_at(&source, "let wrong", what);
    }
}

#[test]
fn r102_run_time_value_converts_into_a_distinct_type_only_in_its_module() {
    let platform = platform_with_std(Seed(0));
    let places = "scope places;

pub const Velocity := struct {
    x: u32;
    y: u32;
};

pub const Position := distinct Velocity;
";
    platform.files.write(Path::new("/project/places.nl"), places.as_bytes()).expect("the simulated file system writes");
    let source = "scope main;

const places := scope \"places\";

const start := fn() -> places.Position {
    return .{ x = 1, y = 2 };
};

const shifted := fn(x: u32) -> places.Position {
    return .{ x = x, y = 2 };
};
";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "untyped literals convert in any module: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(needle_line(source, "return .{ x = x")),
        "a run time value converts only in the declaring module: {diagnostics:?}"
    );
}

/// `source` with the diagnostic's one edit applied: its span's bytes replaced by its text.
fn edit_apply(source: &str, error: &serde_json::Value) -> String {
    let edits = error["edits"].as_array().expect("a diagnostic carries its edits");
    assert_eq!(edits.len(), 1, "one fix: {edits:?}");
    let span = &edits[0]["span"];
    let start = span["byte_start"].as_u64().expect("an edit's span starts") as usize;
    let end = span["byte_end"].as_u64().expect("an edit's span ends") as usize;
    let text = edits[0]["text"].as_str().expect("an edit carries its text");
    format!("{}{text}{}", &source[..start], &source[end..])
}

#[test]
fn r102_literal_without_expected_type_is_an_error_with_a_fix() {
    let named = format!(
        "{VELOCITY_DECLARATIONS}
const origin := fn() -> u32 {{
    let point := .{{ x = 1, y = 2 }};
    return 0;
}};
"
    );
    let error = source_one_error_at(&named, "let point", "a named literal where no type is expected");
    let fixed = edit_apply(&named, &error);
    let line = line_starting_with(&fixed, "let point");
    let typed = line.strip_prefix("    let point := ").and_then(|rest| rest.strip_suffix(".{ x = 1, y = 2 };"));
    let typed =
        typed.unwrap_or_else(|| panic!("the fix writes `T.{{ x = 1, y = 2 }}` in place of the literal: {line:?}"));
    assert!(
        typed.starts_with(|first: char| first.is_ascii_uppercase())
            && typed.chars().all(|character| character.is_ascii_alphanumeric() || character == '_'),
        "the fix names one type, in PascalCase, before the literal: {line:?}"
    );
    let positional = format!(
        "{VELOCITY_DECLARATIONS}
const origin := fn() -> u32 {{
    let pair := .{{ 1, 2 }};
    return 0;
}};
"
    );
    let error = source_one_error_at(&positional, "let pair", "a positional literal where no type is expected");
    let fixed = edit_apply(&positional, &error);
    assert_eq!(line_starting_with(&fixed, "let pair"), "    let pair := (1, 2);", "the fix offers the tuple `(1, 2)`");
}

#[test]
fn r102_format_writes_the_placed_literal_and_the_short_field_form() {
    let platform = platform_with_std(Seed(0));
    let before = "scope main;

const Size := struct {
    width: u32;
    height: u32;
};

const area := fn(width: u32, height: u32) -> u32 {
    let size := Size.{ width = width, height = height };
    let copy: Size = .{ width = size.width, height = 1 };
    let twice: Size = Size.{ width = size.width, height = 2 };
    return copy.width * size.height * twice.height;
};

const unit := fn() -> Size {
    return Size.{ width = 1, height = 1 };
};
";
    let after = "scope main;

const Size := struct {
    width: u32;
    height: u32;
};

const area := fn(width: u32, height: u32) -> u32 {
    let size := Size.{ width, height };
    let copy := Size.{ width = size.width, height = 1 };
    let twice := Size.{ width = size.width, height = 2 };
    return copy.width * size.height * twice.height;
};

const unit := fn() -> Size {
    return .{ width = 1, height = 1 };
};
";
    platform.files.write(Path::new(SOURCE_PATH), before.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["format", SOURCE_PATH].map(str::to_owned), &platform);
    assert_eq!(code, 0, "nya format");
    let formatted = platform.files.read(Path::new(SOURCE_PATH)).expect("the formatted file reads");
    assert_eq!(String::from_utf8_lossy(&formatted), after);
}

const SHAPE_DECLARATIONS: &str = "scope main;

const Circle := struct {
    radius: u32;
};

const Shape := union {
    circle: Circle;
    point;
};
";

#[test]
fn r118_positional_literal_builds_arrays_slices_and_vectors_only() {
    let positional = "scope main;

const VALUES: Slice(*u32) = .{ 1, 2, 3 };

const sums := fn() -> u32 {
    let items: u32[3] = .{ 4, 5, 6 };
    let lanes: f32x4 = .{ 1.0, 2.0, 3.0, 4.0 };
    return items[0] + VALUES[1];
};
";
    source_checks_clean(positional, "an array, a constant slice and a vector build from a list");
    let structure = format!(
        "{SHAPE_DECLARATIONS}
const unit := fn() -> Circle {{
    return .{{ 1 }};
}};
"
    );
    source_one_error_at(&structure, "return .{ 1 }", "a struct names its fields");
    let bare = format!(
        "{SHAPE_DECLARATIONS}
const unit := fn(radius: u32) -> Circle {{
    return .{{ radius }};
}};
"
    );
    source_checks_clean(&bare, "a bare name is the field of that name");
}

#[test]
fn r118_union_values_are_variants_and_payload_variants_are_functions() {
    let variants = format!(
        "{SHAPE_DECLARATIONS}
const shapes := fn() -> u32 {{
    let round: Shape = .circle(.{{ radius = 2 }});
    let dot: Shape = .point;
    let written := Shape.circle(.{{ radius = 3 }});
    let maybe: ?u32 = .some(3);
    let missing: ?u32 = .none;
    let typed := Option(u32).none;
    let make: fn(payload: Circle) -> Shape = Shape.circle;
    let made := make(.{{ radius = 4 }});
    let constant := Shape.point;
    return 0;
}};
"
    );
    source_checks_clean(&variants, "variants by expected type and through their type, a payload variant as a function");
    for (statement, what) in [
        ("let wrong := Shape.point();", "a variant without payload is no function to call"),
        ("let wrong: fn() -> Shape = Shape.point;", "a variant without payload is a constant, no function value"),
    ] {
        let source =
            format!("{SHAPE_DECLARATIONS}\nconst shapes := fn() -> u32 {{\n    {statement}\n    return 0;\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
    let attached = format!(
        "{SHAPE_DECLARATIONS}
const Shape.circle := fn(radius: u32) -> Shape {{
    return .point;
}};
"
    );
    source_one_error_at(&attached, "const Shape.circle", "an attachment named like a variant");
}

const ZERO_DECLARATIONS: &str = "scope main;

const meta := scope \"std/meta\";

const Config := struct {
    width: u32 = 7;
    height: u32 = 9;
};

const Partial := struct {
    width: u32;
    height: u32 = 1;
};

const Holder := struct {
    bytes: *u8;
};

const Closed := enum u8 {
    first = 1;
    second = 2;
};

const Open := enum open u8 {
    first = 1;
};

const Shape := union {
    circle: u32;
    square: u16;
};

const Failure := union {
    empty;
    bad: u8;
};
";

/// A generic container filling its slots with `T`'s default, R-117, over P5's generics.
const STACK_DECLARATION: &str = "
const Stack := struct(T: type, N: u64) {
    items: T[N] = meta.default(T[N]);
    count: u64 = 0;
};
";

#[test]
fn r117_every_variable_is_initialized_where_declared() {
    let declared =
        format!("{ZERO_DECLARATIONS}\nconst count := fn() -> u32 {{\n    let total: u32;\n    return 0;\n}};\n");
    source_one_error_at(&declared, "let total", "a variable without an initializer");
    let defaults = format!(
        "{ZERO_DECLARATIONS}
const build := fn() -> u32 {{
    let config: Config = .{{}};
    let configs: Config[4] = .{{}};
    let present: ?Config = .{{}};
    let empty: Slice(*u32) = .{{}};
    let text: String = meta.default(String);
    let absent: ?u32 = meta.default(?u32);
    return config.width;
}};
"
    );
    source_checks_clean(&defaults, "`.{}` and `meta.default` of types with declared defaults");
    let partial = format!(
        "{ZERO_DECLARATIONS}\nconst build := fn() -> u32 {{\n    let partial: Partial = .{{}};\n    return 0;\n}};\n"
    );
    source_one_error_at(&partial, "let partial", "`.{}` of a struct with a field without default");
}

#[test]
fn r117_zero_exists_only_where_zero_is_a_value() {
    let zeros = format!(
        "{ZERO_DECLARATIONS}
const build := fn() -> u32 {{
    let config: Config = meta.zero(Config);
    let partial: Partial = meta.zero(Partial);
    let pointer: ?*u8 = meta.zero(?*u8);
    let open: Open = meta.zero(Open);
    let lanes: f32x4 = meta.zero(f32x4);
    let character: char = meta.zero(char);
    let nothing: void = meta.zero(void);
    let flag: b8 = meta.zero(b8);
    let ratio: f32 = meta.zero(f32);
    let number: u32 = meta.default(u32);
    let opened: Open = meta.default(Open);
    let shape: Shape = .circle(3);
    let result: Result(u32, Failure) = .value(7);
    return config.width;
}};
"
    );
    source_checks_clean(
        &zeros,
        "zero of scalars, vectors, structs, `?*T`, an open enum, `char` and `void`, the default of a type with none \
         declared, and the unions whose zero the next cases refuse",
    );
    for (expression, what) in [
        ("meta.zero(Holder)", "a type holding a bare pointer"),
        ("meta.zero(?u32)", "an optional over a non-pointer"),
        ("meta.zero(Result(u32, Failure))", "a Result, a union with no zero"),
        ("meta.zero(Shape)", "a user union, which has no zero"),
        ("meta.zero(Closed)", "a closed enum naming no 0"),
        ("meta.zero(Slice(*u8))", "a slice, which holds a bare pointer"),
        ("meta.default(*u8)", "a pointer has neither a default nor a zero"),
    ] {
        let source = format!(
            "{ZERO_DECLARATIONS}\nconst build := fn() -> u32 {{\n    let value := {expression};\n    return 0;\n}};\n"
        );
        source_one_error_at(&source, "let value", what);
    }
}

#[test]
fn r117_defaults_zeros_and_optional_defaults_at_run_time() {
    let source = "scope main;

const meta := scope \"std/meta\";

const Config := struct {
    width: u32 = 0x44434241;
    height: u16 = 0x4645;
    depth: u8 = 0x47;
};

const Level := enum u8 {
    high = 2;
    low = 0;
};

const Open := enum open u8 {
    first = 1;
};

@c_import(.{ symbol = \"write\" })
const config_write: fn(descriptor: s32, value: *Config, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const configs_write: fn(descriptor: s32, value: *Config[2], count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const option_write: fn(descriptor: s32, value: *?Config, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const pointer_write: fn(descriptor: s32, value: *?*u8, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const level_write: fn(descriptor: s32, value: *Level, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const text_write: fn(descriptor: s32, value: *String, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const character_write: fn(descriptor: s32, value: *char, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const lanes_write: fn(descriptor: s32, value: *f32x4, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const flag_write: fn(descriptor: s32, value: *b8, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const ratio_write: fn(descriptor: s32, value: *f32, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const number_write: fn(descriptor: s32, value: *u32, count: u64) -> s64;
@c_import(.{ symbol = \"write\" })
const open_write: fn(descriptor: s32, value: *Open, count: u64) -> s64;
@c_import
const strlen: fn(bytes: *u8) -> u64;

const main := fn() {
    let defaults: Config = .{};
    let zeroed: Config = meta.zero(Config);
    let declared: Config = meta.default(Config);
    let repeated: Config[2] = .{};
    let present: ?Config = .{};
    let absent: ?Config = meta.default(?Config);
    let pointer: ?*u8 = meta.zero(?*u8);
    let level: Level = meta.zero(Level);
    let empty: String = meta.default(String);
    let character: char = meta.zero(char);
    let lanes: f32x4 = meta.zero(f32x4);
    let mut flag: b8 = true;
    let mut ratio: f32 = -1.0;
    if strlen(\"\") == 0 {
        flag = meta.zero(b8);
        ratio = meta.zero(f32);
    }
    let number: u32 = meta.default(u32);
    let opened: Open = meta.default(Open);
    let missing: ?Config = .none;
    config_write(1, &defaults, 8);
    config_write(1, &zeroed, 8);
    config_write(1, &declared, 8);
    configs_write(1, &repeated, 16);
    option_write(1, &present, 12);
    option_write(1, &absent, 12);
    pointer_write(1, &pointer, 8);
    level_write(1, &level, 1);
    text_write(1, &empty, 16);
    character_write(1, &character, 4);
    lanes_write(1, &lanes, 16);
    flag_write(1, &flag, 1);
    ratio_write(1, &ratio, 4);
    number_write(1, &number, 4);
    open_write(1, &opened, 1);
    option_write(1, &missing, 12);
};
";
    let output = program_built_run("r117_defaults_zeros", source);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 131, "every write is whole");
    for (start, what) in [(0, "`.{}`"), (16, "meta.default"), (24, "the first array element"), (32, "the second")] {
        assert_bytes(bytes, start, b"ABCDEFG", what);
    }
    assert_bytes(bytes, 8, &[0; 7], "meta.zero ignores the field defaults");
    assert_ne!(bytes[40], bytes[119], "`.{{}}` where `?T` is expected is `.some`, never `.none`");
    assert_bytes(bytes, 44, b"ABCDEFG", "of T's default");
    assert_eq!(bytes[52], bytes[119], "meta.default of `?T` carries the tag of `.none`");
    assert_bytes(bytes, 64, &[0; 8], "meta.zero(?*u8) is `.none`, the null address");
    assert_bytes(bytes, 72, &[0], "a closed enum's zero is the value naming 0");
    assert_bytes(bytes, 81, &[0; 8], "meta.default(String) is empty, its count 0");
    assert_bytes(bytes, 89, &[0; 4], "meta.zero(char) is U+0000");
    assert_bytes(bytes, 93, &[0; 16], "meta.zero(f32x4) is +0.0 in every lane");
    assert_bytes(bytes, 109, &[0], "meta.zero(b8), written at run time over `true`, is `false`");
    assert_bytes(bytes, 110, &[0; 4], "meta.zero(f32), written at run time over -1.0, is +0.0, its sign bit clear");
    assert_bytes(bytes, 114, &[0; 4], "meta.default(u32), a type with no declared default, is its zero");
    assert_bytes(bytes, 118, &[0], "meta.default of an open enum is its zero");
}

#[test]
fn r117_generic_fill_takes_the_element_default() {
    let filled = format!(
        "{ZERO_DECLARATIONS}{STACK_DECLARATION}
const build := fn() -> u32 {{
    let strings: Stack(String, 8) = .{{}};
    let configs: Stack(Config, 8) = .{{}};
    let options: Stack(?u32, 8) = .{{}};
    return 0;
}};
"
    );
    source_checks_clean(&filled, "a generic fill over types with a declared default");
    let instance = format!(
        "{ZERO_DECLARATIONS}{STACK_DECLARATION}
const build := fn() -> u32 {{
    let pointers: Stack(*u8, 4) = .{{}};
    return 0;
}};
"
    );
    let error = source_one_error_at(&instance, "let pointers", "a generic fill over a type with neither");
    let message = error["message"].as_str().expect("a diagnostic carries its message");
    assert!(message.contains("*u8"), "the error names the type: {message}");
    let source = format!(
        "{}{STACK_DECLARATION}
@c_import(.{{ symbol = \"write\" }})
const stack_write: fn(descriptor: s32, value: *Stack(?u32, 2), count: u64) -> s64;
@c_import(.{{ symbol = \"write\" }})
const option_write: fn(descriptor: s32, value: *?u32, count: u64) -> s64;

const main := fn() {{
    let options: Stack(?u32, 2) = .{{}};
    let missing: ?u32 = .none;
    let zero: ?u32 = .some(0);
    stack_write(1, &options, 24);
    option_write(1, &missing, 8);
    option_write(1, &zero, 8);
}};
",
        "scope main;\n\nconst meta := scope \"std/meta\";\n"
    );
    let output = program_built_run("r117_generic_fill", &source);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = &output.stdout;
    assert_eq!(bytes.len(), 40, "every write is whole");
    assert_eq!(bytes[0], bytes[24], "Stack(?u32, 2)'s first slot is `.none`");
    assert_eq!(bytes[8], bytes[24], "its second slot is `.none`");
    assert_ne!(bytes[0], bytes[32], "never `.some(0)`, the zero bytes' reading");
    assert_bytes(bytes, 16, &[0; 8], "the count's default");
}

/// `nya build -target <target> -format json` of `source` on `platform`: the exit code and the diagnostic events.
fn build_run(platform: &Platform, source: &str, target: &str) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["build", SOURCE_PATH, "-target", target, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    (code, diagnostics)
}

/// clang 23.1.7 defines `_Float16` on every target of R-012 but `wasm64`, where it reports "_Float16 is not supported
/// on this target", so there `f16` across C is an error, R-199.
#[test]
fn r303_f16_across_c_is_an_error_where_clang_has_no_float16() {
    let source = "scope main;

@c_import const half_ratio: fn(value: f32) -> f16;

const main := fn() {
    let ratio := half_ratio(1.5);
};
";
    let (code, diagnostics) = build_run(&platform_with_std(Seed(0)), source, "wasm64-web");
    assert_eq!((code, diagnostics.len()), (1, 1), "f16 crosses C only where clang defines _Float16: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(needle_line(source, "@c_import const half_ratio")),
        "the error is at the C signature: {diagnostics:?}"
    );
    let message = diagnostics[0]["message"].as_str().expect("a diagnostic carries its message");
    assert!(message.contains("f16"), "the error names f16: {message}");
}

#[test]
fn r303_struct_aligned_over_16_bytes_passed_by_value_is_an_error() {
    let declarations = "scope main;

@c_layout
@align(16)
const Even := struct {
    value: u64;
};

@c_layout
@align(32)
const Wide := struct {
    value: u64;
};
";
    let even = format!("{declarations}\n@c_import const take_even: fn(value: Even) -> s32;\n");
    source_checks_clean(&even, "a struct aligned to 16 bytes passes by value");
    let wide_pointer = format!("{declarations}\n@c_import const take_wide: fn(value: *Wide) -> s32;\n");
    source_checks_clean(&wide_pointer, "a struct aligned over 16 bytes passes by pointer");
    let parameter = format!("{declarations}\n@c_import const take_wide: fn(value: Wide) -> s32;\n");
    source_one_error_at(&parameter, "const take_wide", "a parameter aligned over 16 bytes by value");
    let result = format!("{declarations}\n@c_import const make_wide: fn() -> Wide;\n");
    source_one_error_at(&result, "const make_wide", "a result aligned over 16 bytes by value");
}

const TARGET_DECLARATIONS: &str = "scope main;

const build := scope \"std/build\";
const cpu := scope \"std/cpu\";

const TARGET: build.Target = build.target;
const ARCH: build.Arch = TARGET.arch;
const OS: build.Os = TARGET.os;
const FEATURES: Slice(*cpu.Feature) = TARGET.features;
const FAST: b8 = cpu.Feature.avx2 in build.target.features;

const arch_number := fn(arch: build.Arch) -> u32 {
    return switch arch {
        case .x86_64: { 1 };
        case .aarch64: { 2 };
        case .riscv64: { 3 };
        case .wasm64: { 4 };
    };
};

const os_number := fn(os: build.Os) -> u32 {
    return switch os {
        case .linux: { 1 };
        case .windows: { 2 };
        case .android: { 3 };
        case .none: { 4 };
        case .web: { 5 };
    };
};

const sum_path := fn() -> u32 {
    if cpu.has(.avx2) {
        return 2;
    }
    return 1;
};
";

#[test]
fn r232_build_target_is_arch_os_and_features() {
    source_checks_clean(
        TARGET_DECLARATIONS,
        "build.target is a build.Target of its two closed enums and a feature slice, `in` over it a constant, \
         cpu.has a run time test",
    );
    for (statement, what) in [
        ("let wrong: build.Arch = .arm64;", "build.Arch names only .x86_64 .aarch64 .riscv64 .wasm64"),
        ("let wrong: build.Os = .macos;", "build.Os names only .linux .windows .android .none .web"),
    ] {
        let source =
            format!("{TARGET_DECLARATIONS}\nconst wrong_use := fn() -> u32 {{\n    {statement}\n    return 0;\n}};\n");
        source_one_error_at(&source, "let wrong", what);
    }
}

// ------------------------------------------------------------------------- P5: generics, type constructors, clauses

/// Each diagnostic's severity and the line of its primary span, in the order reported.
fn severity_lines(diagnostics: &[serde_json::Value]) -> Vec<(String, Option<u64>)> {
    diagnostics
        .iter()
        .map(|diagnostic| (diagnostic["severity"].as_str().unwrap_or_default().to_owned(), primary_line(diagnostic)))
        .collect()
}

/// The expected `severity_lines` of errors at `lines`, in that order.
fn errors_at(lines: &[u64]) -> Vec<(String, Option<u64>)> {
    lines.iter().map(|line| ("error".to_owned(), Some(*line))).collect()
}

/// The 1-based line of the first line of `source` holding `needle`.
fn source_line_of(source: &str, needle: &str) -> u64 {
    let index = source.lines().position(|line| line.contains(needle));
    index.map_or_else(|| panic!("`{needle}` is in no line of the source"), |index| index as u64 + 1)
}

/// `nya check` over `source`: the exit code and the diagnostics, on a fresh platform with `std`.
fn checked(source: &str) -> (u8, Vec<serde_json::Value>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

#[test]
fn r048_phantom_parameters_make_distinct_types_of_one_layout() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Texture := struct {};
const Mesh := struct {};
const Euro := struct {};
const Dollar := struct {};

const Id := struct(T: type) {
    index: u32;
};

const Money := distinct(Currency: type) s64;

const layouts := fn() {
    assert meta.size_of(Id(Texture)) == meta.size_of(u32);
    assert meta.size_of(Id(Texture)) == meta.size_of(Id(Mesh));
    assert meta.size_of(Money(Euro)) == meta.size_of(s64);
};

const mixed := fn(texture: Id(Texture), price: Money(Euro)) {
    let same_texture: Id(Texture) = texture;
    let mesh: Id(Mesh) = texture;
    let same_price: Money(Euro) = price;
    let dollars: Money(Dollar) = price;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "two phantom instances never mix: {diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let mesh:"), source_line_of(source, "let dollars:")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "one error per mixed phantom, the layouts equal: {diagnostics:?}"
    );
}

#[test]
fn r051_dollar_parameters_bind_at_compile_time_from_arguments() {
    let source = r#"scope main;

const Stack := struct(T: type, capacity: u64) {
    count: u64;
};

const Meters := struct {};
const Seconds := struct {};
const Tagged := distinct(Tag: type) u64;

const capacity_of := fn(stack: *Stack($T, $capacity)) -> u64 {
    return capacity;
};

const repeat := fn($count: u64, $label: String) -> u64 {
    return count;
};

const geometry := scope {
    pub const area := fn(width: u64, height: u64) -> u64 {
        return width * height;
    };
};

const area_of := fn(shapes: scope, side: u64) -> u64 {
    return shapes.area(side, side);
};

const absent := fn() -> ?$T {
    return .none;
};

const calls := fn(runtime: u64) {
    let stack: Stack(u32, 16) = .{ count = 0 };
    let sixteen := capacity_of(&stack);
    let three := repeat(3, "three");
    let nine := area_of(geometry, 3);
    let nothing: ?u32 = absent();
    let length: Tagged(Meters) = 5;
    let time: Tagged(Seconds) = length;
    let unknown := repeat(runtime, "runtime");
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let time:"), source_line_of(source, "let unknown")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "distinct(...) instances differ, a `scope` parameter and a `$T` the expected type binds check, and a run time \
         value never binds a $ parameter: {diagnostics:?}"
    );
}

/// R-051 makes `$` on a `scope` parameter an error too, but R-238 shows `$s: scope` as the way to pass a scope as a
/// compile time argument; that half waits for the designer's answer, `TODO.md`, Questions.
#[test]
fn r051_dollar_on_a_type_parameter_is_an_error_whose_fix_drops_it() {
    let source = "scope main;\n\nconst zero_sized := fn($T: type) -> u64 {\n    return 0;\n};\n";
    let (code, diagnostics) = checked(source);
    assert_eq!((code, severity_lines(&diagnostics)), (1, errors_at(&[3])), "`$T: type` is one error: {diagnostics:?}");
    let dollar = source.find("$T: type").expect("the source holds the parameter") as u64;
    let edits = diagnostics[0]["edits"].as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "one fix: {diagnostics:?}");
    assert_eq!((edits[0]["applicability"].as_str(), edits[0]["text"].as_str()), (Some("certain"), Some("")));
    let span = &edits[0]["span"];
    assert_eq!(
        (span["byte_start"].as_u64(), span["byte_end"].as_u64()),
        (Some(dollar), Some(dollar + 1)),
        "the fix drops the `$` alone"
    );
}

#[test]
fn r052_generic_type_requires_trails_its_body_and_names_the_failed_entry() {
    let source = r#"scope main;

const Ring := struct(T: type, capacity: u64) {
    count: u64;
} requires capacity > 0 and capacity <= 64;

const Ranged := distinct(minimum: u32, maximum: u32) u32 requires minimum <= value and value <= maximum;

const Sorted := struct(T: type, n: u64) {
    count: u64;
} requires T: Ordered and n > 0;

const uses := fn() {
    let fine: Ring(u32, 8) = .{ count = 0 };
    let empty: Ring(u32, 0) = .{ count = 0 };
    let huge: Ring(u32, 65) = .{ count = 0 };
    let level: Ranged(1, 5) = 3;
    let past: Ranged(1, 5) = 7;
    let ordered: Sorted(u32, 4) = .{ count = 0 };
    let floats: Sorted(f32, 4) = .{ count = 0 };
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let empty:"),
        source_line_of(source, "let huge:"),
        source_line_of(source, "let past:"),
        source_line_of(source, "let floats:"),
    ]);
    assert_eq!(severity_lines(&diagnostics), expected, "each failing use is one error: {diagnostics:?}");
    let named = [
        ("capacity > 0", "capacity <= 64"),
        ("capacity <= 64", "capacity > 0"),
        ("value <= maximum", "minimum <= value"),
        ("T: Ordered", "n > 0"),
    ];
    for (diagnostic, (failed, held)) in diagnostics.iter().zip(named) {
        let text = diagnostic_text(diagnostic);
        assert!(text.contains(failed) && !text.contains(held), "the error names `{failed}` alone: {text}");
    }
}

#[test]
fn r082_compile_time_requires_fails_at_the_call_naming_the_clause() {
    let source = r#"scope main;

const meta := scope "std/meta";

const shifted := fn(value: u32, $amount: u32) -> u32
requires amount < 32
{
    return value;
};

const width_of := fn(T: type) -> u64
requires meta.require(meta.size_of(T) <= 8, "a T of more than eight bytes takes two registers")
{
    return meta.size_of(T);
};

const indexes := fn(text: String) {
    let fine := shifted(1, 3);
    let wide := width_of(u64);
    let broken := shifted(1, 40);
    let too_wide := width_of(u128);
    let byte := text[1];
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let broken"),
        source_line_of(source, "let too_wide"),
        source_line_of(source, "let byte"),
    ]);
    assert_eq!(severity_lines(&diagnostics), expected, "each failing call is one error at the call: {diagnostics:?}");
    assert!(diagnostic_text(&diagnostics[0]).contains("amount < 32"), "the error names the clause: {diagnostics:?}");
    assert!(
        diagnostic_text(&diagnostics[1]).contains("a T of more than eight bytes takes two registers"),
        "a failed `meta.require` prints its help: {diagnostics:?}"
    );
    let helps: Vec<String> = diagnostics[2]["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|note| note["kind"] == "help")
        .filter_map(|note| note["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        helps.len() == 1 && !helps[0].is_empty(),
        "`String`'s integer `(_[_])`, whose entry is always false, fails at the index with its one help: {diagnostics:?}"
    );
}

#[test]
fn r084_bindings_from_arguments_then_expected_type_then_literals() {
    let source = r#"scope main;

const meta := scope "std/meta";

const pick := fn(first: $T, second: T) -> T {
    return second;
};

const made := fn() -> $Item {
    return meta.zero(Item);
};

const doubled := fn(value: $T) -> T {
    return value + value;
};

const calls := fn(narrow: u8, count: u32) {
    let picked: u8 = pick(1, narrow);
    let zero: u32 = made();
    let twice: u32 = doubled(count);
    let wide := pick(300, narrow);
    let unknown := made();
    let text := doubled("text");
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let mut lines = severity_lines(&diagnostics);
    lines.sort();
    let mut expected = errors_at(&[
        source_line_of(source, "return value + value"),
        source_line_of(source, "let wide"),
        source_line_of(source, "let unknown"),
    ]);
    expected.sort();
    assert_eq!(
        lines, expected,
        "300 meets `T` bound to u8, an unbound `$Item` is an error, and `String` has no `+` in its instance: \
         {diagnostics:?}"
    );
    let unbound =
        diagnostics.iter().find(|diagnostic| primary_line(diagnostic) == Some(source_line_of(source, "let unknown")));
    let unbound = unbound.map(diagnostic_text).unwrap_or_default();
    assert!(unbound.contains("Item"), "the error names the unbound parameter: {unbound}");
}

#[test]
fn r084_unbound_parameters_default_and_postponed_literals_wait_for_their_type() {
    let source = r#"scope main;

const pick := fn(first: $T, second: T) -> T {
    return second;
};

const mapped := fn(value: $T, $step: fn(item: T) -> T) -> T {
    return step(value);
};

const calls := fn(count: u32) {
    let defaulted := pick(1, 2);
    let same: s32 = defaulted;
    let narrow: s16 = defaulted;
    let stepped := mapped(count, fn(item) item + 1);
    let kept: u32 = stepped;
    let shrunk: u16 = stepped;
    let waited := mapped(5, fn(item) item + 1);
    let waited_same: s32 = waited;
    let waited_narrow: s16 = waited;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let narrow"),
        source_line_of(source, "let shrunk"),
        source_line_of(source, "let waited_narrow"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`T` left unbound by two literals defaults to `s32`; a postponed literal takes `u32` once `count` binds `T`; \
         one whose `T` no typed argument binds waits for the literal `5` to default it to `s32`: {diagnostics:?}"
    );
}

#[test]
fn r084_generic_body_checked_at_its_definition_without_instances() {
    let source = "scope main;\n\nconst never_called := fn(value: $T) -> T {\n    return missing;\n};\n";
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[4])),
        "names are checked once at the definition, with no instance: {diagnostics:?}"
    );
}

#[test]
fn r084_shape_entries_join_with_plus_and_a_failed_membership_names_the_missing_part() {
    let source = r#"scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Named := struct {
    name: String;
};

const Rock := struct {
    mass: u32;
};

const Rock.weight := fn(item: *Rock) -> u32 {
    return item.mass;
};

const Feather := struct {
    name: String;
};

const unique := fn(value: $T) -> T
requires T: Ordered + Hashable
{
    return value;
};

const heaviest := fn(item: *$T) -> u32
requires T: Weighted
{
    return item.weight();
};

const label := fn(item: *$T) -> String
requires T: Named
{
    return item.name;
};

const calls := fn(rock: Rock, feather: Feather, ratio: f32) {
    let kept := unique(u32.(3));
    let lost := unique(ratio);
    let mass := heaviest(&rock);
    let weightless := heaviest(&feather);
    let named := label(&feather);
    let unnamed := label(&rock);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let lost"),
        source_line_of(source, "let weightless"),
        source_line_of(source, "let unnamed"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a call is checked by membership alone, one error per call a type fails: {diagnostics:?}"
    );
    let texts: Vec<String> = diagnostics.iter().map(diagnostic_text).collect();
    assert!(texts[0].contains("T: Ordered + Hashable"), "the failed entry is named: {}", texts[0]);
    assert!(
        texts[1].contains("Weighted") && texts[1].contains("weight"),
        "the error names the shape and the missing function: {}",
        texts[1]
    );
    assert!(
        texts[2].contains("Named") && texts[2].contains("name"),
        "the error names the shape and the missing field: {}",
        texts[2]
    );
}

#[test]
fn r084_shaped_body_checked_once_at_its_definition_against_what_its_shapes_grant() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Total := distinct(T: type) T requires T: Addable;

const Total.combine := fn(left: Total($T), right: Total(T)) -> Total(T) {
    return left + right;
};

const keep := fn(value: $T) -> T
requires T: Ordered
{
    return value;
};

const sized := fn(value: $T) -> u64
requires T: Ordered
{
    let copy := value;
    let passed := keep(copy);
    return meta.size_of(T);
};

const doubled := fn(value: $T) -> T
requires T: Ordered
{
    return value + value;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "return value + value")])),
        "`Total.combine` adds under its type's `requires T: Addable`, `type` grants copying, passing on and \
         `size_of`, and `+` under `T: Ordered` alone fails at the definition with no instance: {diagnostics:?}"
    );
}

#[test]
fn r084_unroll_for_copies_and_compile_time_arms_resolve_per_instance() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Small := struct {
    low: u8;
    high: u16;
};

const Labelled := struct {
    count: u32;
    label: String;
};

const field_sum := fn(value: $T) -> u64
requires T: Structure
{
    let mut total: u64 = 0;
    unroll for field in meta.fields(T) {
        total += u64.(meta.field_get(value, field));
    }
    return total;
};

const describe := fn(value: u8) -> u64 {
    return 8;
};

const width := fn(value: $T) -> u64
requires T: Ordered
{
    if T == u8 {
        return describe(value);
    }
    return 0;
};

const main := fn() {
    let small: Small = .{ low = 1, high = 2 };
    let labelled: Labelled = .{ count = 3, label = "three" };
    let three := field_sum(small);
    let broken := field_sum(labelled);
    let eight := width(small.low);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "total += u64.(")])),
        "in bodies whose shapes make the definition check final, only the `label` copy of the `Labelled` instance \
         fails, and the `T == u8` arm resolves `describe(value)` to `describe(u8)` for the `u8` instance: \
         {diagnostics:?}"
    );
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("Labelled"), "the error names the instance: {text}");
    assert!(!text.contains("Small"), "the `Small` instance checks: {text}");
}

#[test]
fn r154_predicate_on_a_literal_is_checked_while_compiling() {
    let source = r#"scope main;

const Celsius := distinct s32 requires value <= 100;

const value: u8 = 1;
const Small := distinct u8 requires value < 4;

const readings := fn() {
    let boiling: Celsius = 100;
    let converted := Celsius.(200);
    let assigned: Celsius = 200;
    let three: Small = 3;
    let five: Small = 5;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let converted"),
        source_line_of(source, "let assigned"),
        source_line_of(source, "let five"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "each literal the predicate rejects is one error, `value` shadowing the constant: {diagnostics:?}"
    );
    for diagnostic in &diagnostics[..2] {
        assert!(diagnostic_text(diagnostic).contains("value <= 100"), "the error names the clause: {diagnostic:?}");
    }
    assert!(diagnostic_text(&diagnostics[2]).contains("value < 4"), "the error names the clause: {diagnostics:?}");
}

#[test]
fn r154_predicate_never_over_mut_and_no_range_or_failing_zero() {
    let views = r#"scope main;

const Cursor := distinct *mut u8 requires true;
const Window := distinct Slice(*mut u8) requires true;
const Sorted := distinct Slice(*u8) requires true;
"#;
    let (code, diagnostics) = checked(views);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(views, "const Cursor"), source_line_of(views, "const Window")])),
        "a predicate over a `*mut` or a writing view is one error at the declaration, one over a read-only view \
         checks: {diagnostics:?}"
    );
    let source = r#"scope main;

const meta := scope "std/meta";

const Score := distinct u8 requires value <= 10;
const Positive := distinct u8 requires value > 0;

const Holder := struct {
    positive: Positive;
};

const uses := fn() {
    let zero := meta.zero(Score);
    let empty := meta.zero(Positive);
    let defaulted := meta.default(Positive);
    let held := meta.zero(Holder);
    for score in Score.(0)..Score.(10) {
    }
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let empty"),
        source_line_of(source, "let defaulted"),
        source_line_of(source, "let held"),
        source_line_of(source, "for score"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a zero or default the clause rejects, of the type or of a type holding it, fails at the use, and a \
         predicated type has no range: {diagnostics:?}"
    );
}

#[test]
fn r154_checked_constructor_converts_in_any_module() {
    let platform = platform_with_std(Seed(0));
    let score =
        b"scope score;\n\npub const Score := distinct u8 requires value <= 10;\npub const Plain := distinct u8;\n";
    platform.files.write(Path::new("/project/score.nl"), score).expect("the simulated file system writes");
    let source = r#"scope main;

const score := scope "score";

const conversions := fn(raw: u8) {
    let checked := score.Score.(raw);
    let plain := score.Plain.(raw);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "let plain")])),
        "a predicated type converts a run time value outside its module, a plain distinct only inside it: \
         {diagnostics:?}"
    );
}

#[test]
fn r221_parentheses_hold_parameters_and_brackets_captures() {
    let source = r#"scope main;

const Pair := struct(T: type) {
    first: T;
    second: T;
};

const Choice := union(T: type) {
    left: T;
    right: T;
};

const Meters := distinct(T: type) T;

const Tally := struct {
    hits: u32;
    misses: u32;
};

const brackets := fn(pair: Pair(u32), choice: Choice(u8), length: Meters(u64)) -> u32 {
    let total := [pair] {
        pair.first + pair.second
    };
    return total;
};

const count_above := fn(values: u32[4], $test: fn(value: u32) -> b8) -> u32 {
    let mut count: u32 = 0;
    for value in values {
        if test(value) {
            count += 1;
        }
    }
    return count;
};

const captured := fn(values: u32[4], threshold: u32) -> u32 {
    return count_above(values, fn[threshold](value: u32) -> b8 {
        return value > threshold;
    });
};

const first_even := fn(values: u32[4], tally: *mut Tally) -> ?u32 {
    defer(.error) tally.misses += 1;
    defer(.success) tally.hits += 1;
    for value in values {
        if value % 2 == 0 {
            return value;
        }
    }
    return .none;
};

const indexed := fn(values: u32[2]) -> u32 {
    return values[0];
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`()` holds every parameter list, `defer`'s included, `fn[captures](parameters)` takes both lists, `[pair]` \
         opens a block's capture list and `values[0]` indexes: {diagnostics:?}"
    );
    let spaced = "scope main;\n\nconst spaced := fn(values: u32[2]) -> u32 {\n    return values [0];\n};\n";
    let (code, diagnostics) = checked(spaced);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(spaced, "values [0]")])),
        "a `[` after a space opens a capture list, never the index `values[0]` is: {diagnostics:?}"
    );
}

#[test]
fn r240_clause_is_one_pure_conjunction() {
    let source = r#"scope main;

const Counter := struct {
    hits: u32;
};

const touch := fn(counter: *mut Counter) -> b8 {
    counter.hits = counter.hits + 1;
    return true;
};

const either := fn(left: u32, right: u32) -> u32
requires left > 0 or right > 0
{
    return left;
};

const grouped := fn(left: u32, right: u32) -> u32
requires (left > 0 or right > 0) and left < 100
{
    return left;
};

const guarded := fn(counter: *mut Counter) -> u32
requires touch(counter)
{
    return counter.hits;
};

const decided_at_run_time := fn() -> u32 {
    let mut health: u32 = 150 requires health <= 100;
    return health;
};

#context.State
const Clicks := struct {
    clicks: u32 = 0;
};

const clicked := fn() -> b8 {
    context.state.clicks += 1;
    return true;
};

const counted := fn(value: u32) -> u32
requires clicked()
{
    return value;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "requires left > 0 or right > 0"),
        source_line_of(source, "requires touch(counter)"),
        source_line_of(source, "requires clicked()"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "an `or` outside parentheses, a clause taking a `*mut` and one writing the context are errors, and an entry \
         reading a variable is left to run time: {diagnostics:?}"
    );
}

#[test]
fn r240_mut_borrow_of_a_clause_read_place_only_as_call_argument() {
    let source = r#"scope main;

const Stock := struct {
    count: u32;
    capacity: u32;
} requires count <= capacity;

const heal := fn(health: *mut u32) {
    *health = 100;
};

const fill := fn(count: *mut u32) {
    *count = 1;
};

const borrows := fn() {
    let mut health: u32 = 100 requires health <= 100;
    heal(&mut health);
    let held := &mut health;
    let mut stock: Stock = .{ count = 1, capacity = 4 };
    fill(&mut stock.count);
    let field := &mut stock.count;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let held"), source_line_of(source, "let field")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`&mut` of a clause's variable or of a field its struct's clause reads stands only as a call argument: \
         {diagnostics:?}"
    );
}

#[test]
fn r240_scope_parameter_clause_fails_at_the_import_that_sets_it() {
    let platform = platform_with_std(Seed(0));
    let job = b"scope job(workers_max: u64 = 8) requires workers_max > 0;\n\npub const workers := fn() -> u64 {\n    return workers_max;\n};\n";
    platform.files.write(Path::new("/project/job.nl"), job).expect("the simulated file system writes");
    let source = r#"scope main;

const defaulted := scope "job"(.{});
const four := scope "job"(.{ workers_max = 4 });
const none := scope "job"(.{ workers_max = 0 });

const main := fn() {
    let eight := defaulted.workers();
    let counted := four.workers();
};
"#;
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "const none")])),
        "the clause holds for the default and for 4, and fails at the import setting 0: {diagnostics:?}"
    );
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("workers_max > 0"), "the error names the entry: {text}");
}

#[test]
fn r240_function_clause_stands_between_signature_and_body() {
    let source = r#"scope main;

const early := fn(value: u32) -> u32
requires value > 0
{
    return value;
};

const late := fn(value: u32) -> u32 {
    return value;
} requires value > 0;
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "} requires value > 0")])),
        "a function's clause trailing its body is an error: {diagnostics:?}"
    );
}

#[test]
fn r240_assert_condition_is_pure() {
    let source = r#"scope main;

const Counter := struct {
    hits: u32;
};

const touch := fn(counter: *mut Counter) -> b8 {
    counter.hits = counter.hits + 1;
    return true;
};

const asserts := fn(counter: *mut Counter) {
    assert counter.hits < 100;
    assert touch(counter);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "assert touch(counter)")])),
        "an `assert` whose condition takes a `*mut` is an error: {diagnostics:?}"
    );
}

#[test]
fn r067_recursion_and_unbounded_loops_warn_unless_limited() {
    let unbounded = r#"scope main;

const countdown := fn(remaining: u32) -> u32 {
    if remaining == 0 {
        return 0;
    }
    return countdown(remaining - 1) + 1;
};

const spin := fn() {
    let mut running: b8 = true;
    while running {
        running = false;
    }
    loop {
        break;
    }
};
"#;
    let (code, diagnostics) = checked(unbounded);
    assert_eq!(code, 0, "warnings compile: {diagnostics:?}");
    let lines = severity_lines(&diagnostics);
    assert_eq!(lines.len(), 3, "the recursion, the `while` and the `loop` each warn once: {diagnostics:?}");
    assert!(lines.iter().all(|(severity, _)| severity == "warning"), "{diagnostics:?}");
    for needle in ["while running", "loop {"] {
        let line = Some(source_line_of(unbounded, needle));
        assert!(lines.iter().any(|(_, at)| *at == line), "a warning stands at `{needle}` as written: {diagnostics:?}");
    }
    let recursion =
        [Some(source_line_of(unbounded, "const countdown")), Some(source_line_of(unbounded, "return countdown("))];
    assert_eq!(
        lines.iter().filter(|(_, at)| recursion.contains(at)).count(),
        1,
        "the recursion's warning stands at `countdown`'s declaration or its recursive call: {diagnostics:?}"
    );
    let bounded = r#"scope main;

const countdown := fn(remaining: u32) -> u32
limit depth 8
{
    if remaining == 0 {
        return 0;
    }
    return countdown(remaining - 1) + 1;
};

const descend := fn(remaining: u32) -> u32
requires remaining < 100 and remaining != 50
limit depth 100
{
    if remaining == 0 {
        return 0;
    }
    return descend(remaining - 1) + 1;
};

const twice := fn(remaining: u32) -> u32
limit depth 8 and calls 1000
{
    if remaining == 0 {
        return 0;
    }
    return twice(remaining - 1) + 1;
};

const forever := fn(remaining: u32) -> u32
limit none
{
    if remaining == 0 {
        return 0;
    }
    return forever(remaining - 1) + 1;
};

const spin := fn() {
    let mut running: b8 = true;
    while running limit iterations 4 {
        running = false;
    }
    loop limit none {
        break;
    }
};
"#;
    let (code, diagnostics) = checked(bounded);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a bound or `limit none` marks each place, entries join with `and`, and `limit` stands on the line after \
         `requires`: {diagnostics:?}"
    );
}

#[test]
fn r311_parameters_take_only_keyable_values() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Pointed := struct(target: *u8) {
    count: u64;
};

const Boxed := struct(value: meta.Any) {
    count: u64;
};

const Filter := struct(cutoff: f32) {
    gain: f32;
};

const Label := struct(name: String) {
    width: u32;
};

const Mode := enum u8 {
    fast;
    slow;
};

const Range := struct {
    low: u32;
    high: u32;
};

const geometry := scope {
    pub const unit := fn() -> u64 {
        return 1;
    };
};

const step := fn(value: u64) -> u64 {
    return value + 1;
};

const ByMode := struct(mode: Mode) {
    count: u64;
};

const ByFlag := struct(flag: b8) {
    count: u64;
};

const ByLetter := struct(letter: char) {
    count: u64;
};

const ByScope := struct(shapes: scope) {
    count: u64;
};

const ByFunction := struct(advance: fn(value: u64) -> u64) {
    count: u64;
};

const ByRange := struct(range: Range) {
    count: u64;
};

const ByPair := struct(pair: (u32, u32)) {
    count: u64;
};

const BySizes := struct(sizes: u32[2]) {
    count: u64;
};

const uses := fn() {
    let mode: ByMode(.fast) = .{ count = 1 };
    let flag: ByFlag(true) = .{ count = 1 };
    let letter: ByLetter('a') = .{ count = 1 };
    let scoped: ByScope(geometry) = .{ count = 1 };
    let advanced: ByFunction(step) = .{ count = 1 };
    let ranged: ByRange(.{ low = 1, high = 2 }) = .{ count = 1 };
    let paired: ByPair((1, 2)) = .{ count = 1 };
    let sized: BySizes(.{ 1, 2 }) = .{ count = 1 };
    let filtered: Filter(0.5) = .{ gain = 1.0 };
    let labelled: Label("ok") = .{ width = 2 };
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected =
        errors_at(&[source_line_of(source, "struct(target: *u8)"), source_line_of(source, "struct(value: meta.Any)")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a raw pointer and a `meta.Any` parameter are errors at the declaration, and an enum, `b8`, `char`, \
         `scope`, a function by its declaration, a float, a `String`, and a struct, tuple and array of keyable \
         values each key a type: {diagnostics:?}"
    );
}

#[test]
fn r311_float_and_string_arguments_key_by_content_and_bits() {
    let source = r#"scope main;

const Filter := struct(cutoff: f32) {
    gain: f32;
};

const Label := struct(name: String) {
    width: u32;
};

const ZERO: f32 = 0.0;
const NAN_POSITIVE: f32 = ZERO / ZERO;
const NAN_NEGATIVE: f32 = -NAN_POSITIVE;

const identities := fn() {
    let zero: Filter(0.0) = .{ gain = 1.0 };
    let same: Filter(0.0) = zero;
    let negative: Filter(-0.0) = zero;
    let quiet: Filter(NAN_POSITIVE) = .{ gain = 1.0 };
    let signed: Filter(NAN_NEGATIVE) = quiet;
    let named: Label("ok") = .{ width = 2 };
    let renamed: Label("ok") = named;
    let other: Label("no") = named;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let negative"), source_line_of(source, "let other")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`Filter(0.0)` and `Filter(-0.0)` are two types, two NaNs of different sign bits one, equal strings one: \
         {diagnostics:?}"
    );
}

#[test]
fn r311_function_arguments_key_by_declaration_and_instance() {
    let source = r#"scope main;

const identity := fn(value: $T) -> T {
    return value;
};

const step := fn(value: u64) -> u64 {
    return value + 1;
};

const ByFunction := struct(advance: fn(value: u64) -> u64) {
    count: u64;
};

const ByUnary := struct(T: type, advance: fn(value: T) -> T) {
    count: u64;
};

const identities := fn() {
    let kept: ByFunction(identity) = .{ count = 1 };
    let same: ByFunction(identity) = kept;
    let stepped: ByFunction(step) = kept;
    let wide: ByUnary(u64, identity) = .{ count = 1 };
    let again: ByUnary(u64, identity) = wide;
    let narrow: ByUnary(u32, identity) = wide;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let stepped"), source_line_of(source, "let narrow")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a generic function's instance keys a type as a plain function does: one instance one type, another \
         declaration or another instance of `identity` another type: {diagnostics:?}"
    );
}

/// Holds that `diagnostic` is its code's golden, R-145: `tests/diagnostics/<code>.nl` holds `source`, and checking it
/// `-format human`, as `tests/diagnostics.rs` renders every golden, gives `<code>.expected` byte for byte. The code is
/// allocated at first use, R-145, so the gate cannot name the file's text ahead of it; what the rendering must hold is
/// stated here instead: one error, its `-->` line at `line` of the golden, naming the depth `64` and the growing
/// argument `Element[2]`.
fn depth_error_matches_its_golden(diagnostic: &serde_json::Value, source: &str, line: u64) {
    let code = diagnostic["code"].as_str().expect("the diagnostic has a code");
    let files = RealFileSystem::new();
    let golden = Path::new("tests/diagnostics").join(format!("{code}.nl"));
    let golden_source = files.read(&golden).unwrap_or_else(|_| panic!("{} holds the golden", golden.display()));
    assert_eq!(String::from_utf8_lossy(&golden_source), source, "the golden of {code} is this program");
    let expected = files.read(&golden.with_extension("expected")).unwrap_or_default();
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(&golden, source.as_bytes()).expect("the simulated file system writes");
    let path = golden.to_string_lossy().into_owned();
    cli::run(&["check".to_owned(), path.clone(), "-format".to_owned(), "human".to_owned()], &platform);
    let rendered = String::from_utf8_lossy(&console.output()).into_owned();
    assert_eq!(rendered, String::from_utf8_lossy(&expected), "the depth error renders as its golden");
    let head = format!("error[{code}]: ");
    assert_eq!(rendered.matches("error[").count(), 1, "the golden renders one error: {rendered}");
    assert!(rendered.starts_with(&head), "the golden opens with its error: {rendered}");
    assert!(
        rendered.contains(&format!(" --> {path}:{line}:")),
        "the error points at the growing argument's line: {rendered}"
    );
    assert!(
        rendered.contains("64") && rendered.contains("Element[2]"),
        "the rendering names the depth 64 and the growing argument `Element[2]`: {rendered}"
    );
}

#[test]
fn r311_instantiation_nests_at_most_64_unless_limit_depth_raises_it() {
    let growing = r#"scope main;

const Nested := struct(Element: type) {
    inner: ?*Nested(Element[2]);
};

const deep := fn() {
    let nested: Nested(u8) = .{ inner = .none };
};
"#;
    let (code, diagnostics) = checked(growing);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(growing, "inner: ?*Nested(Element[2])")])),
        "polymorphic recursion is one error at the growing argument: {diagnostics:?}"
    );
    let text = diagnostic_text(&diagnostics[0]);
    assert!(
        text.contains("64") && text.contains("Element[2]"),
        "the error names the depth and the growing argument: {text}"
    );
    depth_error_matches_its_golden(&diagnostics[0], growing, source_line_of(growing, "inner: ?*Nested(Element[2])"));
    let limited = growing.replace("};\n\nconst deep", "} limit depth 12;\n\nconst deep");
    let (code, diagnostics) = checked(&limited);
    assert_eq!((code, diagnostics.len()), (1, 1), "the lowered bound fails the same way: {diagnostics:?}");
    let text = diagnostic_text(&diagnostics[0]);
    assert!(
        text.contains("12") && !text.contains("64") && text.contains("Element[2]"),
        "`limit depth 12` sets the bound the error names: {text}"
    );
}

#[test]
fn r311_error_inside_an_instance_names_innermost_four_and_outermost() {
    let source = r#"scope main;

const level_one := fn(value: $T) -> T {
    return level_two(value);
};

const level_two := fn(value: $T) -> T {
    return level_three(value);
};

const level_three := fn(value: $T) -> T {
    return level_four(value);
};

const level_four := fn(value: $T) -> T {
    return level_five(value);
};

const level_five := fn(value: $T) -> T {
    return level_six(value);
};

const level_six := fn(value: $T) -> T {
    return value + value;
};

const main := fn() {
    let text := level_one("text");
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "return value + value")])),
        "the error is found inside the innermost instance: {diagnostics:?}"
    );
    let notes: Vec<String> = diagnostics[0]["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|note| note["text"].as_str().map(str::to_owned))
        .filter(|text| text.contains("level_"))
        .collect();
    assert_eq!(notes.len(), 5, "one instantiation note each for the innermost four and the outermost: {notes:?}");
    let mut instances: Vec<String> = notes
        .iter()
        .map(|note| {
            let start = note.find("level_").expect("the note names a level");
            note[start..]
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect()
        })
        .collect();
    instances.sort();
    assert_eq!(
        instances,
        ["level_five", "level_four", "level_one", "level_six", "level_three"],
        "each note names, first, one instance of the innermost four and the outermost, and none `level_two`'s, which \
         lies between: {notes:?}"
    );
}

/// The declarations of the identity case: type constructors over float, string and slice arguments and functions
/// whose signatures hold their instances; the last is the edit's target.
const IDENTITY_DECLARATIONS: &[&str] = &[
    "const Filter := struct(cutoff: f32) {\n    gain: f32;\n};\n",
    "const Label := struct(name: String) {\n    width: u32;\n};\n",
    "const Window := struct(sizes: Slice(*u32)) {\n    count: u32;\n};\n",
    "const low := fn(filter: Filter(0.25)) -> f32 {\n    return filter.gain;\n};\n",
    "const zero := fn(filter: Filter(0.0)) -> f32 {\n    return filter.gain;\n};\n",
    "const negative_zero := fn(filter: Filter(-0.0)) -> f32 {\n    return filter.gain;\n};\n",
    "const named := fn(label: Label(\"ok\")) -> u32 {\n    return label.width;\n};\n",
    "const windowed := fn(window: Window(.{ 1, 2 })) -> u32 {\n    return window.count;\n};\n",
    "const main := fn() {\n    let a := low(.{ gain = 1.0 });\n    let b := zero(.{ gain = 1.0 });\n    let c := negative_zero(.{ gain = 1.0 });\n    let d := named(.{ width = 2 });\n    let e := windowed(.{ count = 3 });\n    let f := unrelated();\n};\n",
    "const unrelated := fn() -> u32 {\n    return 1;\n};\n",
];

/// The stable symbols of every function `nya check -compiler_dump codegen` lowers from `source`, written over
/// `SOURCE_PATH` on `platform`: a check after an earlier one on the same platform is a warm revision of that project,
/// reading the types, signatures and constants the earlier run cached under its `out/cache/`, R-017, R-289. The dump
/// prints the lowered `Module::items`, which `check` joins to its dump stages once it lowers, PROJECT_SPEC's week-4
/// backend decision; no TargetMachine is made for it.
fn codegen_symbols(platform: &Platform, source: &str) -> Result<std::collections::BTreeSet<String>, String> {
    let (_, code, events) = check_events(platform, source.as_bytes(), &["-compiler_dump", "codegen"]);
    if code != 0 {
        return Err(format!("nya check exits {code}: {events:?}"));
    }
    Ok(events
        .iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "codegen")
        .filter_map(|event| event["function"].as_str().map(str::to_owned))
        .collect())
}

/// Each seed checks a shuffle of the declarations, then, on the same platform, the same shuffle with `unrelated`'s body
/// edited: the second check is the incremental revision after an edit elsewhere, and both give the baseline's symbols.
#[test]
fn r311_type_identity_unchanged_by_shuffle_and_edit_for_10000_seeds() {
    let platform = platform_with_std(Seed(0));
    let baseline = format!("scope main;\n\n{}", IDENTITY_DECLARATIONS.join("\n"));
    let expected = codegen_symbols(&platform, &baseline).expect("the identity case checks");
    for name in ["main.low(", "main.zero(", "main.negative_zero(", "main.named(", "main.windowed("] {
        assert_eq!(
            expected.iter().filter(|symbol| symbol.starts_with(name)).count(),
            1,
            "one symbol for `{name}`: {expected:?}"
        );
    }
    let test =
        SeededTest::new("frontend", "check::r311_type_identity_unchanged_by_shuffle_and_edit_for_10000_seeds", 10_000);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut declarations: Vec<String> = IDENTITY_DECLARATIONS.iter().map(|text| (*text).to_owned()).collect();
        for index in (1..declarations.len()).rev() {
            let other = random.below(index as u64 + 1) as usize;
            declarations.swap(index, other);
        }
        let shuffled = format!("scope main;\n\n{}", declarations.join("\n"));
        let symbols = codegen_symbols(&platform, &shuffled)?;
        if symbols != expected {
            return Err(format!("the shuffle moved the symbols: {symbols:?} against {expected:?}"));
        }
        let unrelated = declarations
            .iter()
            .position(|text| text.starts_with("const unrelated"))
            .ok_or("the case holds `unrelated`")?;
        declarations[unrelated] =
            format!("const unrelated := fn() -> u32 {{\n    return {};\n}};\n", 2 + random.below(1000));
        let edited = format!("scope main;\n\n{}", declarations.join("\n"));
        let symbols = codegen_symbols(&platform, &edited)?;
        if symbols != expected {
            return Err(format!("the edit elsewhere moved the symbols: {symbols:?} against {expected:?}"));
        }
        Ok(())
    });
}

#[test]
fn r374_underscore_leaves_a_parameter_open_as_a_constructor() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Pair := struct(A: type, B: type) {
    first: A;
    second: B;
};

const WithCount := Pair(_, u64);
const Both := Pair(_, _);

const Lift := fn(M: fn(T: type) -> type, A: type) -> type {
    return M(A);
};

const rewrapped := fn(value: $M($A)) -> M(u16) {
    return meta.zero(M(u16));
};

const payload := fn(value: $M($A)) -> A {
    return meta.zero(A);
};

const sections := fn(pair: Pair(u8, u64)) {
    let counted: WithCount(u8) = pair;
    let applied: Pair(_, u64)(u8) = pair;
    let both: Both(u8, u64) = pair;
    let lifted: Lift(WithCount, u8) = pair;
    let swapped: Both(u64, u8) = pair;
    let unary: Lift(Both, u8) = pair;
    let wide: Pair(u16, u64) = rewrapped(pair);
    let narrow: Pair(u16, u8) = rewrapped(pair);
    let first: u8 = payload(pair);
    let second: s8 = payload(pair);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let swapped"),
        source_line_of(source, "let unary"),
        source_line_of(source, "let narrow"),
        source_line_of(source, "let second"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a section applies as its constructor, two `_` keep their order, a two-parameter section is no \
         `fn(T: type) -> type`, and `$M($A)` over a `Pair(u8, u64)` binds `M` to `Pair(_, u64)` and `A` to the \
         first `type` parameter, `u8`: {diagnostics:?}"
    );
}

#[test]
fn r374_section_leaves_a_later_or_a_type_parameter_open_beside_values() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Pair := struct(A: type, B: type) {
    first: A;
    second: B;
};

const Stack := struct(T: type, capacity: u64) {
    count: u64;
    top: T;
};

const Trailing := Pair(u8, _);
const Four := Stack(_, 4);

const rewrapped := fn(value: $M($A)) -> M(u16) {
    return meta.zero(M(u16));
};

const payload := fn(value: $M($A)) -> A {
    return meta.zero(A);
};

const sections := fn(pair: Pair(u8, u64), stack: Stack(u32, 4)) {
    let trailing: Trailing(u64) = pair;
    let applied: Pair(u8, _)(u64) = pair;
    let mismatched: Pair(u8, _)(u8) = pair;
    let four: Four(u32) = stack;
    let direct: Stack(_, 4)(u32) = stack;
    let eight: Stack(_, 8)(u32) = stack;
    let top: u32 = payload(stack);
    let wrong_top: s32 = payload(stack);
    let widened: Stack(u16, 4) = rewrapped(stack);
    let resized: Stack(u16, 8) = rewrapped(stack);
    let first: u8 = payload(pair);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let mismatched"),
        source_line_of(source, "let eight"),
        source_line_of(source, "let wrong_top"),
        source_line_of(source, "let resized"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`Pair(u8, _)(u64)` is `Pair(u8, u64)`, `Stack(_, 4)(u32)` is `Stack(u32, 4)`, and `$M($A)` over a \
         `Stack(u32, 4)` binds `A` to its one `type` parameter, `u32`, and `M` to `Stack(_, 4)`: {diagnostics:?}"
    );
}

// ------------------------------------------------------------------------------------------------------ P5's gate

#[test]
fn r053_a_literal_sees_only_its_capture_list_and_writes_only_mut_captures() {
    let apply = "scope main;\n\nconst apply := fn(value: u32, $transform: fn(item: u32) -> u32) -> u32 {\n    return transform(value);\n};\n\n";
    let uncaptured = format!(
        "{apply}const shifted := fn(value: u32) -> u32 {{\n    let offset: u32 = 4;\n    return apply(value, fn(item) item + offset);\n}};\n"
    );
    assert_eq!(crate::check_source(uncaptured.as_bytes()).error_lines(), [9], "`offset` is not in the capture list");
    let captured = format!(
        "{apply}const shifted := fn(value: u32) -> u32 {{\n    let offset: u32 = 4;\n    return apply(value, fn[offset](item) item + offset);\n}};\n"
    );
    let outcome = crate::check_source(captured.as_bytes());
    assert_eq!((outcome.code, outcome.error_lines()), (0, vec![]), "a captured local is seen");
    let read_only = format!(
        "{apply}const counted := fn(value: u32) -> u32 {{\n    let mut calls: u32 = 0;\n    calls += 1;\n    let result := apply(value, fn[calls](item) {{ calls += 1; return item; }});\n    return result + calls;\n}};\n"
    );
    assert_eq!(crate::check_source(read_only.as_bytes()).error_lines(), [10], "a capture without `mut` is read-only");
    let writable = format!(
        "{apply}const counted := fn(value: u32) -> u32 {{\n    let mut calls: u32 = 0;\n    calls += 1;\n    let result := apply(value, fn[mut calls](item) {{ calls += 1; return item; }});\n    return result + calls;\n}};\n"
    );
    let outcome = crate::check_source(writable.as_bytes());
    assert_eq!((outcome.code, outcome.error_lines()), (0, vec![]), "a `mut` capture may be written");
}

#[test]
fn r053_a_literal_with_captures_stands_only_as_a_call_argument() {
    let source = b"scope main;

const apply := fn(value: u32, $transform: fn(item: u32) -> u32) -> u32 {
    return transform(value);
};

const scaled := fn(value: u32) -> u32 {
    let factor: u32 = 3;
    let scale := fn[factor](item: u32) -> u32 { return item * factor; };
    return apply(value, fn[factor](item) item * factor);
};
";
    let outcome = crate::check_source(source);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![9]),
        "a capturing literal bound by `let`: {:?}",
        outcome.errors()
    );
}

#[test]
fn r053_a_constants_literal_captures_nothing_and_sees_constants_only() {
    let source = |body: &str| {
        format!(
            "scope main;\n\nconst apply := fn(value: u32, $transform: fn(item: u32) -> u32) -> u32 {{\n    return transform(value);\n}};\n\nconst bound: u32 = 4;\n\nconst shifted := fn(value: u32) -> u32 {{\n    let offset: u32 = 4;\n    const add := fn(item: u32) -> u32 {{ return item + {body}; }};\n    return apply(value, add) + offset;\n}};\n"
        )
    };
    let local = crate::check_source(source("offset").as_bytes());
    assert_eq!(
        (local.code, local.error_lines()),
        (1, vec![11]),
        "a constant's literal reads the enclosing local `offset`: {:?}",
        local.errors()
    );
    let constant = crate::check_source(source("bound").as_bytes());
    assert_eq!(
        (constant.code, constant.error_lines()),
        (0, vec![]),
        "a constant's literal reads a constant: {:?}",
        constant.errors()
    );
}

#[test]
fn r053_captures_read_and_write_the_callers_locals_through_dollar_and_closure_parameters() {
    let source = b"scope main;

const io := scope \"std/io\";

const each_compile_time := fn($visit: fn(item: u32)) {
    visit(1);
    visit(2);
};

const each_run_time := fn(visit: fn(item: u32)) {
    visit(10);
    visit(20);
};

const main := fn() {
    let step: u32 = 3;
    let mut total: u32 = 0;
    each_compile_time(fn[step, mut total](item) { total += item * step; });
    io.println(f\"{total}\");
    each_run_time(fn[mut total](item) { total += item; });
    io.println(f\"{total}\");
    each_run_time(fn[step](item) { io.println(f\"{step + item}\"); });
};
";
    let outcome = crate::run_source("r053_captures", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "9\n39\n13\n23\n"), "{:?}", outcome.errors());
}

#[test]
fn r066_a_capture_block_sees_only_its_list_and_constants_and_writes_only_mut_captures() {
    let block = |list: &str| {
        format!(
            "scope main;\n\nconst bound: u64 = 10;\n\nconst summed := fn(count: u64) -> u64 {{\n    let mut total: u64 = 0;\n    let step: u64 = 2;\n    {list} {{\n        total += count * step + bound;\n    }}\n    return total;\n}};\n"
        )
    };
    let unlisted = crate::check_source(block("[count, mut total]").as_bytes());
    assert_eq!((unlisted.code, unlisted.error_lines()), (1, vec![9]), "`step` is not listed: {:?}", unlisted.errors());
    let read_only = crate::check_source(block("[count, total, step]").as_bytes());
    assert_eq!((read_only.code, read_only.error_lines()), (1, vec![9]), "`total` is listed without `mut`");
    let listed = crate::check_source(block("[count, mut total, step]").as_bytes());
    assert_eq!((listed.code, listed.error_lines()), (0, vec![]), "listed locals and a constant: {:?}", listed.errors());
    let bare = crate::check_source(block("").as_bytes());
    assert_eq!((bare.code, bare.error_lines()), (0, vec![]), "a bare block sees every local: {:?}", bare.errors());
}

#[test]
fn r066_a_capture_block_has_its_last_value_and_return_break_and_continue_act_on_the_enclosing_function_and_loop() {
    let source = b"scope main;

const io := scope \"std/io\";

const first_square_above := fn(threshold: u64) -> u64 {
    let count: u64 = 10;
    for index in 0..count {
        [index, threshold] {
            if index * index > threshold {
                return index;
            }
        }
    }
    return 0;
};

const steps_before := fn(stop: u64) -> u64 {
    let count: u64 = 10;
    let mut taken: u64 = 0;
    for index in 0..count {
        [index, stop, mut taken] {
            if index == stop {
                break;
            }
            taken += 1;
        }
    }
    return taken;
};

const odd_sum := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    for index in 0..count {
        [index, mut total] {
            if index % 2 == 0 {
                continue;
            }
            total += index;
        }
    }
    return total;
};

const main := fn() {
    let count: u64 = 4;
    let mut total: u64 = 0;
    let doubled := [count, mut total] {
        for index in 0..count {
            total += index;
        }
        total * 2
    };
    io.println(f\"{total} {doubled}\");
    io.println(f\"{first_square_above(10)} {steps_before(3)} {odd_sum(6)}\");
};
";
    let outcome = crate::run_source("r066_capture_block", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "6 12\n4 3 9\n"), "{:?}", outcome.errors());
}

/// A capture block free of `return`, `break` and `continue` at lines 4 to 6, zero based, and one holding a `return` at
/// lines 11 to 15.
const EXTRACTED: &str = "scope main;\n\nconst summed := fn(count: u64) -> u64 {\n    let mut total: u64 = 0;\n    [count, mut total] {\n        total += count * 2;\n    }\n    return total;\n};\n\nconst found := fn(count: u64) -> u64 {\n    [count] {\n        if count > 3 {\n            return count;\n        }\n    }\n    return 0;\n};\n";
const EXTRACTED_URI: &str = "file:///project/main.nl";

#[test]
fn r066_the_language_server_moves_a_capture_block_without_control_flow_out_into_a_function() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, EXTRACTED.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "both capture blocks check: {diagnostics:?}");
    let range = |first: u32, last: u32| serde_json::json!({"start": {"line": first, "character": 4}, "end": {"line": last, "character": 5}});
    let messages = [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"processId": null, "rootUri": "file:///project", "capabilities": {}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": EXTRACTED_URI, "languageId": "nya", "version": 1, "text": EXTRACTED}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/codeAction", "params": {"textDocument": {"uri": EXTRACTED_URI}, "range": range(4, 6), "context": {"diagnostics": []}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/codeAction", "params": {"textDocument": {"uri": EXTRACTED_URI}, "range": range(11, 15), "context": {"diagnostics": []}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown"}),
        serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    ];
    let input: Vec<u8> = messages.iter().flat_map(crate::lsp_frame).collect();
    let console = Arc::new(SimulatedConsole::with_input(input));
    let session = Platform { console: console.clone(), ..platform };
    assert_eq!(cli::run(&["lsp".to_owned()], &session), 0, "the session ends with `shutdown` and `exit`");
    let replies = crate::lsp_messages(&console.output());
    // The texts an answer's actions insert into the open file, one entry per action that declares a function.
    let extractions = |id: u64| -> Vec<String> {
        let reply = replies.iter().find(|message| message["id"] == id).expect("the code action request is answered");
        let actions = reply["result"].as_array().unwrap_or_else(|| panic!("the reply lists code actions: {reply}"));
        actions
            .iter()
            .map(|action| {
                let edits = action["edit"]["changes"][EXTRACTED_URI].as_array().cloned().unwrap_or_default();
                edits.iter().filter_map(|edit| edit["newText"].as_str()).collect::<Vec<_>>().concat()
            })
            .filter(|text| text.contains(":= fn("))
            .collect()
    };
    let offered = extractions(2);
    assert_eq!(offered.len(), 1, "one extraction is offered for the block without control flow: {offered:?}");
    assert!(
        offered[0].contains("fn(count: u64, total: *mut u64)"),
        "each capture becomes a parameter, the `mut` one a `*mut`: {offered:?}"
    );
    assert_eq!(extractions(3), Vec::<String>::new(), "a block holding `return` is not offered");
}

#[test]
fn r083_two_tables_give_two_types_and_one_table_one() {
    let source = b"scope main;

const Order := struct {
    less: fn(left: u32, right: u32) -> b8;
};

const Ranked := struct(order: Order) {
    best: u32 = 0;
};

const ascending: Order = .{ less = fn(left, right) left < right };
const descending: Order = .{ less = fn(left, right) left > right };

const keep := fn(ranked: Ranked(ascending)) -> u32 {
    return ranked.best;
};

const total := fn() -> u32 {
    let low: Ranked(ascending) = .{};
    let high: Ranked(descending) = .{};
    return keep(low) + keep(high);
};
";
    let outcome = crate::check_source(source);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![21]),
        "a descending table for an ascending one: {:?}",
        outcome.errors()
    );
}

#[test]
fn r083_a_type_built_around_a_table_calls_that_tables_functions() {
    let source = b"scope main;

const io := scope \"std/io\";

const Order := struct {
    less: fn(left: u32, right: u32) -> b8;
};

const Ranked := struct(order: Order) {
    best: u32 = 0;
};

const Ranked.pick := fn(ranked: *Ranked($order), left: u32, right: u32) -> u32 {
    if order.less(left, right) {
        return left;
    }
    return right + ranked.best;
};

const ascending: Order = .{ less = fn(left, right) left < right };
const descending: Order = .{ less = fn(left, right) left > right };

const main := fn() {
    let low: Ranked(ascending) = .{};
    let high: Ranked(descending) = .{};
    io.println(f\"{low.pick(3, 5)} {high.pick(3, 5)}\");
};
";
    let outcome = crate::run_source("r083_table", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "3 5\n"), "{:?}", outcome.errors());
}

#[test]
fn r197_a_dead_branch_is_checked_for_names_types_and_signatures() {
    let source = |condition: &str, statement: &str| {
        format!(
            "scope main;\n\nconst .{{ build, io }} := scope \"std\";\n\nconst main := fn() {{\n    if {condition} {{\n        {statement}\n    }}\n    io.println(\"linux\");\n}};\n\nconst attach := fn(handle: u32) -> u32 {{\n    return handle;\n}};\n"
        )
    };
    let dead = ["build.target.os == .windows", "build.target.os == .android"];
    for condition in dead {
        let mistyped = crate::check_source(source(condition, "let handle: u32 = \"console\";").as_bytes());
        assert_eq!((mistyped.code, mistyped.error_lines()), (1, vec![7]), "a type error under `{condition}`");
        let unknown = crate::check_source(source(condition, "console_open();").as_bytes());
        assert_eq!((unknown.code, unknown.error_lines()), (1, vec![7]), "an unknown name under `{condition}`");
        let arity = crate::check_source(source(condition, "_ = attach(1, 2);").as_bytes());
        assert_eq!((arity.code, arity.error_lines()), (1, vec![7]), "a call against its signature under `{condition}`");
    }
}

#[test]
fn r197_a_dead_branch_runs_no_requires_creates_no_instance_and_expands_no_macro() {
    let source = |condition: &str| {
        format!(
            "scope main;

const .{{ build, io }} := scope \"std\";

const Marker := struct {{
    id: u32 = 0;
}};

const console_attach := fn() -> u64
requires build.target.os == .windows
{{
    return size_of(c_long);
}};

const doubled := fn(value: $T) -> T {{
    return value + value;
}};

const main := fn() {{
    if {condition} {{
        let bytes := console_attach();
        let marker := doubled(Marker.{{}});
        let name: String = \"console\";
        io.println(f\"{{bytes}} {{marker.id}} {{name:x}}\");
    }}
    io.println(\"linux\");
}};
"
        )
    };
    let dead = crate::check_source(source("build.target.os == .windows").as_bytes());
    assert_eq!((dead.code, dead.error_lines()), (0, vec![]), "the Windows side on Linux: {:?}", dead.errors());
    let live = crate::check_source(source("build.target.os == .linux").as_bytes());
    let mut live_lines = live.error_lines();
    live_lines.sort_unstable();
    assert_eq!(
        (live.code, live_lines),
        (1, vec![16, 21, 24]),
        "live on Linux: `Marker + Marker` in the instance's body, the Windows-only `requires` at the call, the hex \
         option on a String at the literal: {:?}",
        live.errors()
    );
    let requires = live.errors().into_iter().find(|(_, line)| *line == 21).map(|(message, _)| message);
    assert!(
        requires.is_some_and(|message| message.contains("build.target.os == .windows")),
        "the failed `requires` names its entry: {:?}",
        live.errors()
    );
}

#[test]
fn r197_a_dead_branch_evaluates_no_constant_used_only_there() {
    let source = |condition: &str| {
        format!(
            "scope main;

const .{{ build, io }} := scope \"std\";

const share := fn(count: u64) -> u64 {{
    return 100 / count;
}};

const console_share := share(0);

const main := fn() {{
    if {condition} {{
        io.println(f\"{{console_share}}\");
    }}
    io.println(\"linux\");
}};
"
        )
    };
    let dead = crate::check_source(source("build.target.os == .windows").as_bytes());
    assert_eq!(
        (dead.code, dead.error_lines()),
        (0, vec![]),
        "a constant only the Windows side uses: {:?}",
        dead.errors()
    );
    let live = crate::check_source(source("build.target.os == .linux").as_bytes());
    let errors = live.errors();
    assert_eq!((live.code, live.error_lines()), (1, vec![9]), "the same constant on a live side: {errors:?}");
    assert!(errors[0].0.contains("division"), "the compile time trap names its kind: {errors:?}");
}

#[test]
fn r197_a_dead_switch_arm_is_checked_and_runs_nothing() {
    let source = |os: &str, statement: &str| {
        format!(
            "scope main;

const .{{ build, io }} := scope \"std\";

const console_attach := fn() -> u64
requires build.target.os == .windows
{{
    return size_of(c_long);
}};

const main := fn() {{
    switch build.target.os {{
        case .{os}: {{
            {statement}
        }};
        case _: {{}};
    }}
    io.println(\"linux\");
}};
"
        )
    };
    let attach = "io.println(f\"{console_attach()}\");";
    let dead = crate::check_source(source("windows", attach).as_bytes());
    assert_eq!((dead.code, dead.error_lines()), (0, vec![]), "the Windows arm on Linux: {:?}", dead.errors());
    let mistyped = crate::check_source(source("windows", "let handle: u32 = \"console\";").as_bytes());
    assert_eq!((mistyped.code, mistyped.error_lines()), (1, vec![14]), "a type error in the dead arm");
    let live = crate::check_source(source("linux", attach).as_bytes());
    assert_eq!(
        (live.code, live.error_lines()),
        (1, vec![14]),
        "the Linux arm runs the Windows-only `requires`: {:?}",
        live.errors()
    );
}

#[test]
fn r197_an_unroll_for_copy_drops_its_if_let_over_a_compile_time_none_unchecked() {
    let source = |name_tag: &str| {
        format!(
            "scope main;

const .{{ io, math, meta }} := scope \"std\";

const Bounds := struct {{
    minimum: u32;
    maximum: u32;
}};

const Settings := struct {{
    #Bounds.{{ minimum = 1, maximum = 9 }}
    volume: u32 = 20;
{name_tag}
    name: String = \"player\";
}};

const Settings.clamp := fn(settings: *mut Settings) {{
    unroll for field in meta.fields(Settings) {{
        if let .some(range) := meta.tag_find(field, Bounds) {{
            let value := meta.field_get(*settings, field);
            meta.field_set(settings, field, math.clamp(value, range.minimum..=range.maximum));
        }}
    }}
}};

const main := fn() {{
    let mut settings := Settings.{{}};
    settings.clamp();
    io.println(f\"{{settings.volume}} {{settings.name}}\");
}};
"
        )
    };
    let untagged = crate::run_source("r197_unroll_none", source("").as_bytes(), &[]);
    assert_eq!(
        (untagged.code, untagged.stdout.as_str()),
        (0, "9 player\n"),
        "the String field's copy never meets `math.clamp`: {:?}",
        untagged.errors()
    );
    let tagged = crate::check_source(source("    #Bounds.{ minimum = 1, maximum = 9 }").as_bytes());
    assert_eq!(
        (tagged.code, tagged.error_lines()),
        (1, vec![21]),
        "a tag on the String field makes its copy's arm live and checked: {:?}",
        tagged.errors()
    );
}

#[test]
fn r200_a_tagged_context_field_starts_from_its_defaults_and_with_replaces_it_in_place_for_its_block() {
    let source = b"scope main;

const io := scope \"std/io\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
};

const tick := fn() {
    context.counters.frames += 1;
};

const report := fn() {
    io.println(f\"{context.counters.frames}\");
};

const each := fn(visit: fn(item: u64)) {
    visit(100);
};

const main := fn() {
    tick();
    tick();
    report();
    let stored := context;
    let offset: u64 = 1;
    with context.counters = .{ frames = 40 } {
        report();
        each(fn[offset](item) { io.println(f\"{context.counters.frames + item + offset}\"); });
        io.println(f\"{stored.counters.frames}\");
    }
    report();
};
";
    let outcome = crate::run_source("r200_context_field", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "7\n40\n141\n40\n7\n"), "{:?}", outcome.errors());
}

#[test]
fn r200_check_context_lists_the_context_fields_each_function_and_its_callees_reach() {
    let source = b"scope main;

const io := scope \"std/io\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
};

const tick := fn() {
    context.counters.frames += 1;
};

const report := fn() {
    io.println(f\"{context.counters.frames}\");
};

const quiet := fn(value: u64) -> u64 {
    return value + 1;
};

const main := fn() {
    tick();
    report();
    _ = quiet(1);
};
";
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let console = Arc::new(SimulatedConsole::new());
    let session = Platform { console: console.clone(), ..platform };
    let arguments = ["query", "context", "-format", "short"].map(str::to_owned);
    assert_eq!(cli::run(&arguments, &session), 0, "the program checks");
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    let line_of = |symbol: &str| {
        output.lines().find(|line| line.contains(symbol)).unwrap_or_else(|| panic!("{symbol} is listed: {output}"))
    };
    for symbol in ["main.tick() -> void", "main.report() -> void", "main.main() -> void"] {
        assert!(line_of(symbol).contains("counters"), "{symbol} reaches `context.counters`: {output}");
    }
    let quiet = output.lines().filter(|line| line.contains("main.quiet(u64) -> u64"));
    assert!(quiet.into_iter().all(|line| !line.contains("counters")), "`quiet` reaches no context field: {output}");
}

#[test]
fn r200_the_context_environment_holds_the_program_arguments() {
    let source = b"scope main;

const io := scope \"std/io\";

const main := fn() {
    let arguments := context.environment.arguments;
    io.println(f\"{arguments.count}\");
    io.println(arguments[1]);
};
";
    let outcome = crate::run_source("r200_environment", source, &["first", "second"]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "2\nsecond\n"), "{:?}", outcome.errors());
}

#[test]
fn r200_the_context_environment_holds_the_program_name_executable_working_directory_and_process_id() {
    let source = b"scope main;

const io := scope \"std/io\";

const main := fn() {
    let environment := context.environment;
    io.println(environment.program);
    io.println(environment.executable);
    io.println(environment.working_directory);
    if environment.process_id != 0 {
        io.println(\"a process\");
    }
};
";
    let platform = harness::sim::Platform::real();
    let current = platform.environment.current_directory().expect("the test's working directory");
    let directory = current.join(crate::case_write(&platform, "r200_environment_start", &[("main.nl", source)]));
    let executable = directory.join("out/bin/main");
    if platform.files.exists(&executable) {
        platform.files.remove_file(&executable).expect("the last executable is removed");
    }
    let built = crate::nya(&platform, &["build", crate::word(&directory.join("main.nl"))]);
    assert_eq!(built.code, 0, "nya build: {:?}", built.errors());
    let output = platform
        .processes
        .run(&harness::sim::ProcessCommand {
            program: std::path::PathBuf::from("./out/bin/main"),
            arguments: vec!["first".to_owned()],
            directory: Some(directory.clone()),
            environment: Vec::new(),
        })
        .expect("the executable starts under a relative name");
    let expected = format!(
        "./out/bin/main\n{executable}\n{working_directory}\na process\n",
        executable = crate::word(&executable),
        working_directory = crate::word(&directory)
    );
    assert_eq!((output.code, String::from_utf8_lossy(&output.stdout).into_owned()), (Some(0), expected));
}

#[test]
fn r200_with_restores_the_field_when_its_block_is_left_by_return() {
    let source = b"scope main;

const io := scope \"std/io\";

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 5;
};

const peek := fn() -> u64 {
    with context.counters = .{ frames = 90 } {
        if context.counters.frames == 90 {
            return context.counters.frames;
        }
    }
    return 0;
};

const main := fn() {
    io.println(f\"{peek()}\");
    io.println(f\"{context.counters.frames}\");
};
";
    let outcome = crate::run_source("r200_with_return", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "90\n5\n"), "{:?}", outcome.errors());
}

#[test]
fn r197_a_dead_branch_error_fails_the_build_in_every_mode() {
    let source = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    if build.target.os == .windows {
        let handle: u32 = \"console\";
    }
    io.println(\"linux\");
};
";
    let platform = harness::sim::Platform::real();
    let files = [("build.nl", crate::ANY_MODE_BUILD), ("src/main.nl", source.as_slice())];
    let directory = crate::case_write(&platform, "r197_every_mode", &files);
    for mode in ["debug", "dev", "release", "test", "bench", "fuzz", "coverage", "profile"] {
        let outcome = crate::nya(&platform, &["build", crate::word(&directory), mode]);
        assert_eq!((outcome.code, outcome.error_lines()), (1, vec![7]), "nya build {mode}: {:?}", outcome.errors());
    }
}

/// What a build does not generate it checks all the same: an error in a function, a constant or a type nothing uses, a
/// form of a later phase and a frame past the largest, in the root file or in another, end `nya build` and `nya run` as
/// they end `nya check`. Each is said alone: a root without `main` adds no second error to it. Without the error the
/// build leaves an unreached function out.
#[test]
fn r197_an_error_in_what_the_program_never_reaches_fails_the_build() {
    let root = "scope main;\n\nconst shapes := scope \"shapes\";\n\nconst main := fn() {\n    shapes.draw();\n};\n";
    let shapes = "scope shapes;\n\npub const draw := fn() {};\n";
    let wrong = [
        ("a function's body", "const unused := fn() -> u32 {\n    return true;\n};\n", "N0009"),
        ("a name that is not there", "const unused := fn() {\n    gone();\n};\n", "N0008"),
        ("a constant", "const UNUSED: u32 = true;\n", "N0009"),
        ("a type", "const Unused := struct {\n    value: Gone;\n};\n", "N0008"),
        ("a frame", "const unused := fn(value: u64[300000000]) {\n    let mut held := value;\n};\n", "N0026"),
        (
            "a form of a later phase",
            "const Point := struct {\n    x: u32;\n};\n\n\
             const unused := fn(a: Point, b: Point) -> b8 {\n    return a == b;\n};\n",
            "P6",
        ),
    ];
    let platform = harness::sim::Platform::real();
    for (what, declaration, said) in wrong {
        for root in [root.to_owned(), root.replace("const main", "const start")] {
            let added = |file: &str| format!("{file}\n{declaration}");
            for (place, main, other) in
                [("main.nl", added(&root), shapes.to_owned()), ("shapes.nl", root.clone(), added(shapes))]
            {
                let files = [("main.nl", main.as_bytes()), ("shapes.nl", other.as_bytes())];
                let directory = crate::case_write(&platform, "r197_never_reached", &files);
                let path = directory.join("main.nl");
                for command in ["check", "build", "run"] {
                    let case = format!("nya {command} with {what} wrong in {place}: {main}");
                    let outcome = crate::nya(&platform, &[command, crate::word(&path)]);
                    let codes: Vec<_> = outcome.diagnostics.iter().map(|diagnostic| &diagnostic["code"]).collect();
                    if said.starts_with('N') {
                        assert_eq!(codes, [said], "{case}");
                        assert_eq!(outcome.code, 1, "{case}");
                        continue;
                    }
                    assert_eq!(codes, [""; 0], "{case}");
                    let (code, errors) = command_error_text(&platform, command, &path);
                    assert_eq!((code, errors), (2, format!("nya {command}: not supported yet: {said}\n")), "{case}");
                }
                let executable = directory.join("out/bin/main");
                assert!(!platform.files.exists(&executable), "{what} in {place} gives no executable: {main}");
            }
        }
    }
    let main = format!("{root}\nconst unused := fn() -> u32 {{\n    return 1;\n}};\n");
    let files = [("main.nl", main.as_bytes()), ("shapes.nl", shapes.as_bytes())];
    let path = crate::case_write(&platform, "r197_left_out", &files).join("main.nl");
    for (command, is_generated) in [("check", true), ("build", false)] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform.clone() };
        let words = [command, crate::word(&path), "-compiler_dump", "codegen"];
        assert_eq!(cli::run(&words.map(str::to_owned), &platform), 0, "nya {command}: {main}");
        let dump = String::from_utf8_lossy(&console.output()).into_owned();
        assert!(dump.contains("main.main"), "nya {command}: {dump}");
        assert_eq!(dump.contains("main.unused"), is_generated, "nya {command}: {dump}");
    }
}

const TAGGED_SETTINGS: &str = "const Bounds := struct {
    minimum: u32;
    maximum: u32;
};

const Command := struct {
    #tag.Key
    name: String;
    summary: String = \"\";
};

#Command.{ name = \"quit\" }
const command_quit := fn() {};

const NONE_FOUND: Bounds = .{ minimum = 99, maximum = 99 };

const LOUD: Bounds = .{ minimum = 5, maximum = 6 };

const bounds_up_to := fn(maximum: u32 = 1) -> Bounds {
    return .{ minimum = 0, maximum = maximum };
};

const Settings := struct {
    #Bounds.{ minimum = 0, maximum = 10 }
    volume: u32 = 8;

    #bounds_up_to
    muted: u32 = 0;

    #bounds_up_to(4)
    level: u32 = 2;

    #LOUD
    alarm: u32 = 5;
};

@must_use
const volume_clamp := fn(#Bounds.{ minimum = 0, maximum = 10 } volume: u32) -> #Bounds.{ minimum = 0, maximum = 10 } u32 {
    return volume;
};
";

#[test]
fn r073_tags_take_struct_values_constants_and_calls_and_a_misspelt_mark_or_tag_is_undefined() {
    let platform = platform_with_std(Seed(0));
    facts_hold(
        &platform,
        TAGGED_SETTINGS,
        &[
            "meta.tag_find(meta.fields(Settings)[0], Bounds).or(NONE_FOUND).maximum == 10",
            "meta.tag_find(meta.fields(Settings)[1], Bounds).or(NONE_FOUND).maximum == 1",
            "meta.tag_find(meta.fields(Settings)[2], Bounds).or(NONE_FOUND).maximum == 4",
            "meta.tag_find(meta.fields(Settings)[3], Bounds).or(NONE_FOUND).minimum == 5",
            "meta.tag_find(meta.parameters(volume_clamp)[0], Bounds).or(NONE_FOUND).maximum == 10",
            "meta.tag_find(meta.result(volume_clamp), Bounds).or(NONE_FOUND).minimum == 0",
            "meta.tag_find(meta.result(volume_clamp), Bounds).or(NONE_FOUND).maximum == 10",
        ],
    );
    let head = "scope main;\n\nconst meta := scope \"std/meta\";\n\n";
    let mark = format!("{head}{}", TAGGED_SETTINGS.replacen("@must_use", "@must_uze", 1));
    check_one_error(&platform, mark.as_bytes(), "@must_uze", "a misspelt mark is an undefined name");
    let tag = format!(
        "{head}{}",
        TAGGED_SETTINGS.replacen(
            "#Bounds.{ minimum = 0, maximum = 10 }\n",
            "#Bound.{ minimum = 0, maximum = 10 }\n",
            1
        )
    );
    check_one_error(&platform, tag.as_bytes(), "#Bound.{", "a misspelt tag is an undefined name");
    let trailing =
        format!("{head}{}", TAGGED_SETTINGS.replacen("    #LOUD\n    alarm: u32 = 5;", "    alarm: u32 = 5 #LOUD;", 1));
    assert_ne!(trailing, format!("{head}{TAGGED_SETTINGS}"), "the tag moves after its field");
    check_one_error(&platform, trailing.as_bytes(), "alarm: u32 = 5 #LOUD;", "a tag stands before what it annotates");
    let argument = format!("{head}{}", TAGGED_SETTINGS.replacen("@must_use", "@deprecated(1)", 1));
    check_one_error(
        &platform,
        argument.as_bytes(),
        "@deprecated(1)",
        "`@deprecated` takes a `String`, never an integer",
    );
    let body = "const value := fn() -> u32 {\n    return 1;\n};\n";
    checks_clean(&platform, &format!("scope main;\n@single\n\n{body}"), "`@single` follows the scope line");
    let above = format!("@single\nscope main;\n\n{body}");
    check_one_error(&platform, above.as_bytes(), "@single", "`@single` above the scope line is an error");
    let traced = "scope main;\n\nconst total := fn(count: u64) -> u64 {\n    let mut total: u64 = 0;\n    \
                  @trace(\"sum\") {\n        for index in 0..count {\n            total += index;\n        }\n    }\n    \
                  return total;\n};\n";
    checks_clean(&platform, traced, "`@trace` stands before a block");
    let key = format!("{head}{}", TAGGED_SETTINGS.replacen("#tag.Key", "#tag.Kee", 1));
    check_one_error(&platform, key.as_bytes(), "#tag.Kee", "a tag type's key field is marked `#tag.Key`, R-064");
    checks_clean(
        &platform,
        &format!("scope main;\n@override_syntax\n\n{body}"),
        "`@override_syntax` follows the scope line",
    );
    let override_above = format!("@override_syntax\nscope main;\n\n{body}");
    check_one_error(
        &platform,
        override_above.as_bytes(),
        "@override_syntax",
        "`@override_syntax` above the scope line",
    );
}

const UNROLLED: &str = "const Counted := struct {};

const Pair := struct {
    #Counted.{}
    count: u32;
    flag: b8;
};

const counted_sum := fn(pair: Pair) -> u32 {
    let mut total: u32 = 0;
    unroll for field in meta.fields(Pair) {
        if let .some(_) := meta.tag_find(field, Counted) {
            total += meta.field_get(pair, field);
        }
    }
    return total;
};

const Triple := struct {
    first: u8;
    second: u16;
    third: u32;
};

const before_second := fn() -> u64 {
    let mut seen: u64 = 0;
    unroll for field in meta.fields(Triple) {
        if field.name == \"second\" {
            break;
        }
        seen += 1;
    }
    return seen;
};

const except_second := fn() -> u64 {
    let mut seen: u64 = 0;
    unroll for field in meta.fields(Triple) {
        if field.name == \"second\" {
            continue;
        }
        seen += 1;
    }
    return seen;
};
";

#[test]
fn r075_unroll_for_copies_its_body_per_element_and_drops_a_compile_time_none_arm() {
    let platform = platform_with_std(Seed(0));
    facts_hold(
        &platform,
        UNROLLED,
        &["before_second() == 1", "except_second() == 2", "counted_sum(.{ count = 4, flag = true }) == 4"],
    );
    let head = "scope main;\n\nconst meta := scope \"std/meta\";\n\n";
    let checked_arm = format!(
        "{head}{}",
        UNROLLED.replacen(
            "if let .some(_) := meta.tag_find(field, Counted) {",
            "if meta.tag_find(field, Counted) is .some(_) {",
            1
        )
    );
    check_one_error(&platform, checked_arm.as_bytes(), "total += meta.field_get", "the `flag` copy adds a b8 to a u32");
    let plain = format!(
        "{head}{UNROLLED}\nconst plain_sum := fn(pair: Pair) -> u32 {{\n    let mut sum: u32 = 0;\n    \
         for field in meta.fields(Pair) {{\n        sum += meta.field_get(pair, field);\n    }}\n    return sum;\n}};\n"
    );
    check_one_error(
        &platform,
        plain.as_bytes(),
        "sum += meta.field_get",
        "a plain `for` over a constant stays a run time loop",
    );
}

const PURE_HEAD: &str = "scope main;

#context.Field.{ name = \"counters\" }
const Counters := struct {
    frames: u64 = 0;
};

const frame_count := fn() {
    context.counters.frames += 1;
};

const step := fn() {
    frame_count();
};

@c_import const strlen: fn(bytes: *u8) -> u64;

const fill := fn(values: *mut u64[], count: u64) {
    for index in 0..count {
        _ = values.push(index);
    }
};

const Holder := struct {
    values: *mut u64[];
};

";

#[test]
fn r391_pure_functions_are_checked_through_the_call_graph() {
    let platform = platform_with_std(Seed(0));
    let filling = format!(
        "{PURE_HEAD}#pure const squares := fn(count: u64) -> u64[] {{\n    let mut values: u64[] = .{{}};\n    \
         for index in 0..count {{\n        _ = values.push(index * index);\n    }}\n    return values;\n}};\n"
    );
    checks_clean(&platform, &filling, "a pure function fills a local DynamicArray and returns it");
    let path =
        format!("{PURE_HEAD}#pure const total := fn(value: u64) -> u64 {{\n    step();\n    return value;\n}};\n");
    let (_, code, diagnostics) = check_run(&platform, path.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a context write two calls away: {diagnostics:?}");
    let line = line_of(path.as_bytes(), "#pure const total");
    let (file, found, _) = diagnostic_position(&diagnostics[0]);
    assert_eq!((file, found), (Some(SOURCE_PATH), Some(line)), "the error is at the pure function");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    let step = message.find("step").expect("the path names `step`");
    let frame_count = message.find("frame_count").expect("the path names `frame_count`");
    assert!(step < frame_count, "the path runs from `step` to `frame_count`: {message}");
    let untrusted = format!("{PURE_HEAD}#pure const length := fn() -> u64 {{\n    return strlen(\"four\");\n}};\n");
    check_one_error(&platform, untrusted.as_bytes(), "#pure const length", "an unmarked C import is impure");
    let trusted = untrusted.replacen("@c_import const strlen", "#pure(.{ trusted = true }) @c_import const strlen", 1);
    checks_clean(&platform, &trusted, "a C import stating trusted purity is pure");
    let pointer = format!("{PURE_HEAD}#pure const reset := fn(value: *mut u64) {{\n    *value = 0;\n}};\n");
    check_one_error(&platform, pointer.as_bytes(), "#pure const reset", "a pure function takes no `*mut`");
    let reading =
        format!("{PURE_HEAD}#pure const frames := fn() -> u64 {{\n    return context.counters.frames;\n}};\n");
    check_one_error(&platform, reading.as_bytes(), "#pure const frames", "a pure function reads no context field");
    let trapping = format!(
        "{PURE_HEAD}const meta := scope \"std/meta\";\n\n#pure const nonzero := fn(value: u64) -> u64 {{\n    \
         if value == 0 {{\n        meta.trap(.bounds, \"zero\");\n    }}\n    return value;\n}};\n"
    );
    check_one_error(&platform, trapping.as_bytes(), "#pure const nonzero", "an intrinsic with an effect is impure");
    let local = format!(
        "{PURE_HEAD}#pure const filled := fn(count: u64) -> u64[] {{\n    let mut values: u64[] = .{{}};\n    \
         fill(&mut values, count);\n    return values;\n}};\n"
    );
    checks_clean(&platform, &local, "a helper writing only through `&mut` of the caller's own local is pure");
    let allocators = format!(
        "{PURE_HEAD}#pure const allocators_held := fn(count: u64) -> u64 {{\n    _ = context.allocator;\n    \
         _ = context.temporary;\n    return count;\n}};\n"
    );
    checks_clean(&platform, &allocators, "a pure function reads its allocators, the context fields it may read");
    let shared = format!("{PURE_HEAD}#pure const refill := fn(holder: *Holder) {{\n    fill(holder.values, 3);\n}};\n");
    check_one_error(
        &platform,
        shared.as_bytes(),
        "#pure const refill",
        "a helper writing through a `*mut` of non-local data",
    );
}
#[test]
fn r277_shorthand_names_dynamic_array_without_import() {
    let platform = platform_with_std(Seed(0));
    let unimported = b"scope main;\n\nconst total := fn(values: *u32[]) -> u32 {\n    let mut sum: u32 = 0;\n    for value in values.items {\n        sum = sum + value;\n    }\n    return sum;\n};\n\nconst caller := fn() -> u32 {\n    let values: u32[] = .{};\n    return total(&values);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, unimported);
    assert_eq!((code, diagnostics.len()), (0, 0), "`u32[]` needs no import of std/list: {diagnostics:?}");
    let same = b"scope main;\n\nconst list := scope \"std/list\";\n\nconst same := fn(values: list.DynamicArray(u32)) -> u32[] {\n    return values;\n};\n\nconst nothing := fn() -> ?u32[] {\n    return .none;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, same);
    assert_eq!((code, diagnostics.len()), (0, 0), "`u32[]` is `list.DynamicArray(u32)`: {diagnostics:?}");
    let other = "scope main;\n\nconst list := scope \"std/list\";\n\nconst other := fn(values: list.Fixed(u32, 4)) -> u32[] {\n    return values;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, other.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "`u32[]` is no `list.Fixed(u32, 4)`: {diagnostics:?}");
    let span = &diagnostics[0]["spans"][0];
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(6), Some(12)), "the error is at `values`");
}

/// A dead-branch fixture: its program, then the exit code and the 1-based line of each error `nya check` gives on the
/// host's Linux target.
struct DeadBranch {
    name: &'static str,
    source: &'static [u8],
    code: u8,
    lines: &'static [u64],
}

const DEAD_BRANCHES: &[DeadBranch] = &[
    DeadBranch {
        name: "a Windows-only requires behind a false compile time condition",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst console_attach := fn()\nrequires build.target.os == .windows\n{\n};\n\nconst main := fn() {\n    if build.target.os == .windows {\n        console_attach();\n    }\n};\n",
        code: 0,
        lines: &[],
    },
    DeadBranch {
        name: "a type error on the dead side",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst console_attach := fn()\nrequires build.target.os == .windows\n{\n};\n\nconst main := fn() {\n    if build.target.os == .windows {\n        console_attach(1);\n    }\n};\n",
        code: 1,
        lines: &[12],
    },
    DeadBranch {
        name: "a size on the dead side checked as a type and never evaluated, a missing one an error",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst main := fn() {\n    if build.target.os == .windows {\n        _ = size_of(u64);\n        _ = size_of(Missing);\n    }\n};\n",
        code: 1,
        lines: &[8],
    },
    DeadBranch {
        name: "the Windows-only requires on the live side",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst console_attach := fn()\nrequires build.target.os == .windows\n{\n};\n\nconst main := fn() {\n    console_attach();\n};\n",
        code: 1,
        lines: &[11],
    },
];

/// On the side of an `if` whose compile time condition is false, names, types and signatures are checked and nothing
/// runs: a Windows-only `requires` passes on Linux there and fails on the live side, R-197.
#[test]
fn r197_dead_branch_fixtures_with_a_windows_only_requires() {
    let platform = platform_with_std(Seed(0));
    for fixture in DEAD_BRANCHES {
        let (_, code, diagnostics) = check_run(&platform, fixture.source);
        let lines: Vec<u64> =
            diagnostics.iter().filter_map(|diagnostic| diagnostic["spans"][0]["line"].as_u64()).collect();
        assert_eq!((code, lines.as_slice()), (fixture.code, fixture.lines), "{}: {diagnostics:?}", fixture.name);
    }
}

// ------------------------------------------------------------------------------------------- P6's algebraic types

/// The diagnostics of `nya check` over `source` on the simulated platform holding `std/`.
fn algebraic_check(source: &str) -> (u8, Vec<serde_json::Value>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

/// `source` checks with no diagnostic at all.
pub fn algebraic_checks_clean(source: &str, what: &str) {
    let (code, diagnostics) = algebraic_check(source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: checks clean: {diagnostics:?}");
}

/// The 1-based line of the last `needle` in `source`, so a case appended to shared declarations is found.
fn algebraic_line_of(source: &str, needle: &str) -> u64 {
    let offset = source.rfind(needle).unwrap_or_else(|| panic!("`{needle}` is in the source"));
    source[..offset].bytes().filter(|byte| *byte == b'\n').count() as u64 + 1
}

/// Every string a diagnostic event holds: its message, its spans' labels and texts, its notes.
fn algebraic_strings(value: &serde_json::Value, strings: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => strings.push(text.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|item| algebraic_strings(item, strings)),
        serde_json::Value::Object(fields) => fields.values().for_each(|field| algebraic_strings(field, strings)),
        _ => {}
    }
}

/// `source` is exactly one error, exit 1, at the line of `needle` when one is given, its text naming each of `names`
/// as a whole word.
pub fn algebraic_one_error(source: &str, needle: Option<&str>, names: &[&str], what: &str) {
    let (code, diagnostics) = algebraic_check(source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{what}: one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error", "{what}: {diagnostics:?}");
    if let Some(needle) = needle {
        let line = primary_span_line(&diagnostics[0]);
        assert_eq!(line, Some(algebraic_line_of(source, needle)), "{what}: the error is at `{needle}`");
    }
    let mut strings = Vec::new();
    algebraic_strings(&diagnostics[0], &mut strings);
    for name in names {
        let named = strings.iter().any(|text| {
            text.split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
                .any(|word| word == *name)
        });
        assert!(named, "{what}: the error names `{name}`: {diagnostics:?}");
    }
}

/// The line of a diagnostic's primary span, or of its first span when none is marked.
fn primary_span_line(diagnostic: &serde_json::Value) -> Option<u64> {
    let spans = diagnostic["spans"].as_array()?;
    let primary = spans.iter().find(|span| span["primary"] == true).or(spans.first())?;
    primary["line"].as_u64()
}

/// `nya build` of `source` as `<CARGO_TARGET_TMPDIR>/algebraic/<name>/main.nl` on the real platform, then its
/// executable run to its end.
pub fn algebraic_build_run(name: &str, source: &str) -> ProcessOutput {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("algebraic").join(name);
    let source_path = directory.join("main.nl");
    let executable_path = directory.join("out").join("bin").join("main");
    platform.files.write(&source_path, source.as_bytes()).expect("the program writes");
    if platform.files.exists(&executable_path) {
        platform.files.remove_file(&executable_path).expect("the last executable is removed");
    }
    let path_text = source_path.to_str().expect("the target directory is UTF-8").to_owned();
    let code = cli::run(&["build".to_owned(), path_text, "-format".to_owned(), "json".to_owned()], &platform);
    assert_eq!(code, 0, "nya build of {name}: {}", String::from_utf8_lossy(&console.output()));
    let command = ProcessCommand {
        program: executable_path,
        arguments: Vec::new(),
        directory: Some(directory),
        environment: Vec::new(),
    };
    platform.processes.run(&crate::process::core_limited(&command)).expect("the executable runs")
}

/// `source` builds, runs to exit 0 and writes exactly `labels`, one line each: every case a program reports holds.
pub fn algebraic_reports(name: &str, source: &str, labels: &[&str]) {
    let output = algebraic_build_run(name, source);
    let expected: String = labels.iter().map(|label| format!("{label}\n")).collect();
    assert_eq!(output.code, Some(0), "{name}: {}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "{name}: every case holds, in order");
}

#[test]
fn r211_payload_is_any_type_and_meta_variant_names_the_current_one() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Shape := union {
    circle: f32;
    box: struct { width: u32; height: u32; };
    pair: (u32, u32);
    maybe: ?u32;
    point;
};

const measure := fn(shape: Shape) -> u32 {
    return switch shape {
        case .circle(_): { 0 };
        case .box(.{ width, height }): { width * height };
        case .pair((first, second)): { first + second };
        case .maybe(.some(count)): { count };
        case .maybe(.none): { 1 };
        case .point: { 2 };
    };
};

const counted := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return .value(count);
};

const or_zero := fn(result: Result(u32, union { empty; })) -> u32 {
    return switch result {
        case .value(count): { count };
        case .error(.empty): { 0 };
    };
};

const main := fn() {
    report(measure(.box(.{ width = 3, height = 4 })) == 12, "an anonymous struct payload");
    report(measure(.pair((5, 6))) == 11, "a tuple payload");
    report(measure(.maybe(.some(7))) == 7, "an optional payload");
    report(measure(.maybe(.none)) == 1, "an optional payload's none");
    report(measure(.point) == 2, "a variant without payload");
    let shape: Shape = .circle(2.0);
    report(meta.variant(shape) == .circle, "meta.variant is the current variant");
    report(meta.variant(Shape.point) == meta.Variant(Shape).point, "meta.Variant names the variants");
    report(meta.values(meta.Variant(Shape)).count == 5, "meta.Variant is a closed enum of every variant");
    report(meta.values(meta.Variant(Shape))[1] == .box, "in declaration order");
    report(or_zero(counted(4)) == 4 and or_zero(counted(0)) == 0, "a Result is read by pattern");
    report(meta.variant(counted(0)) == .error, "a Result is an ordinary union");
};
"#;
    algebraic_reports(
        "r211_payloads",
        source,
        &[
            "an anonymous struct payload",
            "a tuple payload",
            "an optional payload",
            "an optional payload's none",
            "a variant without payload",
            "meta.variant is the current variant",
            "meta.Variant names the variants",
            "meta.Variant is a closed enum of every variant",
            "in declaration order",
            "a Result is read by pattern",
            "a Result is an ordinary union",
        ],
    );
}

#[test]
fn r213_tuple_is_a_structural_product_built_read_and_destructured() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const bounds := fn() -> (u32, u32) {
    return (2, 7);
};

const width := fn(span: (u32, u32)) -> u32 {
    return span.1 - span.0;
};

const extent := fn() -> struct { low: u32; high: u32; } {
    return .{ low = 3, high = 9 };
};

const Box := struct {
    size: struct { width: u32; height: u32; };
};

const main := fn() {
    let (low, high) := bounds();
    report(low == 2 and high == 7, "a tuple destructures by position");
    let pair := (4, 1);
    report(pair.0 == 4 and pair.1 == 1, "a tuple is read by .0 and .1");
    report(width(bounds()) == 5, "two tuples of the same types are one type");
    let .{ low as start, high as end } := extent();
    report(end - start == 6, "an anonymous struct return type is built and destructured");
    let box: Box = .{ size = .{ width = 4, height = 5 } };
    report(box.size.width * box.size.height == 20, "an anonymous struct field is built and read");
};
"#;
    algebraic_reports(
        "r213_tuples",
        source,
        &[
            "a tuple destructures by position",
            "a tuple is read by .0 and .1",
            "two tuples of the same types are one type",
            "an anonymous struct return type is built and destructured",
            "an anonymous struct field is built and read",
        ],
    );
}

#[test]
fn r213_no_one_element_tuple_no_unit_type_and_anonymous_structs_are_structural() {
    let single = "scope main;\n\nconst first := fn() -> s32 {\n    let single := (3);\n    return single.0;\n};\n";
    algebraic_one_error(single, Some("single.0"), &[], "(3) is no tuple, so it has no .0");
    let unit = "scope main;\n\nconst nothing := fn() -> () {\n};\n";
    algebraic_one_error(unit, Some("-> ()"), &[], "() is no type");
    let void = "scope main;\n\nconst nothing := fn() -> void {\n};\n";
    algebraic_checks_clean(void, "void is the empty product");
    let places = "scope main;

const Box := struct {
    size: struct { width: u32; };
};

const Crate := struct {
    size: struct { width: u32; };
};

const repack := fn(box: Box) -> Crate {
    return .{ size = box.size };
};
";
    algebraic_checks_clean(places, "the same struct written in two fields is one type");
    let returned = "scope main;

const Measured := struct {};
const Measured.extent: fn(item: *Self) -> struct { width: u32; height: u32; };

const Tile := struct {
    side: u32;
};

const Tile.extent := fn(tile: *Tile) -> struct { width: u32; height: u32; } {
    return .{ width = tile.side, height = tile.side };
};

const tile_extent := fn(tile: *Tile) -> struct { width: u32; height: u32; } {
    return tile.extent();
};

const width_of := fn(item: *$T) -> u32
requires T: Measured
{
    return item.extent().width;
};

const tile_width := fn(tile: *Tile) -> u32 {
    return width_of(tile);
};

const same := fn(value: $T) -> T {
    return value;
};

const literal_extent := fn(width: u32, height: u32) -> struct { width: u32; height: u32; } {
    return same(.{ width, height });
};
";
    algebraic_checks_clean(returned, "two return types, a shape's requirement and a literal given to $T are one type");
    for (target, what) in [
        ("struct { height: u32; width: u32; }", "fields in another order are another type"),
        ("struct { width: u32; depth: u32; }", "a field of another name is another type"),
        ("struct { width: u32; height: b8; }", "a field of another type is another type"),
        ("Size", "an anonymous struct never converts to a nominal one"),
    ] {
        let differing = format!(
            "scope main;

const Size := struct {{
    width: u32;
    height: u32;
}};

const extent := fn() -> struct {{ width: u32; height: u32; }} {{
    return .{{ width = 2, height = 3 }};
}};

const converted := fn() -> {target} {{
    return extent();
}};
"
        );
        algebraic_one_error(&differing, Some("return extent()"), &[], what);
    }
    let same_place = "scope main;

const Box := struct {
    size: struct { width: u32; };
};

const resize := fn(width: u32) -> Box {
    return .{ size = .{ width = width } };
};

const copy := fn(box: Box) -> Box {
    return .{ size = box.size };
};
";
    algebraic_checks_clean(same_place, "a field's anonymous struct is built like any struct");
}

/// A field's default, mark, tag and `///` line are part of an anonymous struct's identity: a pointer to one passes
/// where the parameter writes the same, and any difference is another pointee type.
#[test]
fn r213_what_else_a_field_carries_is_part_of_an_anonymous_structs_identity() {
    let program = |returned: &str, taken: &str| {
        format!(
            "scope main;

const Bounds := struct {{
    maximum: u32;
}};

const extent := fn() -> struct {{ {returned} }} {{
    return .{{ width = 2 }};
}};

const width_of := fn(size: *struct {{ {taken} }}) -> u32 {{
    return size.width;
}};

const measured := fn() -> u32 {{
    let size := extent();
    return width_of(&size);
}};
"
        )
    };
    let plain = "width: u32;";
    let carried = [
        ("width: u32 = 1;", "width: u32 = 2;", "a default"),
        ("@align(64) width: u32;", "@align(32) width: u32;", "a mark"),
        ("#Bounds.{ maximum = 9 } width: u32;", "#Bounds.{ maximum = 8 } width: u32;", "a tag"),
        ("/// The width in cells.\n    width: u32;", "/// The width in pixels.\n    width: u32;", "a `///` line"),
    ];
    for (one, other, what) in carried {
        algebraic_checks_clean(&program(one, one), &format!("{what} equal in both places"));
        for (returned, taken) in [(one, other), (one, plain), (plain, one)] {
            algebraic_one_error(
                &program(returned, taken),
                Some("width_of(&size)"),
                &[],
                &format!("{what} that differs"),
            );
        }
    }
}

#[test]
fn r213_anonymous_union_is_structural_and_holds_a_trace_handle() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Exhausted := union {
    out_of_memory;
};

const flip := fn(up: b8) -> union { beta; alpha; } {
    if up {
        return .alpha;
    }
    return .beta;
};

const reserve := fn(count: u32) -> Result(u32, union { full; out_of_memory; }) {
    if count > 8 {
        let failure: Exhausted = .out_of_memory;
        return .error(failure);
    }
    return .value(count);
};

const main := fn() {
    let turned: union { alpha; beta; } = flip(true);
    report(turned is .alpha, "two anonymous unions with the same variants are one type");
    report(reserve(9) is .error(.out_of_memory), "a const-bound union converts by variant name");
    report(reserve(3) is .value(3), "the value passes");
    report(meta.is_structural(union { full; }), "an anonymous union is structural");
    report(not meta.is_structural(Exhausted), "a const-bound union is nominal");
};
"#;
    algebraic_reports(
        "r213_anonymous_unions",
        source,
        &[
            "two anonymous unions with the same variants are one type",
            "a const-bound union converts by variant name",
            "the value passes",
            "an anonymous union is structural",
            "a const-bound union is nominal",
        ],
    );
    let structural = "scope main;

const meta := scope \"std/meta\";
const error := scope \"std/error\";

const trace_of := fn(failure: *union { full; }) -> error.Trace {
    return meta.trace(failure);
};

const trace_moved := fn(failure: *mut union { full; }, trace: error.Trace) {
    meta.trace_set(failure, trace);
};
";
    algebraic_checks_clean(structural, "meta.trace and meta.trace_set over an anonymous union");
    let nominal = "scope main;

const meta := scope \"std/meta\";
const error := scope \"std/error\";

const Exhausted := union {
    out_of_memory;
};

const trace_of := fn(failure: *Exhausted) -> error.Trace {
    return meta.trace(failure);
};
";
    algebraic_one_error(
        nominal,
        Some("meta.trace(failure)"),
        &[],
        "meta.trace over a const-bound union errs at the call",
    );
}

#[test]
fn r214_type_holds_itself_through_a_pointer_or_a_slice() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Expr := union {
    number: s64;
    negate: *Expr;
    add: struct { left: *Expr; right: *Expr; };
};

const evaluate := fn(expression: *Expr) -> s64 {
    return switch *expression {
        case .number(value): { value };
        case .negate(inner): { -evaluate(inner) };
        case .add(.{ left, right }): { evaluate(left) + evaluate(right) };
    };
};

const Tree := struct {
    weight: u32;
    children: Slice(*Tree);
};

const total := fn(tree: *Tree) -> u32 {
    let mut sum: u32 = tree.weight;
    for child in tree.children {
        sum += total(child);
    }
    return sum;
};

const main := fn() {
    let two: Expr = .number(2);
    let five: Expr = .number(5);
    let negated: Expr = .negate(&five);
    let sum: Expr = .add(.{ left = &two, right = &negated });
    report(evaluate(&sum) == -3, "a union holds itself through pointers");
    let leaves: Tree[2] = .{ .{ weight = 2, children = .{} }, .{ weight = 3, children = .{} } };
    let root: Tree = .{ weight = 1, children = leaves[0..2] };
    report(total(&root) == 6, "a struct holds itself through a slice");
};
"#;
    algebraic_reports(
        "r214_recursive_types",
        source,
        &["a union holds itself through pointers", "a struct holds itself through a slice"],
    );
}

#[test]
fn r214_type_holding_itself_by_value_is_an_error_naming_the_cycle() {
    let pointer = "scope main;

const Node := struct {
    value: u32;
    next: ?*Node;
};
";
    algebraic_checks_clean(pointer, "a struct holds itself through an optional pointer");
    let direct = "scope main;

const Node := struct {
    value: u32;
    next: Node;
};
";
    algebraic_one_error(direct, None, &["Node"], "a struct holding itself by value");
    let optional = "scope main;

const Chain := struct {
    value: u32;
    next: ?Chain;
};
";
    algebraic_one_error(optional, None, &["Chain"], "an optional holds its payload by value");
    let mutual = "scope main;

const Branch := struct {
    leaf: Leaf;
};

const Leaf := union {
    end;
    again: Branch;
};
";
    algebraic_one_error(mutual, None, &["Branch", "Leaf"], "a cycle through two types is one error naming both");
}

#[test]
fn r215_generic_and_empty_unions() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const describe := fn(value: Either(u32, String)) -> String {
    return switch value {
        case .left(_): { "left" };
        case .right(text): { text };
    };
};

const Outcome := union {
    done: u32;
    never: noreturn;
    nothing: union {};
};

const finished := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(count): { count };
    };
};

const always := fn(count: u32) -> Result(u32, noreturn) {
    return .value(count);
};

const read := fn(result: Result(u32, noreturn)) -> u32 {
    return switch result {
        case .value(count): { count };
    };
};

const doubled := fn(count: u32) -> u32 {
    return always(count)! * 2;
};

const announce := fn(count: u32) {
    let checked := always(count)!;
    report(checked == count, "a void function takes a noreturn residual");
};

const main := fn() {
    report(describe(.left(3)) == "left", "a generic union's first instance variant");
    report(describe(.right("named")) == "named", "a generic union's second instance variant");
    report(finished(.done(4)) == 4, "a noreturn payload and a union {} payload need no arm");
    report(read(always(5)) == 5, "Result(T, noreturn) needs no error arm");
    report(doubled(6) == 12, "! on Result(T, noreturn) is the value whatever the function returns");
    announce(7);
};
"#;
    algebraic_reports(
        "r215_generic_and_empty_unions",
        source,
        &[
            "a generic union's first instance variant",
            "a generic union's second instance variant",
            "a noreturn payload and a union {} payload need no arm",
            "Result(T, noreturn) needs no error arm",
            "! on Result(T, noreturn) is the value whatever the function returns",
            "a void function takes a noreturn residual",
        ],
    );
    let missing = "scope main;

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const left_only := fn(value: Either(u32, u8)) -> u32 {
    return switch value {
        case .left(count): { count };
    };
};
";
    algebraic_one_error(missing, Some("switch value"), &["right"], "a generic union's arms cover its variants");
    let empty_payloads = "scope main;

const Outcome := union {
    done: u32;
    never: noreturn;
    nothing: union {};
};

const stop := fn() -> noreturn {
    loop {}
};
";
    algebraic_checks_clean(empty_payloads, "a union with empty payloads declares");
    let never = format!("{empty_payloads}\nconst built := fn() -> Outcome {{\n    return .never(stop());\n}};\n");
    algebraic_one_error(&never, Some(".never(stop())"), &["never"], "a noreturn payload cannot be built");
    let nothing = format!("{empty_payloads}\nconst built := fn() -> Outcome {{\n    return .nothing(stop());\n}};\n");
    algebraic_one_error(&nothing, Some(".nothing(stop())"), &["nothing"], "a union {} payload cannot be built");
}

#[test]
fn r120_implicit_variant_wraps_at_every_site() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Settings := struct {
    port: ?u16;
};

const limit_of := fn(given: b8) -> ?u32 {
    if given {
        return 3;
    }
    return .none;
};

const count_or_zero := fn(bound: ?u32) -> u32 {
    return switch bound {
        case .some(count): { count };
        case .none: { 0 };
    };
};

const halved := fn(count: u32) -> Result(u32, union { odd; }) {
    if count % 2 == 1 {
        return .error(.odd);
    }
    return count / 2;
};

const halved_again := fn(count: u32) -> Result(u32, union { odd; }) {
    return halved(count);
};

const checked := fn(count: u32) -> Result(void, union { zero; }) {
    if count == 0 {
        return .error(.zero);
    }
};

const negative := fn() -> ?s64 {
    return -2;
};

const main := fn() {
    let bound: ?u32 = 3;
    report(bound is .some(3), "an initializer wraps");
    report(count_or_zero(4) == 4, "an argument wraps");
    report(limit_of(true) is .some(3), "a return wraps");
    report(limit_of(false) is .none, "none is written out");
    let mut changed: ?u32 = .none;
    changed = 5;
    report(changed is .some(5), "an assignment wraps");
    let settings: Settings = .{ port = 8080 };
    report(settings.port is .some(8080), "a field of a literal wraps");
    report(bound == 3, "an operand wraps");
    let flag := count_or_zero(bound) == 3;
    let chosen: ?u32 = if flag { 7 } else { .none };
    report(chosen is .some(7), "the expected type reaches the arms of an if");
    let picked: ?u32 = switch flag {
        case true: { 7 };
        case false: { .none };
    };
    report(picked is .some(7), "the expected type reaches the arms of a switch");
    let count: u32 = 9;
    let found := if flag { count } else { .none };
    report(found is .some(9), "a bare none arm takes ?T from the other arms");
    report(halved(8) is .value(4), "return x returns .value(x)");
    report(halved(3) is .error(.odd), "an error is built by name");
    report(halved_again(3) is .error(.odd), "a returned Result passes through unchanged");
    report(checked(1) is .value(_), "the end of a Result(void, E) function returns success");
    report(checked(0) is .error(.zero), "the error still returns");
    report(negative() is .some(-2), "a generic result binds from the payload, then wraps");
};
"#;
    algebraic_reports(
        "r120_wrap_sites",
        source,
        &[
            "an initializer wraps",
            "an argument wraps",
            "a return wraps",
            "none is written out",
            "an assignment wraps",
            "a field of a literal wraps",
            "an operand wraps",
            "the expected type reaches the arms of an if",
            "the expected type reaches the arms of a switch",
            "a bare none arm takes ?T from the other arms",
            "return x returns .value(x)",
            "an error is built by name",
            "a returned Result passes through unchanged",
            "the end of a Result(void, E) function returns success",
            "the error still returns",
            "a generic result binds from the payload, then wraps",
        ],
    );
}

#[test]
fn r120_union_is_built_by_name_except_through_an_implicit_variant() {
    let named = "scope main;

const Shape := union {
    circle: u32;
    point;
};

const made := fn(radius: u32) -> Shape {
    return .circle(radius);
};
";
    algebraic_checks_clean(named, "a union built by its variant");
    let bare = "scope main;

const Shape := union {
    circle: u32;
    point;
};

const made := fn(radius: u32) -> Shape {
    return radius;
};
";
    algebraic_one_error(bare, Some("return radius"), &[], "a variant without @implicit builds only by name");
    let error_bare = "scope main;

const parsed := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .empty;
    }
    return count;
};
";
    algebraic_one_error(error_bare, Some("return .empty"), &[], "an error is always built by name, .error(...)");
    let missing_default = "scope main;

const Settings := struct {
    port: ?u16;
};

const settings := fn() -> Settings {
    return .{};
};
";
    algebraic_one_error(
        missing_default,
        Some("return .{}"),
        &["port"],
        "no optional field defaults to .none unwritten",
    );
    let written_default = "scope main;

const Settings := struct {
    port: ?u16 = .none;
};

const settings := fn() -> Settings {
    return .{};
};
";
    algebraic_checks_clean(written_default, "a field defaults to .none written out");
}

#[test]
fn r120_ambiguous_wrap_is_an_error_at_the_use_naming_both() {
    let declarations = "scope main;

const Measure := union {
    @implicit small: u16;
    @implicit wide: u32;
};

const Outer := union {
    @implicit inner: Measure;
};

const exact := fn(count: u16) -> Measure {
    return count;
};

const nested := fn(count: u32) -> Outer {
    return count;
};
";
    algebraic_checks_clean(declarations, "two implicit variants are no error at the declaration");
    let converted = format!("{declarations}\nconst widened := fn(count: u8) -> Measure {{\n    return count;\n}};\n");
    algebraic_one_error(&converted, Some("return count"), &["small", "wide"], "a u8 converts into both payloads");
    let inner = format!("{declarations}\nconst inner := fn(count: u8) -> Outer {{\n    return count;\n}};\n");
    algebraic_one_error(
        &inner,
        Some("return count"),
        &["small", "wide"],
        "an ambiguous inner wrap names the inner pair",
    );
    let two_ways = "scope main;

const doubled := fn(inner: ?u8) -> ??u32 {
    return inner;
};
";
    algebraic_one_error(
        two_ways,
        Some("return inner"),
        &["none", "some"],
        "?u8 into ??u32 converts two ways with two values, the error naming both",
    );
}

#[test]
fn r120_wrap_chains_outer_first_and_type_parameters_bind_through_the_payload() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Mode := enum u8 {
    none;
    fast;
};

const first_even := fn(count: u32) -> Result(?u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    if count % 2 == 0 {
        return count;
    }
    return .none;
};

const or_default := fn(value: ?$T, fallback: T) -> T {
    return switch value {
        case .some(item): { item };
        case .none: { fallback };
    };
};

const payload_size := fn(given: Result(?$T, union { empty; })) -> u64 {
    return meta.size_of(T);
};

const wrapped_none := fn(given: Result(?$T, union { empty; })) -> b8 {
    return given is .value(.none);
};

const main := fn() {
    report(first_even(4) is .value(.some(4)), "the wrap chains outer first");
    report(first_even(3) is .value(.none), "an inferred literal resolves against the payload when the union has none");
    report(first_even(0) is .error(.empty), "the error is built by name");
    let kept: ?u32 = 6;
    let passed: Result(?u32, union { empty; }) = kept;
    report(passed is .value(.some(6)), "a value of the payload's type wraps once");
    let again: ?u32 = kept;
    report(again is .some(6), "a value of the expected type passes through");
    let present: ?u32 = 5;
    report(or_default(present, 1) == 5, "?$T given a ?u32 binds T = u32 and passes it through");
    let bare: u32 = 6;
    report(or_default(bare, 1) == 6, "?$T given a u32 binds T = u32 and wraps");
    let unset: ?Mode = .none;
    report(unset is .none and not (unset is .some(_)), "none is always the optional's");
    let quick: ?Mode = .fast;
    report(quick is .some(.fast), "a literal the union lacks resolves against the payload");
    report(payload_size(present) == meta.size_of(u32), "Result(?$T, E) given a ?u32 binds T = u32 at the outer payload");
    let absent: ?u32 = .none;
    report(wrapped_none(absent), "the ?u32 wraps once into .value, never as T = ?u32 into .value(.some(...))");
};
"#;
    algebraic_reports(
        "r120_wrap_chain_and_binding",
        source,
        &[
            "the wrap chains outer first",
            "an inferred literal resolves against the payload when the union has none",
            "the error is built by name",
            "a value of the payload's type wraps once",
            "a value of the expected type passes through",
            "?$T given a ?u32 binds T = u32 and passes it through",
            "?$T given a u32 binds T = u32 and wraps",
            "none is always the optional's",
            "a literal the union lacks resolves against the payload",
            "Result(?$T, E) given a ?u32 binds T = u32 at the outer payload",
            "the ?u32 wraps once into .value, never as T = ?u32 into .value(.some(...))",
        ],
    );
}

#[test]
fn r120_type_parameter_binds_by_equality_never_by_conversion() {
    let pick = "scope main;

const pick := fn(first: $T, second: $T) -> T {
    return first;
};

const same := fn(left: u32, right: u32) -> u32 {
    return pick(left, right);
};
";
    algebraic_checks_clean(pick, "two arguments of one type bind $T");
    let mixed =
        format!("{pick}\nconst chosen := fn(small: u8, wide: u32) -> u32 {{\n    return pick(small, wide);\n}};\n");
    algebraic_one_error(&mixed, Some("pick(small, wide)"), &[], "a u8 and a u32 for one $T called by name");
    let constructor = "scope main;

const meta := scope \"std/meta\";

const payload_size := fn(value: $M($A)) -> u64 {
    return meta.size_of(A);
};

const plain := fn(count: u32) -> u64 {
    return payload_size(count);
};
";
    algebraic_one_error(
        constructor,
        Some("payload_size(count)"),
        &["count"],
        "an argument that is no generic instance",
    );
    let written = "scope main;

const tagged := fn(value: $M(u32)) -> b8 {
    return true;
};

const narrow := fn(count: ?u16) -> b8 {
    return tagged(count);
};
";
    algebraic_one_error(
        written,
        Some("tagged(count)"),
        &[],
        "$M(u32) given a ?u16: an argument written out must be equal",
    );
}

#[test]
fn r120_one_of_builds_a_union_of_implicit_variants_named_by_type() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const token_size := fn(token: OneOf(String, s64)) -> u64 {
    return switch token {
        case .String(text): { text.count };
        case .s64(_): { 8 };
    };
};

const main := fn() {
    let word: String = "four";
    let number: s64 = -3;
    report(token_size(word) == 4, "a String wraps into .String");
    report(token_size(number) == 8, "an s64 wraps into .s64");
    let nested: OneOf(s64, OneOf(String, s64)) = number;
    let flat: OneOf(String, s64) = nested;
    report(flat is .s64(-3), "nested OneOfs flatten, repeats and order ignored");
    let named: OneOf(.{ bytes = Slice(*u8), count = u64 }) = word.count;
    report(named is .count(4), "a payload without a plain name takes one in the named form");
};
"#;
    algebraic_reports(
        "r120_one_of",
        source,
        &[
            "a String wraps into .String",
            "an s64 wraps into .s64",
            "nested OneOfs flatten, repeats and order ignored",
            "a payload without a plain name takes one in the named form",
        ],
    );
    let converting = "scope main;

const wide := fn(value: OneOf(u32, u64)) -> b8 {
    return value is .u32(_);
};
";
    algebraic_one_error(converting, Some("OneOf(u32, u64)"), &[], "a payload that converts into another");
    let asserted = "scope main;

const text_of := fn(token: OneOf(String, s64)) -> String {
    return token as String;
};
";
    algebraic_one_error(asserted, Some("token as String"), &[], "a OneOf is narrowed by patterns, never by as");
    let generic = "scope main;

const either := fn(value: OneOf($T, String)) -> b8 {
    return value is .String(_);
};
";
    algebraic_one_error(generic, Some("OneOf($T, String)"), &[], "a $T inside a OneOf parameter");
    let shared = "scope main;

const counted := fn(value: OneOf(u32, OneOf(.{ u32 = String }))) -> b8 {
    return value is .u32(_);
};
";
    algebraic_one_error(
        shared,
        Some("OneOf(u32, OneOf("),
        &["u32"],
        "two payloads sharing a name once the nested OneOf flattens",
    );
}

#[test]
fn r037_enum_values_number_from_zero_and_convert_both_ways() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Step := enum u8 {
    first;
    jump = 5;
    after;
};

const Offset := enum s8 {
    below = -1;
    level;
};

const Code := enum open u16 {
    ok;
    missing = 404;
};

const DIRECTION_COUNT := meta.values(Direction).count;

const code_text := fn(code: Code) -> String {
    return switch code {
        case .ok: { "ok" };
        case .missing: { "missing" };
        case _: { "other" };
    };
};

const keyed := fn(key: $K) -> b8
requires K: Hashable and K: Equatable
{
    return key == key;
};

const main := fn() {
    report(meta.enum_value(Step.first) == 0, "the first value is 0");
    report(meta.enum_value(Step.jump) == 5, "= n states a value");
    report(meta.enum_value(Step.after) == 6, "a value without = n is the previous plus one");
    report(meta.enum_value(Offset.below) == -1 and meta.enum_value(Offset.level) == 0, "a signed backing type holds negatives");
    report(Direction.from_value(2) is .some(.south), "from_value finds a named value");
    report(Direction.from_value(9) is .none, "a closed enum holds only the values it lists");
    report(code_text(Code.missing) == "missing", "an open enum names its values");
    if let .some(code) := Code.from_value(500) {
        report(meta.enum_value(code) == 500 and code_text(code) == "other", "an open enum holds a value it does not name");
    } else {
        report(false, "an open enum holds a value it does not name");
    }
    report(meta.size_of(u32[DIRECTION_COUNT]) == 16, "meta.values is known while compiling");
    report(meta.values(Direction)[0] == .north and meta.values(Direction)[3] == .west, "meta.values is in declaration order");
    report(Direction.east == meta.values(Direction)[1] and Direction.east != .west, "an enum is Equatable by value");
    report(keyed(Direction.west), "an enum is Hashable by value");
};
"#;
    algebraic_reports(
        "r037_enum_values",
        source,
        &[
            "the first value is 0",
            "= n states a value",
            "a value without = n is the previous plus one",
            "a signed backing type holds negatives",
            "from_value finds a named value",
            "a closed enum holds only the values it lists",
            "an open enum names its values",
            "an open enum holds a value it does not name",
            "meta.values is known while compiling",
            "meta.values is in declaration order",
            "an enum is Equatable by value",
            "an enum is Hashable by value",
        ],
    );
}

#[test]
fn r037_enum_is_ordered_only_where_its_scope_attaches_compare() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Level := enum u8 {
    low;
    middle;
    high;
};

const Level.compare := fn(left: *Level, right: *Level) -> Order {
    let left_value := meta.enum_value(left);
    let right_value := meta.enum_value(right);
    return left_value.compare(&right_value);
};

const main := fn() {
    report(Level.low < Level.high and not (Level.high < Level.middle), "compare attached gives the order");
};
"#;
    algebraic_reports("r037_enum_order", source, &["compare attached gives the order"]);
    let unordered = "scope main;

const Direction := enum u8 {
    north;
    east;
};

const before := fn() -> b8 {
    return Direction.north < Direction.east;
};
";
    algebraic_one_error(unordered, Some("Direction.north < Direction.east"), &[], "an enum is not Ordered by itself");
    let required = "scope main;

const Direction := enum u8 {
    north;
    east;
};

const ordered := fn(first: $K, second: K) -> b8
requires K: Ordered
{
    return first < second;
};

const before := fn() -> b8 {
    return ordered(Direction.north, Direction.east);
};
";
    algebraic_one_error(
        required,
        Some("ordered(Direction.north"),
        &["Ordered"],
        "an enum without compare meets no Ordered",
    );
}

#[test]
fn r037_open_enum_states_its_type_and_values_are_non_negative_unless_signed() {
    let open = "scope main;

const Code := enum open {
    ok;
    missing = 404;
};
";
    algebraic_one_error(open, Some("enum open {"), &[], "an open enum states its backing type");
    let stated = "scope main;

const Code := enum open u16 {
    ok;
    missing = 404;
};
";
    algebraic_checks_clean(stated, "an open enum with its type");
    let negative = "scope main;

const Offset := enum u8 {
    below = -1;
    level;
};
";
    algebraic_one_error(negative, Some("below = -1"), &[], "a negative value over an unsigned backing type");
    let signed = "scope main;

const Offset := enum s8 {
    below = -1;
    level;
};
";
    algebraic_checks_clean(signed, "a negative value over a signed backing type");
}

#[test]
fn r239_b1_is_read_and_written_by_value_and_widens_to_b8() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Tile := struct {
    visible: b1;
    solid: b1;
    selected: b1;
    height: u8;
};

const reveal := fn(tile: *mut Tile) {
    tile.visible = true;
    tile.selected = true;
};

const passes := fn(open: b8) -> b8 {
    return open;
};

const main := fn() {
    let mut tile: Tile = .{ visible = false, solid = true, selected = false, height = 3 };
    reveal(&mut tile);
    report(tile.visible and tile.selected, "a *mut to its struct writes a b1");
    report(tile.solid and tile.height == 3, "the other fields keep their values");
    report(passes(tile.solid), "a b1 passes for a b8");
    let wide: b8 = tile.visible;
    report(wide, "a b1 widens to b8 in an initializer");
    if tile.visible and not tile.solid {
        report(false, "if, and, or and not read a b1");
    } else {
        report(tile.visible or tile.solid, "if, and, or and not read a b1");
    }
    let mut flags := meta.zero(b1[192]);
    flags[3] = true;
    flags[63] = true;
    flags[64] = true;
    flags[130] = true;
    let copied := flags[3];
    flags[3] = false;
    report(copied and not flags[3], "an element of b1[N] is read by value");
    report(flags[63] and not flags[0] and not flags[62], "each element is its own bit");
    report(flags[64] and flags[130] and not flags[65] and not flags[129] and not flags[131], "bits past a word read");
};
"#;
    algebraic_reports(
        "r239_b1_values",
        source,
        &[
            "a *mut to its struct writes a b1",
            "the other fields keep their values",
            "a b1 passes for a b8",
            "a b1 widens to b8 in an initializer",
            "if, and, or and not read a b1",
            "an element of b1[N] is read by value",
            "each element is its own bit",
            "bits past a word read",
        ],
    );
}

#[test]
fn r239_b1_has_no_address() {
    let whole = "scope main;

const Tile := struct {
    visible: b1;
    height: u8;
};

const height_of := fn(tile: *Tile) -> u8 {
    return tile.height;
};

const raised := fn(given: Tile) -> u8 {
    let tile := given;
    let height := &tile.height;
    return height_of(&tile) + *height;
};
";
    algebraic_checks_clean(whole, "& takes the struct and its other fields");
    let field = "scope main;

const Tile := struct {
    visible: b1;
    height: u8;
};

const shown := fn(tile: *Tile) -> b8 {
    let visible := &tile.visible;
    return *visible;
};
";
    algebraic_one_error(field, Some("&tile.visible"), &[], "& on a b1 field");
    let element = "scope main;

const meta := scope \"std/meta\";

const flipped := fn() -> b8 {
    let mut flags := meta.zero(b1[8]);
    let flag := &mut flags[2];
    *flag = true;
    return flags[2];
};
";
    algebraic_one_error(element, Some("&mut flags[2]"), &[], "&mut on an element of b1[N]");
}

#[test]
fn r213_struct_literal_given_to_a_type_parameter_is_structural() {
    let structural = "scope main;

const width_of := fn(value: $T) -> u32 {
    return value.x;
};

const same := fn(first: $T, second: T) -> b8 {
    return true;
};

const measured := fn(x: u32) -> u32 {
    let other: u32 = 2;
    if same(.{ x }, .{ x = other }) {
        return width_of(.{ x });
    }
    return 0;
};
";
    algebraic_checks_clean(structural, "two .{ x } literals given to $T parameters are one structural type");
    let nominal = "scope main;

const Point := struct {
    x: u32;
};

const pointed := fn(value: $T) -> Point {
    return value;
};

const made := fn(x: u32) -> Point {
    return pointed(.{ x });
};
";
    algebraic_one_error(
        nominal,
        None,
        &["Point"],
        "the structural struct a $T binds never converts to a nominal one with the same fields",
    );
}

#[test]
fn r213_trace_handle_is_empty_until_recorded_and_no_part_of_the_value() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";
const error := scope "std/error";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Exhausted := union {
    out_of_memory;
};

const Full := union {
    full;
};

const reserve := fn(count: u32) -> Result(u32, error.Error) {
    if count > 8 {
        let failure: Exhausted = .out_of_memory;
        return .error(failure);
    }
    return .value(count);
};

const main := fn() {
    let empty := meta.default(error.Trace);
    let built: union { full; } = .full;
    report(meta.trace(&built) == empty, "a literal builds the empty trace");
    let number: s64 = 4;
    let token: OneOf(String, s64) = number;
    report(meta.trace(&token) == empty, "a wrap builds the empty trace");
    report(meta.size_of(Exhausted) < meta.size_of(union { out_of_memory; }), "a const-bound union carries no trace handle");
    let structural := meta.type_info(union { full; });
    let nominal := meta.type_info(Full);
    report(meta.variants(union { full; }).count == meta.variants(Full).count, "meta.variants leaves the handle out");
    report(structural.fields.count == nominal.fields.count, "meta.type_info's fields leave the handle out");
    report(structural.variants.count == nominal.variants.count, "meta.type_info's variants leave the handle out");
    if let .error(failure) := reserve(9) {
        report(failure.name == "out_of_memory", "a const-bound error converts into error.Error by variant name");
    } else {
        report(false, "a const-bound error converts into error.Error by variant name");
    }
};
"#;
    algebraic_reports(
        "r213_trace_handle",
        source,
        &[
            "a literal builds the empty trace",
            "a wrap builds the empty trace",
            "a const-bound union carries no trace handle",
            "meta.variants leaves the handle out",
            "meta.type_info's fields leave the handle out",
            "meta.type_info's variants leave the handle out",
            "a const-bound error converts into error.Error by variant name",
        ],
    );
}

#[test]
fn r214_tree_in_an_arena_clones_deep_into_another_arena() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";
const arena := scope "std/arena";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Expr := struct {
    value: s64 = 0;
    operands: Slice(*mut Expr) = .{};
};

const total := fn(tree: *Expr) -> s64 {
    let mut sum: s64 = tree.value;
    for operand in tree.operands {
        sum += total(operand);
    }
    return sum;
};

const tree_build := fn(memory: *mut arena.Arena) -> Result(Expr, arena.OutOfMemory) {
    let leaves := memory.push_slice(Expr, 2)!;
    leaves[0].value = 2;
    leaves[1].value = 5;
    return .{ value = 1, operands = leaves };
};

const Copies := struct {
    copied: s64;
    original: s64;
    separate: b8;
};

const copies_made := fn() -> Result(Copies, arena.OutOfMemory) {
    let mut first := arena.Arena.create(.{ capacity_bytes = 65536 })!;
    let mut second := arena.Arena.create(.{ capacity_bytes = 65536 })!;
    let tree := tree_build(&mut first)!;
    let copied := meta.clone_deep(tree, &mut second)!;
    tree.operands[0].value = 100;
    tree.operands[1].value = 100;
    let separate := not meta.same(&copied.operands[0], &tree.operands[0])
        and not meta.same(&copied.operands[1], &tree.operands[1]);
    let original := total(&tree);
    first.destroy();
    let sum := total(&copied);
    second.destroy();
    return .{ copied = sum, original = original, separate = separate };
};

const main := fn() {
    if let .value(copies) := copies_made() {
        report(copies.original == 201, "the original tree takes the new values");
        report(copies.copied == 8, "the copy keeps the values it was made with and outlives the first arena");
        report(copies.separate, "the copy's nodes are new nodes, not the original's");
    } else {
        report(false, "the arenas reserve");
    }
};
"#;
    algebraic_reports(
        "r214_clone_deep",
        source,
        &[
            "the original tree takes the new values",
            "the copy keeps the values it was made with and outlives the first arena",
            "the copy's nodes are new nodes, not the original's",
        ],
    );
}

#[test]
fn r120_mismatch_names_the_binding_an_earlier_argument_made() {
    let source = "scope main;

const apply := fn(value: $A, transform: fn(item: A) -> A) -> A {
    return transform(value);
};

const halve := fn(item: u16) -> u16 {
    return item / 2;
};

const used := fn(count: u32) -> u32 {
    return apply(count, halve);
};
";
    algebraic_one_error(
        source,
        Some("apply(count, halve)"),
        &["A", "u32", "value", "transform"],
        "`A` is `u32` from `value`, so `transform` must take a `u32`",
    );
}

#[test]
fn r120_type_parameters_bind_pointees_constructors_and_operand_joins() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const Triple := union(A: type, B: type, C: type) {
    first: A;
    second: B;
    third: C;
};

const read := fn(value: $T) -> T {
    return value;
};

const through := fn(pointer: *$T) -> T {
    return *pointer;
};

const pair_size := fn(value: $M($A, $B)) -> u64 {
    return meta.size_of(A) * 100 + meta.size_of(B);
};

const rest_fixed := fn(value: $M($A, $B)) -> u64 {
    return meta.size_of(M(u8, u8));
};

const rebuilt_size := fn(value: $M($A)) -> u64 {
    return meta.size_of(M(u64));
};

const payload_size := fn(value: $M($A)) -> u64 {
    return meta.size_of(A);
};

const main := fn() {
    let mut count: u32 = 7;
    report(read(&count) == 7, "a bare $T given a *u32 binds T = u32 and reads");
    report(through(&mut count) == 7, "*$T given a *mut u32 binds T = u32");
    let pair: Either(u8, u32) = .left(1);
    report(pair_size(pair) == 104, "$M($A, $B) binds the first two type parameters in order");
    let triple: Triple(u8, u8, u64) = .first(1);
    report(rest_fixed(triple) == meta.size_of(Triple(u8, u8, u64)), "M fixes the rest");
    let maybe: ?u16 = 2;
    report(payload_size(maybe) == 2, "$M($A) binds Option and its payload");
    let result: Result(u64, union { empty; }) = 3;
    report(payload_size(result) == 8, "$M($A) binds the first type parameter of a Result");
    let fixed: u32[4] = .{ 1, 2, 3, 4 };
    report(payload_size(fixed) == 4, "$M($A) binds Array(u32, 4) as A = u32");
    report(rebuilt_size(maybe) == meta.size_of(?u64), "a bound M applies as M(u64)");
    let small: u8 = 200;
    let wide: u32 = 100;
    report(small + wide == 300, "(_ + _) over $T given a u8 and a u32 binds T = u32");
};
"#;
    algebraic_reports(
        "r120_binding_forms",
        source,
        &[
            "a bare $T given a *u32 binds T = u32 and reads",
            "*$T given a *mut u32 binds T = u32",
            "$M($A, $B) binds the first two type parameters in order",
            "M fixes the rest",
            "$M($A) binds Option and its payload",
            "$M($A) binds the first type parameter of a Result",
            "$M($A) binds Array(u32, 4) as A = u32",
            "a bound M applies as M(u64)",
            "(_ + _) over $T given a u8 and a u32 binds T = u32",
        ],
    );
}

#[test]
fn r120_binding_fails_through_two_implicit_variants_or_too_few_type_parameters() {
    let single = "scope main;

const Single := union(T: type) {
    @implicit only: T;
    empty;
};

const held := fn(value: Single($T)) -> b8 {
    return value is .only(_);
};

const used := fn(count: u32) -> b8 {
    return held(count);
};
";
    algebraic_checks_clean(single, "$T binds through one implicit variant's payload");
    let choice = "scope main;

const Choice := union(T: type) {
    @implicit first: T;
    @implicit second: T;
};

const chosen := fn(value: Choice($T)) -> b8 {
    return value is .first(_);
};

const used := fn(count: u32) -> b8 {
    return chosen(count);
};
";
    algebraic_one_error(
        choice,
        Some("chosen(count)"),
        &["first", "second"],
        "two implicit variants of one union binding $T",
    );
    let fewer = "scope main;

const meta := scope \"std/meta\";

const pair_size := fn(value: $M($A, $B)) -> u64 {
    return meta.size_of(A) + meta.size_of(B);
};

const single := fn(maybe: ?u16) -> u64 {
    return pair_size(maybe);
};
";
    algebraic_one_error(
        fewer,
        Some("pair_size(maybe)"),
        &["maybe"],
        "$M($A, $B) given an instance with one type parameter fails to bind",
    );
}

#[test]
fn r120_declared_conversion_never_chains() {
    let declarations = "scope main;

const Feet := struct {
    value: u32;
};

const Meters := struct {
    value: u32;
};

const Yards := struct {
    value: u32;
};

@implicit
const meters_of := fn(feet: Feet) -> Meters {
    return .{ value = feet.value };
};

@implicit
const yards_of := fn(meters: Meters) -> Yards {
    return .{ value = meters.value };
};

const as_meters := fn(feet: Feet) -> Meters {
    return feet;
};
";
    algebraic_checks_clean(declarations, "one declared conversion applies at a return");
    let chained = format!("{declarations}\nconst as_yards := fn(feet: Feet) -> Yards {{\n    return feet;\n}};\n");
    algebraic_one_error(&chained, Some("return feet"), &[], "two declared conversions never chain");
}

#[test]
fn r120_none_is_built_only_by_name_and_zero_only_for_a_pointer_optional() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const main := fn() {
    let address := meta.zero(?*u8);
    report(address is .none, "meta.zero of ?*u8 is .none, the null address");
    let inner: ?u32 = .none;
    let outer: ??u32 = inner;
    report(outer is .some(.none), "a wrap of an inner .none never yields the outer .none");
    report(meta.default(?u32) is .none, "the default of every optional is .none");
};
"#;
    algebraic_reports(
        "r120_zero_none",
        source,
        &[
            "meta.zero of ?*u8 is .none, the null address",
            "a wrap of an inner .none never yields the outer .none",
            "the default of every optional is .none",
        ],
    );
    let tagged = "scope main;

const meta := scope \"std/meta\";

const absent := fn() -> b8 {
    let count := meta.zero(?u32);
    return count is .none;
};
";
    let null = "scope main;

const absent := fn() -> b8 {
    let address: ?*u8 = null;
    return address is .none;
};
";
    algebraic_one_error(null, Some("= null"), &["null"], "there is no null: nothing builds .none but .none");
    algebraic_one_error(
        tagged,
        Some("meta.zero(?u32)"),
        &[],
        "meta.zero refuses a tagged optional, so zero bytes never read as .none",
    );
}

#[test]
fn r120_nya_fix_drops_a_written_wrap_where_the_wrap_applies() {
    let source = "scope main;

const found := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return .value(count);
};

const bound := fn(count: u32) -> ?u32 {
    let wrapped: ?u32 = .some(count);
    return wrapped;
};

const present := fn(bound: ?u32) -> b8 {
    return bound is .some(_);
};
";
    let fixed = "scope main;

const found := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return count;
};

const bound := fn(count: u32) -> ?u32 {
    let wrapped: ?u32 = count;
    return wrapped;
};

const present := fn(bound: ?u32) -> b8 {
    return bound is .some(_);
};
";
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["fix".to_owned(), SOURCE_PATH.to_owned()], &platform);
    assert_eq!(code, 0, "nya fix: {}", String::from_utf8_lossy(&console.output()));
    let rewritten = platform.files.read(Path::new(SOURCE_PATH)).expect("the fixed file reads");
    assert_eq!(String::from_utf8_lossy(&rewritten), fixed, "return .value(x) and .some(x) lose their written wrap");
}

#[test]
fn r037_c_layout_enum_states_its_type() {
    let unstated = "scope main;

@c_layout
const Mode := enum {
    off;
    on;
};
";
    algebraic_one_error(unstated, Some("enum {"), &[], "a @c_layout enum without a backing type");
    let stated = "scope main;

@c_layout
const Mode := enum u32 {
    off;
    on;
};
";
    algebraic_checks_clean(stated, "a @c_layout enum stating u32");
}

#[test]
fn r239_bit_views_are_std_bits_and_slice_of_b1_cannot_exist() {
    let views = "scope main;

const bits := scope \"std/bits\";
const iter := scope \"std/iter\";

const solid_count := fn(walls: bits.BitSlice) -> u64 {
    return bits.ones(walls) |> iter.count();
};

const both_set := fn(walls: bits.BitSlice, flags: bits.BitSet, index: u64) -> b8 {
    return walls[index] and flags[index];
};
";
    algebraic_checks_clean(views, "BitSlice and BitSet index, and bits.ones walks the set bits");
    let slice = "scope main;

const first := fn(flags: Slice(*b1)) -> b8 {
    return flags[0];
};
";
    algebraic_one_error(slice, Some("Slice(*b1)"), &[], "Slice(*b1) cannot exist");
}

// P6: patterns, `switch` and its coverage, `if` and `switch` as values, `noreturn`, the discard and `const _`.

/// `nya check -format json` over `source` with `arguments` after it, on a platform holding `std/`: the exit code and
/// every event.
fn program_check_events(source: &str, arguments: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut line: Vec<String> = ["check", SOURCE_PATH, "-format", "json"].map(str::to_owned).to_vec();
    line.extend(arguments.iter().map(|argument| (*argument).to_owned()));
    let code = cli::run(&line, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("every line is one JSON event: {line}")))
        .collect();
    (code, events)
}

/// `nya check` over one program: the exit code and its diagnostics.
fn program_check(source: &str) -> (u8, Vec<serde_json::Value>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

/// The 1-based line of the one line of `source` holding `needle`.
fn line_holding(source: &str, needle: &str) -> u64 {
    let lines: Vec<usize> =
        source.lines().enumerate().filter(|(_, line)| line.contains(needle)).map(|(index, _)| index + 1).collect();
    assert_eq!(lines.len(), 1, "`{needle}` stands on exactly one line of the program:\n{source}");
    u64::try_from(lines[0]).expect("a line number fits")
}

/// `source` with its one occurrence of `from` replaced by `to`.
fn variant(source: &str, from: &str, to: &str) -> String {
    assert_eq!(source.matches(from).count(), 1, "`{from}` stands once in the program:\n{source}");
    source.replacen(from, to, 1)
}

/// Asserts `source` checks with no diagnostic.
fn assert_program_checks(source: &str, what: &str) {
    let (code, diagnostics) = program_check(source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{what} checks: {diagnostics:?}\n{source}");
}

/// Asserts `source` fails with exactly one diagnostic, an error, and returns it.
fn one_error(source: &str, what: &str) -> serde_json::Value {
    let (code, diagnostics) = program_check(source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}\n{source}");
    let diagnostic = diagnostics.into_iter().next().expect("one diagnostic");
    assert_eq!(diagnostic["severity"], "error", "{what} is an error");
    diagnostic
}

/// Asserts `source` fails with exactly one error whose primary span stands on the line holding `needle`.
fn program_one_error_at(source: &str, needle: &str, what: &str) -> serde_json::Value {
    let expected = line_holding(source, needle);
    let diagnostic = one_error(source, what);
    let line = primary_of(&diagnostic)["line"].as_u64();
    assert_eq!(line, Some(expected), "{what}: the error is at `{needle}`");
    diagnostic
}

/// Asserts `source` fails with exactly one error whose primary span lies inside the text that starts at `start` and
/// ends with the first `end` after it, where the specs place it no closer.
fn one_error_within(source: &str, start: &str, end: &str, what: &str) -> serde_json::Value {
    assert_eq!(source.matches(start).count(), 1, "`{start}` stands once in the program:\n{source}");
    let from = source.find(start).expect("the start stands");
    let to = from + source[from..].find(end).expect("the end follows the start") + end.len();
    let diagnostic = one_error(source, what);
    let primary = primary_of(&diagnostic);
    let range = (primary["byte_start"].as_u64(), primary["byte_end"].as_u64());
    let (from, to) = (u64::try_from(from).expect("an offset fits"), u64::try_from(to).expect("an offset fits"));
    assert!(
        matches!(range, (Some(start), Some(end)) if from <= start && end <= to),
        "{what}: the error lies in bytes {from}..{to}: {diagnostic}"
    );
    diagnostic
}

/// Asserts some span of `diagnostic` covers the byte at `offset` of the source.
fn assert_names(diagnostic: &serde_json::Value, offset: usize, what: &str) {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    let offset = u64::try_from(offset).expect("an offset fits");
    let covered = spans.iter().any(|span| {
        let (start, end) = (span["byte_start"].as_u64(), span["byte_end"].as_u64());
        matches!((start, end), (Some(start), Some(end)) if start <= offset && offset < end)
    });
    assert!(covered, "{what}: a span names byte {offset}: {diagnostic}");
}

/// `source` with every edit `diagnostic` offers applied, by its byte range.
fn edits_applied(source: &str, diagnostic: &serde_json::Value) -> String {
    let mut edits: Vec<(usize, usize, String)> = diagnostic["edits"]
        .as_array()
        .expect("a diagnostic carries its edits")
        .iter()
        .map(|edit| {
            let offset = |field: &str| {
                usize::try_from(edit["span"][field].as_u64().expect("an edit's span has its byte range"))
                    .expect("an offset fits")
            };
            let text = edit["text"].as_str().expect("an edit has its text").to_owned();
            (offset("byte_start"), offset("byte_end"), text)
        })
        .collect();
    assert!(!edits.is_empty(), "the diagnostic offers its fix as an edit: {diagnostic}");
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut fixed = source.to_owned();
    for (start, end, text) in edits {
        fixed.replace_range(start..end, &text);
    }
    fixed
}

const CONSTANT_PATTERNS: &str = r#"scope main;

const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Point := struct {
    x: s32;
    y: s32;
};

const LIMIT: u8 = 9;
const ENABLED: b8 = true;
const QUIT_KEY: char = 'q';
const HOME: Direction = .north;
const QUIT := "quit";
const ORIGIN := Point.{ x = 0, y = 0 };

const count_kind := fn(count: u8) -> u8 {
    return switch count {
        case 0: { 0 };
        case LIMIT: { 2 };
        case _: { 1 };
    };
};

const flag_kind := fn(flag: b8) -> u8 {
    return switch flag {
        case ENABLED: { 1 };
        case false: { 0 };
    };
};

const key_kind := fn(key: char) -> u8 {
    return switch key {
        case QUIT_KEY: { 1 };
        case 'h': { 2 };
        case _: { 0 };
    };
};

const direction_kind := fn(direction: Direction) -> u8 {
    return switch direction {
        case HOME: { 1 };
        case .east, .south, .west: { 0 };
    };
};

const word_kind := fn(word: String) -> u8 {
    return switch word {
        case QUIT: { 1 };
        case "help": { 2 };
        case _: { 0 };
    };
};
"#;

const ORIGIN_SWITCH: &str = "
const at_origin := fn(point: Point) -> b8 {
    return switch point {
        case ORIGIN: { true };
        case _: { false };
    };
};
";

#[test]
fn r212_constant_patterns_match_by_value_and_any_other_constant_offers_a_guard() {
    assert_program_checks(CONSTANT_PATTERNS, "constants of an integer, b8, char, enum and String type as patterns");
    let by_value = variant(CONSTANT_PATTERNS, "case .east, .south, .west: { 0 };", "case .east, .south: { 0 };");
    program_one_error_at(&by_value, "switch direction", "HOME matches .north alone, so .west is missing");
    let struct_constant = format!("{CONSTANT_PATTERNS}{ORIGIN_SWITCH}");
    let diagnostic = program_one_error_at(&struct_constant, "case ORIGIN", "a struct constant as a pattern");
    assert_program_checks(&edits_applied(&struct_constant, &diagnostic), "the offered guard");
}

const RANGE_PATTERNS: &str = r#"scope main;

const LIMIT: u8 = 9;

const grade := fn(score: u8) -> u8 {
    return switch score {
        case 0: { 0 };
        case 1..5: { 1 };
        case 5..=LIMIT: { 2 };
        case _: { 3 };
    };
};

const letter := fn(character: char) -> u8 {
    return switch character {
        case 'a'..='z': { 1 };
        case 'A'..'[': { 2 };
        case _: { 0 };
    };
};

const sign := fn(ratio: f32) -> u8 {
    return switch ratio {
        case negative if negative < 0.0: { 1 };
        case _: { 0 };
    };
};

const Span := struct(T: type) {
    start: T;
    end: T;
};

const (_ in _) := fn(value: $T, span: *Span(T)) -> b8
{
    return value >= span.start and value < span.end;
};

const within := fn(score: u32, span: *Span(u32)) -> u8 {
    return switch score {
        case inside if inside in span: { 1 };
        case _: { 0 };
    };
};

const FIRST := "a";
const LAST := "m";

const word_rank := fn(word: String) -> u8 {
    return switch word {
        case early if early == FIRST: { 1 };
        case late if late == LAST: { 2 };
        case _: { 0 };
    };
};
"#;

const FLOAT_GUARD: &str = "        case negative if negative < 0.0: { 1 };";

#[test]
fn r212_ranges_match_integer_and_character_constants_and_no_float_is_a_pattern() {
    assert_program_checks(
        RANGE_PATTERNS,
        "a..b and a..=b over integer and character constants, a float and a library type through a guard",
    );
    let literal = variant(RANGE_PATTERNS, FLOAT_GUARD, "        case 0.0: { 1 };");
    program_one_error_at(&literal, "case 0.0", "a float literal as a pattern");
    let constant = variant(
        &variant(RANGE_PATTERNS, FLOAT_GUARD, "        case HALF: { 1 };"),
        "const LIMIT: u8 = 9;\n",
        "const LIMIT: u8 = 9;\nconst HALF: f32 = 0.5;\n",
    );
    program_one_error_at(&constant, "case HALF", "a float constant as a pattern");
    let range = variant(RANGE_PATTERNS, FLOAT_GUARD, "        case 0.0..1.0: { 1 };");
    program_one_error_at(&range, "case 0.0..1.0", "a float range as a pattern");
    let bound = format!(
        "{RANGE_PATTERNS}\nconst below := fn(score: u8, bound: u8) -> u8 {{\n    return switch score {{\n        case 0..bound: {{ 1 }};\n        case _: {{ 0 }};\n    }};\n}};\n"
    );
    program_one_error_at(&bound, "case 0..bound", "a range pattern over a bound that is no constant");
    let library = variant(RANGE_PATTERNS, "case early if early == FIRST: { 1 };", "case FIRST..LAST: { 1 };");
    program_one_error_at(
        &library,
        "case FIRST..LAST",
        "a String, a library type, matched by a range pattern of its constants",
    );
}

const RANGE_ENDS: &str = r#"scope main;

const ends := fn(score: u8, letter: char) {
    switch score {
        case 1..5: { };
        case 5: { };
        case _: { };
    }
    switch letter {
        case 'a'..'e': { };
        case 'e': { };
        case _: { };
    }
};
"#;

#[test]
fn r212_a_range_excludes_its_end_and_an_inclusive_range_holds_it() {
    assert_program_checks(RANGE_ENDS, "5 after 1..5 and 'e' after 'a'..'e', each end left to the next arm");
    let integer = variant(RANGE_ENDS, "case 1..5: { };", "case 1..=5: { };");
    program_one_error_at(&integer, "case 5: { };", "5 after 1..=5, which already holds it");
    let character = variant(RANGE_ENDS, "case 'a'..'e': { };", "case 'a'..='e': { };");
    program_one_error_at(&character, "case 'e': { };", "'e' after 'a'..='e', which already holds it");
}

#[test]
fn r212_a_slice_is_never_taken_apart_by_a_pattern() {
    let sliced = format!(
        "{RANGE_PATTERNS}\nconst head := fn(values: Slice(*u32)) -> u32 {{\n    return switch values {{\n        case [first, ..]: {{ first }};\n        case _: {{ 0 }};\n    }};\n}};\n"
    );
    program_one_error_at(&sliced, "case [first, ..]", "a slice-shaped pattern over a Slice(*u32)");
}

const SHAPE_PATTERNS: &str = r#"scope main;

const .{ println as say } := scope "std/io";

const Circle := struct {
    radius: f32;
};

const Shape := union {
    circle: Circle;
    rectangle: struct { width: f32; height: f32; };
    point;
};

const Point := struct {
    x: s32;
    y: s32;
};

const extent := fn(shape: Shape) -> f32 {
    return switch shape {
        case .circle(.{ radius }): { radius };
        case .rectangle(.{ width, .. }): { width };
        case .point: { 0.0 };
    };
};

const has_area := fn(shape: Shape) -> b8 {
    return switch shape {
        case .circle, .rectangle(_): { true };
        case .point: { false };
    };
};

const column := fn(point: Point) -> s32 {
    return switch point {
        case .{ x = 0, y }: { y };
        case .{ x as across, .. }: { across };
    };
};

const bounds := fn() -> (u32, u32) {
    return (1, 9);
};

const span := fn() -> u32 {
    let (low, high) := bounds();
    return high - low;
};

const greet := fn() {
    say("hello");
};
"#;

#[test]
fn r212_variant_struct_scope_and_tuple_patterns_bind_names() {
    assert_program_checks(SHAPE_PATTERNS, ".variant, .variant(pattern), .{ } over a struct and a scope, and (a, b)");
    let unnamed = variant(SHAPE_PATTERNS, "case .{ x as across, .. }", "case .{ x as across }");
    program_one_error_at(&unnamed, "case .{ x as across }", "a struct pattern without `..` names every field");
    let rest = variant(SHAPE_PATTERNS, "const .{ println as say } :=", "const .{ println as say, .. } :=");
    program_one_error_at(&rest, "println as say, ..", "a scope pattern takes no `..`");
    let payload = variant(SHAPE_PATTERNS, "case .circle(.{ radius }): { radius };", "case .circle(whole): { whole };");
    program_one_error_at(
        &payload,
        "case .circle(whole)",
        "a payload binds with the payload's type, Circle and not f32",
    );
    let tuple = variant(SHAPE_PATTERNS, "let (low, high) := bounds();", "let (low, high, extra) := bounds();");
    program_one_error_at(&tuple, "let (low, high, extra)", "a tuple pattern of three over a pair");
    let field = format!(
        "{SHAPE_PATTERNS}\nconst circle_read := fn(shape: Shape) -> Circle {{\n    return shape.circle;\n}};\n"
    );
    program_one_error_at(&field, "shape.circle;", "reading a union field by name does not exist");
}

const ALTERNATIVE_PATTERNS: &str = r#"scope main;

const Reading := union {
    celsius: s32;
    kelvin: s32;
    label: String;
};

const Slot := union {
    shared: *u32;
    owned: *mut u32;
};

const degrees := fn(reading: Reading) -> s32 {
    return switch reading {
        case .celsius(amount), .kelvin(amount): { amount };
        case .label(_): { 0 };
    };
};

const slot_read := fn(slot: Slot) -> u32 {
    return switch slot {
        case .shared(target): { target };
        case .owned(target): { target };
    };
};
"#;

#[test]
fn r212_alternatives_bind_only_names_both_bind_each_of_one_type_and_mutability() {
    assert_program_checks(ALTERNATIVE_PATTERNS, "case p1, p2 binding one name of one type in both");
    let one_side = variant(ALTERNATIVE_PATTERNS, ".kelvin(amount): { amount }", ".kelvin(_): { amount }");
    program_one_error_at(&one_side, ".kelvin(_): { amount }", "a name only one alternative binds");
    let types = variant(
        ALTERNATIVE_PATTERNS,
        "        case .celsius(amount), .kelvin(amount): { amount };\n        case .label(_): { 0 };",
        "        case .celsius(amount), .label(amount): { 0 };\n        case .kelvin(_): { 0 };",
    );
    let diagnostic = program_one_error_at(&types, ".label(amount)", "a name bound as an s32 and as a String");
    for binding in [".celsius(amount)", ".label(amount)"] {
        let offset = types.find(binding).expect("the alternative stands") + binding.len() - "amount)".len();
        assert_names(&diagnostic, offset, "the error names both bindings");
    }
    let mutability = variant(
        ALTERNATIVE_PATTERNS,
        "        case .shared(target): { target };\n        case .owned(target): { target };",
        "        case .shared(target), .owned(target): { target };",
    );
    let diagnostic = program_one_error_at(&mutability, ".owned(target)", "a name bound as a *u32 and as a *mut u32");
    for binding in [".shared(target)", ".owned(target)"] {
        let offset = mutability.find(binding).expect("the alternative stands") + binding.len() - "target)".len();
        assert_names(&diagnostic, offset, "the error names both bindings");
    }
}

const SLOT_BUMP: &str = "
const slot_bump := fn(slot: Slot) {
    switch &slot {
        case .owned(target): { *target += 1; };
        case _: { };
    }
};
";

#[test]
fn r212_a_pointer_payload_binds_as_itself_through_a_pointer_never_as_a_pointer_to_a_pointer() {
    let bump = format!("{ALTERNATIVE_PATTERNS}{SLOT_BUMP}");
    assert_program_checks(&bump, "a write through a *mut u32 payload bound through a read-only *Slot");
    let shared = variant(&bump, "case .owned(target): { *target += 1; };", "case .shared(target): { *target += 1; };");
    program_one_error_at(&shared, "*target += 1;", "a write through a *u32 payload");
}

#[test]
fn r212_a_guard_is_ignored_by_the_coverage_check() {
    let guarded = "scope main;

const size := fn(found: ?u32) -> u32 {
    return switch found {
        case .some(count) if count > 3: { count };
        case .some(_): { 3 };
        case .none: { 0 };
    };
};
";
    assert_program_checks(guarded, "a guarded arm and an unguarded one over .some");
    let only_guarded = variant(guarded, "        case .some(_): { 3 };\n", "");
    program_one_error_at(&only_guarded, "switch found", ".some covered only under a guard");
}

const PATTERN_SITES: &str = r#"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const Cursor := struct {
    remaining: u32;
};

const find := fn(key: u32) -> ?u32 {
    if key == 0 {
        return .none;
    }
    return key;
};

const cursor_next := fn(cursor: *mut Cursor) -> ?u32 {
    if cursor.remaining == 0 {
        return .none;
    }
    cursor.remaining -= 1;
    return cursor.remaining;
};

const digit_value := fn(byte: u8) -> ?u32 {
    if byte < 48 or byte > 57 {
        return .none;
    }
    return u32.(byte - 48);
};

const found_or_two := fn(key: u32) -> u32 {
    let mut result: u32 = 1;
    if let .some(found) := find(key) {
        result = found;
    } else {
        result = 2;
    }
    return result;
};

const drained := fn(start: u32) -> u32 {
    let mut cursor: Cursor = .{ remaining = start };
    let mut sum: u32 = 0;
    while let .some(step) := cursor_next(&mut cursor) limit iterations 100 {
        sum += step;
    }
    return sum;
};

const spread := fn(points: Slice(*Point)) -> s32 {
    let mut sum: s32 = 0;
    for .{ x, y } in points {
        sum += x;
        sum -= y;
    }
    return sum;
};

const first_digit := fn(text: String) -> u32 {
    for byte in text.bytes() {
        let .some(digit) := digit_value(byte) else {
            continue;
        };
        return digit;
    }
    return 0;
};

const present := fn(key: u32) -> b8 {
    return find(key) is .some(_);
};
"#;

#[test]
fn r212_patterns_stand_in_if_let_while_let_for_let_else_and_is() {
    assert_program_checks(PATTERN_SITES, "patterns in if let, while let, for, let ... else and is");
    let refutable = format!(
        "{PATTERN_SITES}\nconst strict := fn(key: u32) -> u32 {{\n    let .some(exact) := find(key);\n    return exact;\n}};\n"
    );
    program_one_error_at(&refutable, "let .some(exact)", "a pattern that can fail in a plain let");
    let open_else = format!(
        "{PATTERN_SITES}\nconst loose := fn(key: u32) -> u32 {{\n    let .some(near) := find(key) else {{ }};\n    return near;\n}};\n"
    );
    program_one_error_at(&open_else, "let .some(near)", "a let ... else whose else does not end its path");
    let parenthesized = format!(
        "{PATTERN_SITES}\nconst settled := fn(flag: b8) -> u32 {{\n    let .some(count) := (switch flag {{\n        case true: {{ find(1) }};\n        case false: {{ find(0) }};\n    }}) else {{\n        return 0;\n    }};\n    return count;\n}};\n"
    );
    assert_program_checks(&parenthesized, "a let ... else value ending in `}` inside parentheses");
    let bare = variant(&variant(&parenthesized, ":= (switch flag", ":= switch flag"), "    }) else {", "    } else {");
    one_error_within(&bare, "const settled", "\n};\n", "a let ... else value ending in `}` outside parentheses");
    let test = format!(
        "{PATTERN_SITES}\nconst tested := fn(key: u32) -> u32 {{\n    if find(key) is .some(bound) {{ return bound; }}\n    return 0;\n}};\n"
    );
    program_one_error_at(&test, "is .some(bound)", "`is` binds nothing");
}

const POINTER_PATTERNS: &str = r#"scope main;

const Circle := struct {
    radius: f32;
};

const Shape := union {
    circle: Circle;
    point;
};

const Expr := union {
    number: f64;
    negate: *Expr;
    add: struct { left: *Expr; right: *Expr; };
};

const grow := fn(shape: *mut Shape) {
    switch shape {
        case .circle(circle): { circle.radius *= 2.0; };
        case _: {};
    }
};

const evaluate := fn(expr: *Expr) -> f64
limit depth 64
{
    return switch expr {
        case .number(number): { number };
        case .negate(inner): { 0.0 - evaluate(inner) };
        case .add(.{ left = .number(first), right = .number(second) }): { first + second };
        case .add(.{ left, right }): { evaluate(left) + evaluate(right) };
    };
};
"#;

#[test]
fn r212_matching_through_a_pointer_binds_pointers_of_its_mutability_and_looks_through_payload_pointers() {
    assert_program_checks(POINTER_PATTERNS, "a write through a *mut binding, nested patterns through *Expr payloads");
    let read_only = variant(POINTER_PATTERNS, "fn(shape: *mut Shape)", "fn(shape: *Shape)");
    program_one_error_at(&read_only, "circle.radius *= 2.0", "matching through a *Shape binds a *Circle");
}

const CLOSED_SWITCHES: &str = r#"scope main;

const Direction := enum u8 {
    north;
    east;
    south;
    west;
};

const Signal := struct {
    ready: b8;
    urgent: b8;
};

const turned := fn(direction: Direction) -> Direction {
    return switch direction {
        case .north: { .east };
        case .east: { .south };
        case .south: { .west };
        case .west: { .north };
    };
};

const heading := fn(found: ?Direction) -> u8 {
    return switch found {
        case .some(.north), .some(.south): { 1 };
        case .some(.east): { 2 };
        case .some(.west): { 3 };
        case .none: { 0 };
    };
};

const priority := fn(signal: Signal) -> u8 {
    return switch signal {
        case .{ ready = true, urgent = true }: { 3 };
        case .{ ready = true, urgent = false }: { 2 };
        case .{ ready = false, .. }: { 0 };
    };
};

const flag_value := fn(flag: b8) -> u8 {
    return switch flag {
        case true: { 1 };
        case false: { 0 };
    };
};
"#;

#[test]
fn r046_switch_over_a_closed_enum_union_or_b8_covers_every_value_through_nested_patterns() {
    assert_program_checks(CLOSED_SWITCHES, "switches covering a closed enum, ?Direction, a struct of b8 and a b8");
    let missing = [
        ("        case .west: { .north };\n", "switch direction", "a closed enum missing .west"),
        ("        case .some(.west): { 3 };\n", "switch found", "a union missing .some(.west) under nesting"),
        ("        case .{ ready = true, urgent = false }: { 2 };\n", "switch signal", "struct fields missing a pair"),
        ("        case false: { 0 };\n", "switch flag", "a b8 missing false"),
    ];
    for (arm, needle, what) in missing {
        program_one_error_at(&variant(CLOSED_SWITCHES, arm, ""), needle, what);
    }
    let after_every_value = variant(
        CLOSED_SWITCHES,
        "        case .west: { .north };\n",
        "        case .west: { .north };\n        case _: { .north };\n",
    );
    program_one_error_at(&after_every_value, "case _: { .north };", "a `case _` no value of a closed enum reaches");
    let repeated = variant(
        CLOSED_SWITCHES,
        "        case .some(.west): { 3 };\n",
        "        case .some(.west): { 3 };\n        case .some(.east): { 4 };\n",
    );
    program_one_error_at(&repeated, "case .some(.east): { 4 };", "an arm an earlier arm already takes");
}

#[test]
fn r046_arms_are_tried_in_order() {
    let ordered = "scope main;

const bucket := fn(count: u8) -> u8 {
    return switch count {
        case 5: { 2 };
        case 1..10: { 1 };
        case _: { 0 };
    };
};
";
    assert_program_checks(ordered, "5 before the range holding it");
    let shadowed = variant(
        ordered,
        "        case 5: { 2 };\n        case 1..10: { 1 };\n",
        "        case 1..10: { 1 };\n        case 5: { 2 };\n",
    );
    program_one_error_at(&shadowed, "case 5: { 2 };", "5 after the range that takes it first");
}

/// `bucket(5)` evaluated at compile time, R-210, and checked by an `assert` over that constant, which fails the build
/// when false, R-121: 2 when the first arm that matches runs alone, 1 when another arm runs first, 3 on a fallthrough.
const ARM_ORDER: &str = "scope main;

const bucket := fn(count: u8) -> u8 {
    let mut result: u8 = 0;
    switch count {
        case 5: { result += 2; };
        case 1..10: { result += 1; };
        case _: { };
    }
    return result;
};

const BUCKET := bucket(5);

const main := fn() {
    assert BUCKET == 2;
};
";

#[test]
fn r046_the_first_matching_arm_runs_alone_and_no_arm_falls_through() {
    assert_program_checks(ARM_ORDER, "bucket(5) is 2: the arm of 5 runs, before the range and without falling into it");
    for other in ["assert BUCKET == 1;", "assert BUCKET == 3;"] {
        program_one_error_at(&variant(ARM_ORDER, "assert BUCKET == 2;", other), other, "bucket(5) is no other value");
    }
    let arrow = variant(ARM_ORDER, "        case _: { };\n", "        case _ =>: { };\n");
    program_one_error_at(&arrow, "case _ =>: { };", "a switch arm written with an arrow");
}

const OPEN_SWITCHES: &str = r#"scope main;

const Key := enum open u8 {
    escape = 27;
    space = 32;
};

const byte_kind := fn(count: u8) -> u8 {
    return switch count {
        case 0..=127: { 1 };
        case 128..=255: { 2 };
        case _: { 0 };
    };
};

const letter_kind := fn(letter: char) -> u8 {
    return switch letter {
        case 'a'..='z': { 1 };
        case _: { 3 };
    };
};

const word_kind := fn(word: String) -> u8 {
    return switch word {
        case "quit": { 1 };
        case _: { 4 };
    };
};

const key_kind := fn(key: Key) -> u8 {
    return switch key {
        case .escape: { 1 };
        case .space: { 2 };
        case _: { 5 };
    };
};
"#;

#[test]
fn r046_switch_over_an_open_enum_integer_char_or_string_ends_in_exactly_one_case_underscore() {
    assert_program_checks(OPEN_SWITCHES, "open switches ending in `case _`, one of them left unreachable over u8");
    let missing = [
        ("        case _: { 0 };\n", "switch count", "an integer switch without `case _`, every value covered"),
        ("        case _: { 3 };\n", "switch letter", "a char switch without `case _`"),
        ("        case _: { 4 };\n", "switch word", "a String switch without `case _`"),
        ("        case _: { 5 };\n", "switch key", "an open enum switch naming every value without `case _`"),
    ];
    for (arm, needle, what) in missing {
        program_one_error_at(&variant(OPEN_SWITCHES, arm, ""), needle, what);
    }
    let twice = variant(OPEN_SWITCHES, "        case _: { 3 };\n", "        case _: { 3 };\n        case _: { 6 };\n");
    program_one_error_at(&twice, "case _: { 6 };", "a second `case _`");
    let default = variant(OPEN_SWITCHES, "        case _: { 4 };\n", "        default { 4 }\n");
    program_one_error_at(&default, "default { 4 }", "there is no `default`");
}

/// A switch over a struct of 30 `b8` columns: one arm per column taking it set, then, unless `open`, the arm with
/// every column clear.
fn columns_program(open: bool) -> String {
    const COLUMNS: u32 = 30;
    let fields: String = (0..COLUMNS).map(|column| format!("    c{column:02}: b8;\n")).collect();
    let arms: String =
        (0..COLUMNS).map(|column| format!("        case .{{ c{column:02} = true, .. }}: {{ {column} }};\n")).collect();
    let clear: Vec<String> = (0..COLUMNS).map(|column| format!("c{column:02} = false")).collect();
    let last =
        if open { String::new() } else { format!("        case .{{ {} }}: {{ {COLUMNS} }};\n", clear.join(", ")) };
    format!(
        "scope main;\n\nconst Columns := struct {{\n{fields}}};\n\nconst first_set := fn(columns: Columns) -> u8 {{\n    return switch columns {{\n{arms}{last}    }};\n}};\n"
    )
}

#[test]
fn r046_switch_over_thirty_boolean_columns_checks_inside_the_coverage_budget() {
    assert_program_checks(&columns_program(false), "30 boolean columns, each arm reachable, every value covered");
    let open = columns_program(true);
    program_one_error_at(&open, "switch columns", "30 boolean columns missing the row with every column clear");
}

/// A generated table past any row budget: a switch over a struct of `p<pigeon>_<hole>` flags, 13 pigeons and 12 holes,
/// whose arms are the pigeonhole principle's clauses, one per pigeon that sits in no hole and one per two pigeons that
/// share a hole. No value escapes every arm, every arm takes a value the arms before it leave, and proving it walks a
/// matrix of `n^(c n)` rows, `c` a constant, in any column order, since tree resolution refutes the pigeonhole
/// principle no faster.
fn pigeonhole_program() -> String {
    const PIGEONS: u32 = 13;
    const HOLES: u32 = PIGEONS - 1;
    let flag = |pigeon: u32, hole: u32| format!("p{pigeon:02}_{hole:02}");
    let fields: String = (0..PIGEONS)
        .flat_map(|pigeon| (0..HOLES).map(move |hole| format!("    {}: b8;\n", flag(pigeon, hole))))
        .collect();
    let mut arms = String::new();
    let mut value = 0;
    for pigeon in 0..PIGEONS {
        let clear: Vec<String> = (0..HOLES).map(|hole| format!("{} = false", flag(pigeon, hole))).collect();
        arms.push_str(&format!("        case .{{ {}, .. }}: {{ {value} }};\n", clear.join(", ")));
        value += 1;
    }
    for hole in 0..HOLES {
        for first in 0..PIGEONS {
            for second in first + 1..PIGEONS {
                let (first, second) = (flag(first, hole), flag(second, hole));
                arms.push_str(&format!("        case .{{ {first} = true, {second} = true, .. }}: {{ {value} }};\n"));
                value += 1;
            }
        }
    }
    format!(
        "scope main;\n\nconst Seating := struct {{\n{fields}}};\n\nconst clause := fn(seating: Seating) -> u32 {{\n    return switch seating {{\n{arms}    }};\n}};\n"
    )
}

#[test]
fn r046_a_switch_past_the_coverage_budget_is_an_error_at_the_switch_naming_the_budget() {
    let table = pigeonhole_program();
    let diagnostic =
        program_one_error_at(&table, "switch seating", "a generated table whose coverage walk passes the budget");
    let message = diagnostic["message"].as_str().expect("a diagnostic has a message");
    assert!(message.contains("budget"), "the error names the coverage budget: {diagnostic}");
}

const PER_INSTANCE_SWITCHES: &str = r#"scope main;

const meta := scope "std/meta";

const Readings := struct {
    sure: Result(u32, noreturn);
    risky: Result(u32, union { empty; });
};

const value_or_zero := fn(T: type, result: T) -> u32 {
    return switch result {
        case .value(found): { found };
        case .error(_): { 0 };
    };
};

const readings_total := fn(T: type, readings: T) -> u32 {
    let mut total: u32 = 0;
    unroll for field in meta.fields(T) {
        total += switch meta.field_get(readings, field) {
            case .value(found): { found };
            case .error(_): { 0 };
        };
    }
    return total;
};

const never_fails := fn() -> Result(u32, noreturn) {
    return 7;
};

const totals := fn(readings: Readings) -> u32 {
    return value_or_zero(Result(u32, noreturn), never_fails()) + readings_total(Readings, readings);
};
"#;

#[test]
fn r046_an_arm_unreachable_in_a_copy_checked_per_instance_never_errors() {
    assert_program_checks(
        PER_INSTANCE_SWITCHES,
        "error arms that the noreturn instance and the noreturn field copy leave dead",
    );
    let concrete = format!(
        "{PER_INSTANCE_SWITCHES}\nconst direct := fn() -> u32 {{\n    return switch never_fails() {{\n        case .value(found): {{ found }};\n        case .error(_): {{ 0 }};\n    }};\n}};\n"
    );
    let dead_offset = concrete.rfind("case .error(_): { 0 };").expect("the dead arm stands");
    let dead = u64::try_from(concrete[..dead_offset].matches('\n').count() + 1).expect("a line fits");
    let diagnostic = one_error(&concrete, "the same error arm in a body checked once over Result(u32, noreturn)");
    assert_eq!(primary_of(&diagnostic)["line"].as_u64(), Some(dead), "the error is at the dead arm of `direct`");
}

const EMPTY_PAYLOAD_SWITCHES: &str = r#"scope main;

const meta := scope "std/meta";

const Outcome := union {
    done: u32;
    stuck: noreturn;
};

const value_or := fn(result: Result($T, $E), fallback: T) -> T {
    return switch result {
        case .value(found): { found };
        case .error(_): { fallback };
    };
};

const never_fails := fn() -> Result(u32, noreturn) {
    return 7;
};

const generic_read := fn() -> u32 {
    return value_or(never_fails(), 0);
};

const direct_read := fn() -> u32 {
    return switch never_fails() {
        case .value(found): { found };
    };
};

const finished := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(count): { count };
    };
};

const foreign := fn(any: meta.Any) -> u32 {
    if let .some(cast) := meta.cast(Outcome, any) {
        return switch cast {
            case .done(count): { count };
            case .stuck(_): { 0 };
        };
    }
    return 1;
};

@c_import const outcome_current: fn() -> ?*Outcome;

const imported := fn() -> u32 {
    if let .some(current) := outcome_current() {
        return switch current {
            case .done(count): { count };
            case .stuck(_): { 2 };
        };
    }
    return 3;
};
"#;

#[test]
fn r046_coverage_leaves_out_built_noreturn_payloads_and_judges_reachability_at_the_definition() {
    assert_program_checks(
        EMPTY_PAYLOAD_SWITCHES,
        "a generic error arm dead for E = noreturn, noreturn payloads without arms on built values",
    );
    let foreign = variant(EMPTY_PAYLOAD_SWITCHES, "            case .stuck(_): { 0 };\n", "");
    assert_program_checks(&foreign, "an empty payload behind a pointer from meta.cast needs no arm");
    let imported = variant(EMPTY_PAYLOAD_SWITCHES, "            case .stuck(_): { 2 };\n", "");
    assert_program_checks(&imported, "an empty payload behind a pointer from @c_import needs no arm");
}

const EXPRESSION_BRANCHES: &str = r#"scope main;

const label := fn(flag: b8) -> String {
    let text := if flag { "on" } else { "off" };
    return text;
};

const sign := fn(amount: s32) -> s32 {
    return if amount < 0 { 0 - 1 } else if amount == 0 { 0 } else { 1 };
};

const size := fn(found: ?u32, other: ?u32) -> u32 {
    return if let .some(count) := found { count } else if let .some(count) := other { count } else { 0 };
};

const parity := fn(count: u32) -> String {
    let name: String = switch count % 2 {
        case 0: { "even" };
        case _: { "odd" };
    };
    return name;
};
"#;

#[test]
fn r061_if_and_switch_used_as_values_end_every_branch_in_an_expression_without_semicolon() {
    assert_program_checks(EXPRESSION_BRANCHES, "if, else if, else if let and switch used as values");
    let missing_else = variant(
        EXPRESSION_BRANCHES,
        r#"let text := if flag { "on" } else { "off" };"#,
        r#"let text := if flag { "on" };"#,
    );
    let diagnostic = program_one_error_at(&missing_else, "let text := if flag", "an if used as a value without else");
    let written = primary_of(&diagnostic)["text"].as_str().unwrap_or_default();
    assert!(written.starts_with("if flag"), "the error names the `if` as written, not its expansion: {written}");
    let semicolon = variant(EXPRESSION_BRANCHES, r#"{ "on" } else { "off" }"#, r#"{ "on"; } else { "off" }"#);
    program_one_error_at(&semicolon, r#"{ "on"; }"#, "a branch used as a value ending in `;`");
    let unreturned =
        format!("{EXPRESSION_BRANCHES}\nconst pick := fn(flag: b8) -> u32 {{ if flag {{ 1 }} else {{ 2 }} }};\n");
    program_one_error_at(&unreturned, "const pick", "a function returns an if's value only through return");
}

#[test]
fn r061_else_takes_a_block_or_another_if_and_a_chain_used_as_a_value_needs_its_final_else() {
    let bare = variant(EXPRESSION_BRANCHES, "else if amount == 0 { 0 } else { 1 };", "else 1;");
    program_one_error_at(&bare, "else 1;", "`else` followed by neither a block nor an if");
    let open_chain =
        variant(EXPRESSION_BRANCHES, "else if amount == 0 { 0 } else { 1 };", "else if amount == 0 { 0 };");
    program_one_error_at(
        &open_chain,
        "else if amount == 0 { 0 };",
        "an else-if chain used as a value without its final else",
    );
}

const NORETURN_PATHS: &str = r#"scope main;

const Never := union {};

const halt := fn() -> noreturn {
    loop limit none {
    }
};

const stall := fn() -> Never {
    loop limit none {
    }
};

const rest := fn() {
};

const pick := fn(flag: b8) -> u32 {
    if flag {
        return 1;
    }
    halt();
};

const choose := fn(flag: b8) -> u32 {
    if flag {
        return 2;
    }
    stall();
};
"#;

#[test]
fn r060_a_call_returning_a_union_without_variants_ends_its_path() {
    assert_program_checks(NORETURN_PATHS, "bodies ended by calls returning noreturn and another empty union");
    let returning = variant(NORETURN_PATHS, "    halt();\n", "    rest();\n");
    one_error_within(&returning, "const pick", "\n};\n", "a u32 function whose end a void call reaches");
}

#[test]
fn r060_a_loop_without_break_is_noreturn_and_a_loop_a_break_leaves_is_not() {
    let left = variant(
        NORETURN_PATHS,
        "const halt := fn() -> noreturn {\n    loop limit none {\n    }\n};",
        "const halt := fn() -> noreturn {\n    loop limit none {\n        break;\n    }\n};",
    );
    one_error_within(&left, "const halt", "\n};\n", "a noreturn function whose loop a break leaves");
}

const NORETURN_VALUES: &str = r#"scope main;

const rest := fn() {
};

const size := fn(flag: b8) -> u32 {
    let chosen: u32 = if flag { 1 } else { return 0; };
    return chosen;
};

const total := fn(bound: u32) -> u32 {
    let mut sum: u32 = 0;
    let mut index: u32 = 0;
    loop limit iterations 100 {
        index += 1;
        let step: u32 = if index < bound { index } else { break; };
        let odd: u32 = if step % 2 == 1 { step } else { continue; };
        sum += odd;
    }
    return sum;
};
"#;

#[test]
fn r060_return_break_and_continue_are_noreturn_values() {
    assert_program_checks(NORETURN_VALUES, "return, break and continue as the value of a u32 branch");
    for (written, what) in [
        ("{ return 0; }", "a void call in place of return"),
        ("{ break; }", "a void call in place of break"),
        ("{ continue; }", "a void call in place of continue"),
    ] {
        let voided = variant(NORETURN_VALUES, written, "{ rest() }");
        program_one_error_at(&voided, "{ rest() }", what);
    }
}

#[test]
fn r060_a_call_returning_noreturn_ends_its_path_for_initialization() {
    let settled = format!(
        "{NORETURN_PATHS}\nconst settled := fn(found: ?u32) -> u32 {{\n    let .some(count) := found else {{\n        halt();\n    }};\n    return count;\n}};\n"
    );
    assert_program_checks(&settled, "a let ... else whose else ends in a noreturn call binds its name");
    let open = variant(&settled, "        halt();\n    };", "        rest();\n    };");
    program_one_error_at(&open, "let .some(count)", "a let ... else whose else ends in a void call");
}

const EMPTY_SIZES: &str = r#"scope main;

const Blocked := struct {
    reason: noreturn;
};

const empty_only := fn(T: type)
requires T: Sized(0)
{
};

const sizes := fn() {
    empty_only(noreturn);
    empty_only(Blocked);
    empty_only((u32, noreturn));
    empty_only(noreturn[2]);
    empty_only(noreturn[0]);
};
"#;

#[test]
fn r060_the_empty_type_and_every_type_holding_it_by_value_have_size_zero() {
    assert_program_checks(EMPTY_SIZES, "noreturn, a struct, a tuple and arrays holding it by value meet Sized(0)");
    let sized =
        variant(EMPTY_SIZES, "    empty_only(noreturn[0]);\n", "    empty_only(noreturn[0]);\n    empty_only(u32);\n");
    program_one_error_at(&sized, "empty_only(u32);", "a u32 is no empty type");
}

#[test]
fn r060_a_payload_holding_noreturn_by_value_needs_no_arm_and_noreturn_array_of_zero_does() {
    let empty = "scope main;

const Outcome := union {
    done: u32;
    never: noreturn;
    blocked: struct { reason: noreturn; };
    pair: (u32, noreturn);
    stuck: noreturn[2];
    idle: noreturn[0];
};

const finish := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(count): { count };
        case .idle(_): { 0 };
    };
};
";
    assert_program_checks(empty, "payloads with an empty by-value part left out of coverage");
    let idle = variant(empty, "        case .idle(_): { 0 };\n", "");
    program_one_error_at(&idle, "switch outcome", "noreturn[0] holds one value, as void does, and needs its arm");
}

const DISCARDS: &str = r#"scope main;

const parse := fn(text: String) -> Result(u32, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return 1;
};

@must_use
const area := fn(width: u32, height: u32) -> u32 {
    return width * height;
};

const doubled := fn(count: u32) -> u32 {
    return count * 2;
};

const ignore := fn(_: u32, count: u32) -> u32 {
    return count;
};

const run := fn(text: String) -> u32 {
    _ = parse(text);
    _ = area(2, 3);
    doubled(4);
    return ignore(5, 6);
};
"#;

#[test]
fn r064_a_result_or_must_use_value_is_used_or_discarded_with_underscore_assignment() {
    assert_program_checks(DISCARDS, "`_ =` over a Result and a @must_use result, another result dropped");
    let result = variant(DISCARDS, "    _ = parse(text);", "    parse(text);");
    program_one_error_at(&result, "    parse(text);", "a Result dropped without `_ =`");
    let must_use = variant(DISCARDS, "    _ = area(2, 3);", "    area(2, 3);");
    program_one_error_at(&must_use, "    area(2, 3);", "a @must_use result dropped without `_ =`");
    let let_discard = variant(DISCARDS, "    _ = parse(text);", "    let _ := parse(text);");
    program_one_error_at(&let_discard, "let _ := parse(text);", "`let _ :=` is no discard form");
}

#[test]
fn r064_a_parameter_named_underscore_takes_its_argument_without_a_name() {
    assert_program_checks(DISCARDS, "a parameter named `_` given an argument");
    let named = variant(DISCARDS, "    return count;\n", "    return _;\n");
    program_one_error_at(&named, "return _;", "a `_` parameter has no name to read");
}

const COMMAND_TAG: &str = r#"scope main;

const Command := struct {
    #tag.Key
    name: String;
    summary: String = "";
};
"#;

const TAGGED_COMMANDS: &str = r#"
#Command.{ name = "quit", summary = "leave the program" }
const _ := fn() {};

#Command.{ name = "help", summary = "list the commands" }
const _ := fn() {};
"#;

#[test]
fn r064_const_underscore_needs_a_tag_and_a_key_no_other_underscore_of_its_scope_has() {
    let tagged = format!("{COMMAND_TAG}{TAGGED_COMMANDS}");
    assert_program_checks(&tagged, "two tagged `const _` with distinct keys in one scope");
    let equal_keys = variant(&tagged, r#"name = "help""#, r#"name = "quit""#);
    let diagnostic = one_error(&equal_keys, "two `const _` whose key fields are equal, their summaries apart");
    let declarations: Vec<usize> = equal_keys.match_indices("const _ := fn() {};").map(|(offset, _)| offset).collect();
    assert_eq!(declarations.len(), 2, "the program holds two `const _`");
    let second_line = equal_keys[..declarations[1]].matches('\n').count() + 1;
    let line = primary_of(&diagnostic)["line"].as_u64();
    assert_eq!(line, u64::try_from(second_line).ok(), "the error is at the second `const _`");
    assert_names(&diagnostic, declarations[0], "the error names the first `const _`");
    let untagged = format!("{tagged}\nconst _ := 7;\n");
    program_one_error_at(&untagged, "const _ := 7;", "a `const _` without a tag");
}

const COMMAND_RUN: &str = r#"
const meta := scope "std/meta";

const COMMANDS := meta.tagged(Command);

const command_run := fn(name: String) -> b8 {
    unroll for command in COMMANDS {
        if command.tag.name == name {
            command.target();
            return true;
        }
    }
    return false;
};
"#;

/// The stable symbols of every item `nya check` lowers from `source`, read from the `symbol` field of its `codegen`
/// dump, PROJECT_SPEC, Decisions, 2026-12-22, the codegen dump's items.
fn lowered_symbols(source: &str) -> BTreeSet<String> {
    let (code, events) = program_check_events(source, &["-compiler_dump", "codegen"]);
    assert_eq!(code, 0, "the program checks and lowers: {events:?}\n{source}");
    let symbols: BTreeSet<String> = events
        .iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "codegen")
        .filter_map(|event| event["symbol"].as_str().map(str::to_owned))
        .collect();
    assert!(!symbols.is_empty(), "the codegen dump names the lowered functions: {events:?}");
    symbols
}

#[test]
fn r064_const_underscore_keeps_its_symbol_while_moved_or_its_other_fields_edited() {
    let written = format!("{COMMAND_TAG}{TAGGED_COMMANDS}{COMMAND_RUN}");
    let moved = format!(
        "{COMMAND_TAG}{}{COMMAND_RUN}",
        r#"
#Command.{ name = "help", summary = "print every command" }
const _ := fn() {};

#Command.{ name = "quit", summary = "exit at once" }
const _ := fn() {};
"#
    );
    let renamed = variant(&written, r#"name = "quit""#, r#"name = "exit""#);
    let symbols = lowered_symbols(&written);
    assert_eq!(lowered_symbols(&moved), symbols, "moving a `const _` or editing its summary renames nothing");
    assert_ne!(lowered_symbols(&renamed), symbols, "a changed key field is a changed identity");
}

const ROUTE_TAGGED: &str = r#"
const Route := struct {
    #tag.Key
    name: String;
};

#Command.{ name = "quit", summary = "leave the program" }
const _ := fn() {};

#Route.{ name = "quit" }
const _ := fn() {};

const meta := scope "std/meta";

const COMMANDS := meta.tagged(Command);
const ROUTES := meta.tagged(Route);

const tagged_run := fn() {
    unroll for command in COMMANDS {
        command.target();
    }
    unroll for route in ROUTES {
        route.target();
    }
};
"#;

#[test]
fn r064_const_underscore_identity_holds_the_tag_type_beside_its_key_values() {
    let both = format!("{COMMAND_TAG}{ROUTE_TAGGED}");
    assert_program_checks(&both, "two `const _` of equal key values under two tag types");
    let command_only = variant(&both, "#Route.{ name = \"quit\" }\nconst _ := fn() {};\n", "");
    let (with_route, without_route) = (lowered_symbols(&both), lowered_symbols(&command_only));
    assert!(without_route.is_subset(&with_route), "the route's `const _` renames nothing else: {with_route:?}");
    assert_eq!(with_route.len(), without_route.len() + 1, "the route's `const _` has its own symbol: {with_route:?}");
}

const COMMAND_LABEL: &str = r#"
const Command.label := fn(command: *Command) -> String {
    return command.name;
};
"#;

#[test]
fn r064_a_tag_attaches_label_for_traces_and_crashes_without_changing_the_identity() {
    let labelled = format!("{COMMAND_TAG}{COMMAND_LABEL}{TAGGED_COMMANDS}{COMMAND_RUN}");
    assert_program_checks(&labelled, "a tag type attaching `label` over two tagged `const _`");
    let relabelled = variant(&labelled, "    return command.name;\n", "    return command.summary;\n");
    assert_program_checks(&relabelled, "a `label` reading another field");
    assert_eq!(lowered_symbols(&relabelled), lowered_symbols(&labelled), "a changed label renames nothing");
}

#[test]
fn r210_const_underscore_is_the_one_name_bound_twice_in_a_scope() {
    let tagged = format!("{COMMAND_TAG}{TAGGED_COMMANDS}\nconst LIMIT: u32 = 1;\n");
    assert_program_checks(&tagged, "two `const _` in one file scope");
    let twice = format!("{tagged}const LIMIT: u32 = 2;\n");
    let diagnostic = program_one_error_at(&twice, "const LIMIT: u32 = 2;", "a constant bound twice in one scope");
    let lines: Vec<Option<u64>> = diagnostic["spans"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|span| span["line"].as_u64())
        .collect();
    let first = line_holding(&twice, "const LIMIT: u32 = 1;");
    assert!(lines.contains(&Some(first)), "the error names both declarations: {diagnostic}");
}

/// The checker's verdict on generated switches equals the brute-force enumeration of `fuzz::oracle`, the one
/// exhaustiveness enumerator, COMPILER_SPEC, Fuzzing: an error at each arm no value reaches, then one at the `switch`
/// when some value reaches no arm, and nothing else.
#[test]
fn r046_coverage_verdict_equals_a_brute_force_enumeration_over_generated_switches() {
    let test = SeededTest::new(
        "frontend",
        "r046_coverage_verdict_equals_a_brute_force_enumeration_over_generated_switches",
        100_000,
    );
    seeded_run(&test, |seed: Seed| {
        let generated = fuzz::oracle::switch_generate(seed, fuzz::oracle::SwitchShape::Concrete);
        let coverage = fuzz::oracle::switch_enumerate(&generated.switch);
        let mut expected: Vec<u64> =
            coverage.unreachable.iter().map(|arm| u64::from(generated.arm_lines[*arm as usize])).collect();
        if coverage.missing.is_some() {
            expected.push(u64::from(generated.switch_line));
        }
        expected.sort_unstable();
        let (code, diagnostics) = program_check(&generated.source);
        let mut lines: Vec<u64> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["severity"] == "error")
            .filter_map(|diagnostic| primary_of(diagnostic)["line"].as_u64())
            .collect();
        lines.sort_unstable();
        let expected_code = u8::from(!expected.is_empty());
        let count = diagnostics.len();
        if (code, lines.len(), &lines) != (expected_code, count, &expected) {
            return Err(format!(
                "exit {code}, errors on lines {lines:?} of {count} diagnostics; the enumeration expects exit \
                 {expected_code} and errors on lines {expected:?}:\n{}",
                generated.source
            ));
        }
        Ok(())
    });
}

// ----------------------------------------------------------- P6's gate: absence and errors, R-034 to R-036, R-236, R-253

/// Where the programs of P6's absence and error gate are built and run, one directory each so its `out/` stays apart.
const ERRORS_PROGRAM_DIRECTORY: &str = "target/frontend_tests/p6_errors";

/// The exit code of a program that is wrong, R-337.
const ERRORS_EXIT_PROGRAM_WRONG: u8 = 1;

/// `nya <command> -format json` over `source`, written to `ERRORS_PROGRAM_DIRECTORY/<name>/main.nl` on the real
/// platform: the exit code, the program's standard output joined from its `output` events, and the diagnostics.
fn errors_program(command: &str, name: &str, source: &str) -> (u8, String, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = Path::new(ERRORS_PROGRAM_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let arguments = [command, &path.to_string_lossy(), "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    let stdout = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    let diagnostics = events.into_iter().filter(|event| event["event"] == "diagnostic").collect();
    (code, stdout, diagnostics)
}

/// The diagnostics among `diagnostics` that are errors.
fn errors_only(diagnostics: &[serde_json::Value]) -> Vec<serde_json::Value> {
    diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == "error").cloned().collect()
}

/// `nya run` over `source`: exit 0, no error, and exactly `expected` on standard output.
fn errors_run_prints(name: &str, source: &str, expected: &str) {
    let (code, stdout, diagnostics) = errors_program("run", name, source);
    assert_eq!((code, errors_only(&diagnostics).len()), (0, 0), "{name} builds and runs: {diagnostics:?}");
    assert_eq!(stdout, expected, "{name} prints");
}

/// The 1-based line of the one occurrence of `needle` in `source`.
fn errors_line(source: &str, needle: &str) -> u64 {
    assert_eq!(source.matches(needle).count(), 1, "`{needle}` stands once in the program");
    let offset = source.find(needle).expect("the needle stands in the program");
    source[..offset].bytes().filter(|byte| *byte == b'\n').count() as u64 + 1
}

/// The line of a diagnostic's primary span.
fn errors_primary_line(diagnostic: &serde_json::Value) -> Option<u64> {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    spans.iter().find(|span| span["primary"] == true).and_then(|span| span["line"].as_u64())
}

/// Every text a diagnostic shows: its message, its span labels and its notes.
fn errors_diagnostic_text(diagnostic: &serde_json::Value) -> String {
    let mut text = diagnostic["message"].as_str().unwrap_or_default().to_owned();
    for span in diagnostic["spans"].as_array().into_iter().flatten() {
        text.push('\n');
        text.push_str(span["label"].as_str().unwrap_or_default());
    }
    for note in diagnostic["notes"].as_array().into_iter().flatten() {
        text.push('\n');
        text.push_str(note["text"].as_str().unwrap_or_default());
    }
    text
}

/// `nya check` over `source` on the simulated platform: exit 0 and no diagnostic at all.
fn errors_checks_clean(source: &str, what: &str) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{what}: {diagnostics:?}");
}

/// `nya check` over `source`: exactly one error, whose primary span is on `needle`'s line and whose texts name each
/// of `words`; the diagnostic returned.
fn errors_one_error_at(source: &str, needle: &str, words: &[&str], what: &str) -> serde_json::Value {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let errors = errors_only(&diagnostics);
    assert_eq!((code, errors.len()), (ERRORS_EXIT_PROGRAM_WRONG, 1), "{what}: one error: {diagnostics:?}");
    let diagnostic = errors[0].clone();
    assert_eq!(errors_primary_line(&diagnostic), Some(errors_line(source, needle)), "{what}: at `{needle}`");
    let text = errors_diagnostic_text(&diagnostic);
    for word in words {
        assert!(text.contains(word), "{what}: the error names `{word}`: {text}");
    }
    diagnostic
}

/// `source` with every edit of `diagnostic` applied, last first so the earlier byte offsets hold.
fn errors_edits_apply(source: &str, diagnostic: &serde_json::Value) -> String {
    let mut edits: Vec<(usize, usize, String)> = diagnostic["edits"]
        .as_array()
        .expect("a diagnostic carries its edits")
        .iter()
        .map(|edit| {
            let start = edit["span"]["byte_start"].as_u64().expect("an edit's start") as usize;
            let end = edit["span"]["byte_end"].as_u64().expect("an edit's end") as usize;
            (start, end, edit["text"].as_str().expect("an edit's text").to_owned())
        })
        .collect();
    assert!(!edits.is_empty(), "the diagnostic carries a fix: {diagnostic}");
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut edited = source.to_owned();
    for (start, end, text) in edits {
        edited.replace_range(start..end, &text);
    }
    edited
}

const OPTION_WRAPPED: &str = r#"scope main;

const io := scope "std/io";

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 1 {
        return .none;
    }
    return count / 2;
};

const describe := fn(found: ?u32) {
    switch found {
        case .some(value): {
            if value == 3 {
                io.println("some 3");
            } else {
                io.println("some other");
            }
        };
        case .none: {
            io.println("none");
        };
    }
};

const main := fn() {
    let bound: ?u32 = 3;
    describe(bound);
    describe(4);
    describe(halve(6));
    describe(halve(7));
};
"#;

/// A `T` given where a `?T` is expected builds `.some`: an initializer, an argument and a `return`, R-034, R-120.
#[test]
fn r034_a_payload_wraps_into_some_wherever_an_option_is_expected() {
    errors_run_prints("r034_wrapped", OPTION_WRAPPED, "some 3\nsome other\nsome 3\nnone\n");
}

const OPTION_IS_OPTION: &str = r#"scope main;

const as_shorthand := fn(pointer: *Option(u32)) -> *(?u32) {
    return pointer;
};

const as_library := fn(pointer: *(?u32)) -> *Option(u32) {
    return pointer;
};
"#;

const OPTION_POINTER_OTHER_PAYLOAD: &str = r#"scope main;

const as_shorthand := fn(pointer: *Option(u64)) -> *(?u32) {
    return pointer;
};
"#;

/// `?T` is `Option(T)` itself, the prefix type operator `(?_)` of `language/core`: a pointer to the one is a pointer to
/// the other both ways, which no conversion gives, and `?u32` is not `Option(u64)`, R-034, R-236.
#[test]
fn r034_option_shorthand_is_option_through_the_prefix_type_operator() {
    errors_checks_clean(OPTION_IS_OPTION, "`*Option(u32)` and `*(?u32)` are one type");
    errors_one_error_at(OPTION_POINTER_OTHER_PAYLOAD, "return pointer;", &[], "`*Option(u64)` is not `*(?u32)`");
}

const OPTION_OR: &str = r#"scope main;

const io := scope "std/io";

const fallback := fn() -> u32 {
    io.println("default evaluated");
    return 9;
};

const report := fn(label: String, actual: u32, expected: u32) {
    if actual == expected {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const main := fn() {
    let found: ?u32 = 4;
    let missing: ?u32 = .none;
    let parsed: Result(u32, union { empty; }) = 5;
    let failed: Result(u32, union { empty; }) = .error(.empty);
    report("or on some gives the payload", found.or(7), 4);
    report("or on none gives the default", missing.or(7), 7);
    report("or on a value gives the payload", parsed.or(7), 5);
    report("or on an error drops it for the default", failed.or(7), 7);
    report("the default ran before the call", found.or(fallback()), 4);
};
"#;

/// `x.or(default)` gives the payload or the default, on `?T` and on `Result(T, E)`, whose error it drops; the default
/// is evaluated before the call even when the payload is there, R-034.
#[test]
fn r034_or_gives_the_payload_or_the_default_evaluated_before_the_call() {
    errors_run_prints(
        "r034_or",
        OPTION_OR,
        "or on some gives the payload\nor on none gives the default\nor on a value gives the payload\n\
         or on an error drops it for the default\ndefault evaluated\nthe default ran before the call\n",
    );
}

const OR_DEFAULT_CALL: &str = r#"scope main;

const io := scope "std/io";

const fallback := fn() -> u32 {
    io.println("default evaluated");
    return 9;
};

const eager := fn(found: ?u32) -> u32 {
    return found.or(fallback());
};

const defaulted := fn(found: ?u32) -> u32 {
    return found.or(7);
};
"#;

/// `std/check`'s check warns where the default to `.or` is a call that is not constant, and only there: a constant
/// default warns not, R-034, R-246.
#[test]
fn r034_std_check_warns_at_an_or_default_that_is_a_call_not_constant() {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), OR_DEFAULT_CALL.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 1), "one diagnostic and the program checks: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "warning", "the diagnostic is a warning: {diagnostics:?}");
    let line = errors_line(OR_DEFAULT_CALL, "found.or(fallback())");
    assert_eq!(errors_primary_line(&diagnostics[0]), Some(line), "the warning is at the call default");
}

const OR_REWRITTEN: &str = r#"scope main;

const seven_unless := fn(found: ?u32) -> u32 {
    return if let .some(value) := found { value } else { 7 };
};
"#;

/// The `if let .some(v) := x { v } else { d }` the rewrite to `x.or(d)` replaces.
const OR_REWRITTEN_FORM: &str = "if let .some(value) := found { value } else { 7 }";

/// `nya check` reports `if let .some(v) := x { v } else { d }` with the fix the library registers, R-246, whose edits
/// write `x.or(d)` and nothing else; the program checks, and so does the rewritten one, R-034.
#[test]
fn r034_check_offers_the_or_rewrite_of_if_let_some_else() {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), OR_REWRITTEN.as_bytes());
    assert_eq!((code, diagnostics.len(), errors_only(&diagnostics).len()), (0, 1, 0), "one fix: {diagnostics:?}");
    assert_eq!(errors_primary_line(&diagnostics[0]), Some(errors_line(OR_REWRITTEN, OR_REWRITTEN_FORM)), "at the form");
    let expected = OR_REWRITTEN.replace(OR_REWRITTEN_FORM, "found.or(7)");
    assert_eq!(errors_edits_apply(OR_REWRITTEN, &diagnostics[0]), expected, "the fix writes `found.or(7)` alone");
    errors_checks_clean(&expected, "the rewritten program checks");
}

/// `nya fix` applies that registered rewrite to the file, R-034, R-246.
#[test]
fn r034_nya_fix_rewrites_if_let_some_else_to_or() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), OR_REWRITTEN.as_bytes()).expect("the simulated file system writes");
    let arguments = ["fix", SOURCE_PATH, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    assert_eq!(code, 0, "nya fix applies: {}", String::from_utf8_lossy(&console.output()));
    let fixed = platform.files.read(Path::new(SOURCE_PATH)).expect("the fixed file reads");
    let expected = OR_REWRITTEN.replace(OR_REWRITTEN_FORM, "found.or(7)");
    assert_eq!(String::from_utf8_lossy(&fixed), expected, "the fix writes `found.or(7)` and nothing else");
    errors_checks_clean(&expected, "the rewritten program checks");
}

const NONE_OVER_POINTERS: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const main := fn() {
    let absent := meta.zero(?*u32);
    switch absent {
        case .some(_): {
            io.println("wrong");
        };
        case .none: {
            io.println("the zero of ?*u32 is none");
        };
    }
    if meta.size_of(?*u32) == meta.size_of(*u32) {
        io.println("?*u32 carries no tag");
    } else {
        io.println("wrong");
    }
    if meta.size_of(?u32) > meta.size_of(u32) {
        io.println("?u32 carries a tag");
    } else {
        io.println("wrong");
    }
};
"#;

const NONE_NOT_ZERO: &str = r#"scope main;

const meta := scope "std/meta";

const absent := fn() -> ?u32 {
    return meta.zero(?u32);
};
"#;

/// `.none` is never a zero value except over a pointer, where it is the null address: `meta.zero(?*u32)` is `.none`
/// and `?*u32` is as large as `*u32`, no tag beside the address, while `?u32` carries a tag and has no zero, R-034,
/// R-266.
#[test]
fn r034_none_is_the_null_address_over_a_pointer_and_never_a_zero_otherwise() {
    errors_run_prints(
        "r034_none_pointer",
        NONE_OVER_POINTERS,
        "the zero of ?*u32 is none\n?*u32 carries no tag\n?u32 carries a tag\n",
    );
    errors_one_error_at(NONE_NOT_ZERO, "return meta.zero(?u32);", &[], "`?u32` has no zero");
}

const NONE_AT_THE_END: &str = r#"scope main;

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 0 {
        return count / 2;
    }
};
"#;

const NONE_BARE_RETURN: &str = r#"scope main;

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 1 {
        return;
    }
    return count / 2;
};
"#;

/// `.none` is written out every time: a `?u32` function reaching the end of its body is a compile error, unlike a
/// `Result(void, E)` one, and so is a bare `return;` in it, R-034.
#[test]
fn r034_none_is_written_out_and_never_implied() {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), NONE_AT_THE_END.as_bytes());
    let errors = errors_only(&diagnostics);
    assert_eq!((code, errors.len()), (ERRORS_EXIT_PROGRAM_WRONG, 1), "the end implies no `.none`: {diagnostics:?}");
    errors_one_error_at(NONE_BARE_RETURN, "return;", &[], "a bare `return;` implies no `.none`");
}

const OR_NORETURN_DEFAULT: &str = r#"scope main;

const meta := scope "std/meta";

const required := fn(found: ?u32) -> u32 {
    let value := found.or(meta.trap(.unreachable, "no value"));
    return value;
};
"#;

const OR_ELSE_ABSENT: &str = r#"scope main;

const fallback := fn() -> u32 {
    return 9;
};

const lazy := fn(found: ?u32) -> u32 {
    return found.or_else(fallback);
};
"#;

/// A `noreturn` default to `.or` is a compile error whose fix writes the lazy `let .some(v) := x else { ... };`, and
/// the fixed program checks; there is no `or_else`, R-034.
#[test]
fn r034_a_noreturn_default_is_an_error_whose_fix_writes_let_else_and_there_is_no_or_else() {
    let needle = "found.or(meta.trap";
    let diagnostic = errors_one_error_at(OR_NORETURN_DEFAULT, needle, &[], "a noreturn default to `.or`");
    let fixed = errors_edits_apply(OR_NORETURN_DEFAULT, &diagnostic);
    assert!(fixed.contains("let .some(") && fixed.contains(" else {"), "the fix writes `let ... else`: {fixed}");
    assert!(!fixed.contains(".or("), "the fix drops the eager `.or`: {fixed}");
    errors_checks_clean(&fixed, "the fixed program checks");
    errors_one_error_at(OR_ELSE_ABSENT, "found.or_else(", &["or_else"], "`Option` attaches no `or_else`");
}

const QUESTION_VOID_RESIDUAL: &str = r#"scope main;

const io := scope "std/io";

const Pair := struct {
    first: u32;
    second: u32;
};

const first_of := fn(pair: ?Pair) -> ?u32 {
    return pair?.first;
};

const Lookup := union {
    found: u32;
    absent;
};

const Lookup.from_residual := fn(residual: void) -> Lookup {
    return .absent;
};

const lookup := fn(key: ?u32) -> Lookup {
    let found := key?;
    return .found(found);
};

const main := fn() {
    let pair: Pair = .{ first = 3, second = 4 };
    switch first_of(pair) {
        case .some(first): {
            if first == 3 {
                io.println("first 3");
            } else {
                io.println("wrong");
            }
        };
        case .none: {
            io.println("wrong");
        };
    }
    switch first_of(.none) {
        case .some(_): {
            io.println("wrong");
        };
        case .none: {
            io.println("none");
        };
    }
    switch lookup(5) {
        case .found(_): {
            io.println("found");
        };
        case .absent: {
            io.println("wrong");
        };
    }
    switch lookup(.none) {
        case .found(_): {
            io.println("wrong");
        };
        case .absent: {
            io.println("absent");
        };
    }
};
"#;

const QUESTION_NO_RESIDUAL: &str = r#"scope main;

const first_or_zero := fn(found: ?u32) -> u32 {
    return found?;
};
"#;

/// `?` stands in a function returning `?T`, where it returns `.none`, or a type attaching `from_residual` over
/// `void`, and nowhere else: `language/core`'s `Option.from_residual` needs nothing more, R-034.
#[test]
fn r034_question_mark_stands_only_where_the_return_type_accepts_a_void_residual() {
    errors_run_prints("r034_question", QUESTION_VOID_RESIDUAL, "first 3\nnone\nfound\nabsent\n");
    errors_one_error_at(QUESTION_NO_RESIDUAL, "return found?;", &[], "`u32` accepts no `void` residual");
}

const QUESTION_IN_RESULT: &str = r#"scope main;

const positive := fn(found: ?u32) -> Result(u32, union { missing; }) {
    return found?;
};
"#;

const OR_ERROR_IN_RESULT: &str = r#"scope main;

const positive := fn(found: ?u32) -> Result(u32, union { missing; }) {
    return found.or_error(.missing)!;
};
"#;

/// A `?` in a function returning `Result(T, E)` is a compile error whose help writes `x.or_error(.missing)!`, and that
/// form checks, `or_error` being `Option`'s attached function to a `Result`, R-034.
#[test]
fn r034_question_mark_in_a_result_function_is_an_error_whose_help_writes_or_error() {
    let diagnostic = errors_one_error_at(QUESTION_IN_RESULT, "return found?;", &[], "`?` in a `Result` function");
    let helps: Vec<&str> = diagnostic["notes"]
        .as_array()
        .expect("a diagnostic carries its notes")
        .iter()
        .filter(|note| note["kind"] == "help")
        .filter_map(|note| note["text"].as_str())
        .collect();
    assert!(
        helps.iter().any(|help| help.contains("found.or_error(.missing)!")),
        "the help writes `found.or_error(.missing)!`: {helps:?}"
    );
    errors_checks_clean(OR_ERROR_IN_RESULT, "`found.or_error(.missing)!` checks");
}

const RESULT_READ: &str = r#"scope main;

const io := scope "std/io";

const Failure := union {
    empty;
    too_long: u64;
};

const checked_count := fn(text: String) -> Result(u64, Failure) {
    if text.count == 0 {
        return .error(.empty);
    }
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
    return text.count;
};

const require_short := fn(text: String) -> Result(void, Failure) {
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
};

const present := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const widened := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {
    return present(text)!;
};

const describe := fn(result: Result(u64, Failure)) {
    switch result {
        case .value(count): {
            if count == 5 {
                io.println("value 5");
            } else {
                io.println("wrong");
            }
        };
        case .error(.empty): {
            io.println("error empty");
        };
        case .error(.too_long(count)): {
            if count == 11 {
                io.println("error too_long 11");
            } else {
                io.println("wrong");
            }
        };
    }
};

const confirm := fn(result: Result(void, Failure)) {
    switch result {
        case .value(_): {
            io.println("void value");
        };
        case .error(_): {
            io.println("void error");
        };
    }
};

const main := fn() {
    describe(checked_count("hello"));
    describe(checked_count(""));
    describe(checked_count("hello world"));
    confirm(require_short("hi"));
    confirm(require_short("hello world"));
    switch widened("") {
        case .value(_): {
            io.println("wrong");
        };
        case .error(.empty): {
            io.println("widened empty");
        };
        case .error(.too_long(_)): {
            io.println("wrong");
        };
    }
};
"#;

/// `Result(T, E)` is an ordinary union read by pattern; `return x;` builds `.value(x)`, a `Result(void, E)` function
/// reaching its end returns `.value(.{})`, and `from_residual`'s `.error(residual)` widens into the caller's union at
/// the wrap site, R-035, R-120.
#[test]
fn r035_result_is_a_union_read_by_pattern_its_value_implicit_and_a_void_end_success() {
    errors_run_prints(
        "r035_result",
        RESULT_READ,
        "value 5\nerror empty\nerror too_long 11\nvoid value\nvoid error\nwidened empty\n",
    );
}

const RESULT_SHORTHAND: &str = r#"scope main;

const length := fn(text: String) -> u64 ! union { empty; } {
    return text.count;
};
"#;

/// `T ! E` does not exist: `!` is only the postfix unwrap, R-035.
#[test]
fn r035_result_has_no_type_shorthand() {
    errors_one_error_at(RESULT_SHORTHAND, "-> u64 ! union", &[], "`T ! E` is no type");
}

const BANG_CHAINED: &str = r#"scope main;

const io := scope "std/io";

const Pair := struct {
    first: u64;
    second: u64;
};

const pair_of := fn(text: String) -> Result(Pair, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    let pair: Pair = .{ first = text.count, second = 0 };
    return pair;
};

const first_doubled := fn(text: String) -> Result(u64, union { empty; }) {
    let first := pair_of(text)!.first;
    io.println("proceeded past the bang");
    return first * 2;
};

const main := fn() {
    switch first_doubled("abc") {
        case .value(doubled): {
            if doubled == 6 {
                io.println("value 6");
            } else {
                io.println("wrong");
            }
        };
        case .error(.empty): {
            io.println("wrong");
        };
    }
    switch first_doubled("") {
        case .value(_): {
            io.println("wrong");
        };
        case .error(.empty): {
            io.println("stopped with empty");
        };
    }
};
"#;

/// A postfix `!` binds as tightly as a field and chains; on `.proceed(v)` the function goes on with `v`, on
/// `.stop(r)` it returns `from_residual(r)` of its return type at once, R-036.
#[test]
fn r036_bang_proceeds_with_the_value_and_stops_through_from_residual_and_chains() {
    errors_run_prints("r036_bang", BANG_CHAINED, "proceeded past the bang\nvalue 6\nstopped with empty\n");
}

const QUESTION_ON_RESULT: &str = r#"scope main;

const io := scope "std/io";

const parsed := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const length := fn(text: String) -> ?u64 {
    return parsed(text)?;
};

const main := fn() {
    switch length("abc") {
        case .some(count): {
            if count == 3 {
                io.println("some 3");
            } else {
                io.println("wrong");
            }
        };
        case .none: {
            io.println("wrong");
        };
    }
    switch length("") {
        case .some(_): {
            io.println("wrong");
        };
        case .none: {
            io.println("none");
        };
    }
};
"#;

/// `Result`'s `(_?)` drops the error and stops with a `void` residual, so in a function returning `?T` it returns
/// `.none`, R-036, R-034.
#[test]
fn r036_question_mark_on_a_result_drops_the_error_and_returns_none() {
    errors_run_prints("r036_question", QUESTION_ON_RESULT, "some 3\nnone\n");
}

const BANG_PROPAGATED: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Trail := struct {
    passes: u32;
    middle: b8;
    outer: b8;
};

const Fault := union {
    broken: Trail;
};

const Fault.propagated := fn(error: *mut Fault, site: meta.Location) {
    switch error {
        case .broken(trail): {
            trail.passes += 1;
            if site.line == 38 {
                trail.middle = true;
            }
            if site.line == 42 {
                trail.outer = true;
            }
        };
    }
};

const inner := fn(count: u32) -> Result(u32, Fault) {
    if count == 0 {
        return .error(.broken(.{ passes = 0, middle = false, outer = false }));
    }
    return count;
};

const middle := fn(count: u32) -> Result(u32, Fault) {
    return inner(count)! + 1;
};

const outer := fn(count: u32) -> Result(u32, Fault) {
    return middle(count)! + 1;
};

const main := fn() {
    switch outer(0) {
        case .value(_): {
            io.println("wrong");
        };
        case .error(.broken(trail)): {
            if trail.passes == 2 {
                io.println("broken after 2 passes");
            } else {
                io.println("wrong");
            }
            if trail.middle {
                io.println("passed the bang in middle");
            }
            if trail.outer {
                io.println("passed the bang in outer");
            }
        };
    }
    switch outer(1) {
        case .value(total): {
            if total == 3 {
                io.println("value 3");
            } else {
                io.println("wrong");
            }
        };
        case .error(_): {
            io.println("wrong");
        };
    }
};
"#;

/// On `.error(failure)` `std`'s `!` copies the error into a local, calls `propagated(&mut copy, site)` on it, `site`
/// being the `!`'s own location, and stops with the copy, so each `!` a failure passes reaches the error's own
/// `propagated` with its line, R-036, R-063.
#[test]
fn r036_bang_calls_propagated_on_a_copy_with_its_site_and_stops_with_the_copy() {
    assert_eq!(errors_line(BANG_PROPAGATED, "return inner(count)! + 1;"), 38, "`propagated` names the middle `!`");
    assert_eq!(errors_line(BANG_PROPAGATED, "return middle(count)! + 1;"), 42, "`propagated` names the outer `!`");
    errors_run_prints(
        "r036_propagated",
        BANG_PROPAGATED,
        "broken after 2 passes\npassed the bang in middle\npassed the bang in outer\nvalue 3\n",
    );
}

const BANG_NOT_IN_LATTICE: &str = r#"scope main;

const small := fn(count: u32) -> Result(u32, u8) {
    if count > 9 {
        return .error(1);
    }
    return count;
};

const doubled := fn(count: u32) -> Result(u32, u8) {
    return small(count)! * 2;
};
"#;

const BANG_NORETURN: &str = r#"scope main;

const always := fn(count: u32) -> Result(u32, noreturn) {
    return count;
};

const doubled := fn() -> u32 {
    return always(3)! * 2;
};
"#;

const BANG_RESIDUAL_REFUSED: &str = r#"scope main;

const parsed := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const length := fn(text: String) -> ?u64 {
    return parsed(text)!;
};
"#;

/// A `Result` whose error is neither a union, `error.Error` nor `noreturn` takes no `!`, the error at the `!` naming
/// the type; `noreturn` is a member, and a `noreturn` residual needs no `from_residual`, so `!` on
/// `Result(T, noreturn)` is the value in any function, R-215; and the enclosing return type must accept the residual,
/// R-036.
#[test]
fn r036_bang_needs_a_lattice_error_and_a_return_type_accepting_its_residual() {
    errors_one_error_at(BANG_NOT_IN_LATTICE, "return small(count)!", &["u8"], "a `u8` error takes no `!`");
    errors_checks_clean(BANG_NORETURN, "`!` on `Result(u32, noreturn)` in a `u32` function");
    errors_one_error_at(BANG_RESIDUAL_REFUSED, "return parsed(text)!;", &[], "`?u64` accepts no union residual");
}

const CONSTANT_BANG_SUCCEEDS: &str = r#"scope main;

const io := scope "std/io";

const digit := fn(value: u32) -> Result(u32, union { too_large; }) {
    if value > 9 {
        return .error(.too_large);
    }
    return value;
};

const SEVEN := digit(7)!;

const main := fn() {
    if SEVEN == 7 {
        io.println("seven");
    } else {
        io.println("wrong");
    }
};
"#;

const CONSTANT_BANG_FAILS: &str = r#"scope main;

const io := scope "std/io";

const digit := fn(value: u32) -> Result(u32, union { too_large; }) {
    if value > 9 {
        return .error(.too_large);
    }
    return value;
};

const TWELVE := digit(12)!;

const main := fn() {
    if TWELVE == 12 {
        io.println("twelve");
    }
};
"#;

const CONSTANT_QUESTION_FAILS: &str = r#"scope main;

const io := scope "std/io";

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 1 {
        return .none;
    }
    return count / 2;
};

const HALF := halve(3)?;

const main := fn() {
    if HALF == 1 {
        io.println("half");
    }
};
"#;

/// At compile time, in a constant's initializer, a `!` or `?` on a success gives the value and on a failure fails the
/// build, the error at that initializer, R-036. The trace the failure carries is R-242's ring, which the Plan places at
/// P10; which phase checks that clause is a question to the designer, and this test asserts the failed build alone.
#[test]
fn r036_bang_or_question_mark_on_a_failure_in_a_constant_initializer_fails_the_build() {
    errors_run_prints("r036_constant_success", CONSTANT_BANG_SUCCEEDS, "seven\n");
    for (name, source, needle) in [
        ("r036_constant_bang", CONSTANT_BANG_FAILS, "const TWELVE := digit(12)!;"),
        ("r036_constant_question", CONSTANT_QUESTION_FAILS, "const HALF := halve(3)?;"),
    ] {
        let (code, _, diagnostics) = errors_program("build", name, source);
        assert_eq!(code, ERRORS_EXIT_PROGRAM_WRONG, "{name}: the build fails: {diagnostics:?}");
        let errors = errors_only(&diagnostics);
        assert_eq!(errors.len(), 1, "{name}: one error: {diagnostics:?}");
        assert_eq!(errors_primary_line(&errors[0]), Some(errors_line(source, needle)), "{name}: at `{needle}`");
    }
}

const STRUCTURAL_SAME: &str = r#"scope main;

const reordered := fn(error: *union { b; a; }) -> *union { a; b; } {
    return error;
};

const widened := fn(error: union { a; b; }) -> union { a; b; c; } {
    return error;
};
"#;

const STRUCTURAL_POINTER_WIDER: &str = r#"scope main;

const wider := fn(error: *union { a; b; }) -> *union { a; b; c; } {
    return error;
};
"#;

const STRUCTURAL_OTHER_PAYLOAD: &str = r#"scope main;

const other_payload := fn(error: union { a: u8; }) -> union { a: u32; b; } {
    return error;
};
"#;

/// Anonymous unions are structural: the same variants in any order are one type of one layout, so a pointer to one is
/// a pointer to the other, and a union converts at a wrap site only into a union holding all its variants with the same
/// payloads, R-253.
#[test]
fn r253_error_unions_are_structural_one_type_in_any_order_and_widen_by_variants() {
    errors_one_error_at(STRUCTURAL_POINTER_WIDER, "return error;", &[], "a wider union is another pointee type");
    errors_one_error_at(STRUCTURAL_OTHER_PAYLOAD, "return error;", &[], "`a: u8` is not `a: u32`");
    errors_checks_clean(STRUCTURAL_SAME, "one type in either order, widened by its variants at a return");
}

const LATTICE_BELOW: &str = r#"scope main;

const error := scope "std/error";

const parse := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
    return text.count;
};

const handled := fn(text: String) -> Result(u64, union { empty; }) {
    return switch parse(text) {
        case .value(count): { count };
        case .error(.empty): { .error(.empty) };
        case .error(.too_long(_)): { 8 };
    };
};

const listed := fn(text: String) -> Result(u64, union { empty; too_long: u64; not_ascii; }) {
    return parse(text)!;
};

const reported := fn(text: String) -> Result(u64, error.Error) {
    return parse(text)!;
};
"#;

/// `LATTICE_BELOW` with one more function, whose `!` meets a callee error the caller's union does not lie above.
fn lattice_with(function: &str) -> String {
    format!("{LATTICE_BELOW}\n{function}")
}

/// A `!` needs the callee's error below the caller's: a caller lacking a variant is a compile error naming it, so it
/// either handles it in a `switch` or lists it, and a callee failing with `error.Error` under a caller listing its
/// union in full is the same error, R-253.
#[test]
fn r253_bang_needs_the_callee_error_below_the_callers_naming_the_missing_variant() {
    let narrow = lattice_with(
        "const narrow := fn(text: String) -> Result(u64, union { empty; }) {\n    let count := parse(text)!;\n    \
         return count;\n};\n",
    );
    errors_one_error_at(&narrow, "let count := parse(text)!;", &["too_long"], "the caller lacks `too_long`");
    let from_error = lattice_with(
        "const unlisted := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {\n    \
         let count := reported(text)!;\n    return count;\n};\n",
    );
    errors_one_error_at(&from_error, "let count := reported(text)!;", &[], "`error.Error` lies above every union");
    errors_checks_clean(LATTICE_BELOW, "handled in a `switch`, listed, or reported as `error.Error`");
}

const ERROR_SWITCH_PARSE: &str = r#"scope main;

const parse := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
    return text.count;
};

const failure_code := fn(failure: union { empty; too_long: u64; }) -> u64 {
    return switch failure {
        case .empty: { 0 };
        case .too_long(count): { count };
    };
};

const any_failure := fn(text: String) -> u64 {
    return switch parse(text) {
        case .value(count): { count };
        case .error(failure): { failure_code(failure) };
    };
};
"#;

/// A `switch` over an error union names every variant, the error naming the one left out, and an arm
/// `.error(failure)` binds the whole union and covers every variant, R-253.
#[test]
fn r253_switch_over_an_error_union_names_every_variant_and_an_error_arm_covers_all() {
    let partial = format!(
        "{ERROR_SWITCH_PARSE}\nconst partial := fn(text: String) -> u64 {{\n    let code := switch parse(text) {{\n        \
         case .value(count): {{ count }};\n        case .error(.empty): {{ 0 }};\n    }};\n    return code;\n}};\n"
    );
    let needle = "let code := switch parse(text) {";
    errors_one_error_at(&partial, needle, &["too_long"], "the switch leaves out `too_long`");
    errors_checks_clean(ERROR_SWITCH_PARSE, "`.error(failure)` covers every variant");
}

const INFERRED_JOIN: &str = r#"scope main;

const digit := fn(byte: u8) -> Result(u8, _) {
    if byte < 48 {
        return .error(.below(byte));
    }
    if byte > 57 {
        return .error(.above(byte));
    }
    return byte - 48;
};

const two_digits := fn(high: u8, low: u8) -> Result(u8, _) {
    if high == 48 {
        return .error(.leading_zero);
    }
    return digit(high)! * 10 + digit(low)!;
};

pub const listed := fn(high: u8, low: u8) -> Result(u8, union { above: u8; below: u8; leading_zero; }) {
    return two_digits(high, low)!;
};
"#;

/// A function that is not `pub` writes `Result(T, _)` and its error union is the join of everything its body
/// returns, its own `.error(...)` variants and every `!` it passes, R-253.
#[test]
fn r253_an_inferred_error_union_is_the_join_of_what_the_body_returns() {
    let short = format!(
        "{INFERRED_JOIN}\npub const short := fn(high: u8, low: u8) -> Result(u8, union {{ above: u8; below: u8; }}) {{\n    \
         let number := two_digits(high, low)!;\n    return number;\n}};\n"
    );
    let needle = "let number := two_digits(high, low)!;";
    errors_one_error_at(&short, needle, &["leading_zero"], "the inferred join holds `leading_zero`");
    errors_checks_clean(INFERRED_JOIN, "the inferred join is `above`, `below` and `leading_zero`");
}

const INFERRED_WITH_ERROR: &str = r#"scope main;

const error := scope "std/error";

const opened := fn(code: u32) -> Result(u32, _) {
    if code == 2 {
        return .error(.locked);
    }
    if code == 0 {
        return 1;
    }
    return .error(error.create(.box_missing, "the box is missing"));
};

const opened_twice := fn(code: u32) -> Result(u32, error.Error) {
    return opened(code)! + opened(code)!;
};
"#;

const INFERRED_TWO_PAYLOADS: &str = r#"scope main;

const mixed := fn(count: u32) -> Result(u32, _) {
    if count == 0 {
        return .error(.bad(count));
    }
    if count > 9 {
        return .error(.bad("too large"));
    }
    return count;
};
"#;

/// An `error.Error` among what an inferred body returns makes its error `error.Error`, which no listed union lies
/// above, and one variant name with two payload types is an error naming both, R-253.
#[test]
fn r253_an_inferred_join_with_error_error_is_error_error_and_one_name_with_two_payloads_errors() {
    let listed = format!(
        "{INFERRED_WITH_ERROR}\nconst listed := fn(code: u32) -> Result(u32, union {{ locked; box_missing; }}) {{\n    \
         let count := opened(code)!;\n    return count;\n}};\n"
    );
    let needle = "let count := opened(code)!;";
    errors_one_error_at(&listed, needle, &[], "the join is `error.Error`, above every listed union");
    errors_checks_clean(INFERRED_WITH_ERROR, "the join is `error.Error`");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), INFERRED_TWO_PAYLOADS.as_bytes());
    let errors = errors_only(&diagnostics);
    assert_eq!((code, errors.len()), (ERRORS_EXIT_PROGRAM_WRONG, 1), "`bad` with two payloads: {diagnostics:?}");
    let text = errors_diagnostic_text(&errors[0]);
    for word in ["bad", "u32", "String"] {
        assert!(text.contains(word), "the error names `{word}`: {text}");
    }
}

const UNDERSCORE_PUB: &str = r#"scope main;

pub const parse := fn(text: String) -> Result(u64, _) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};
"#;

const UNDERSCORE_FUNCTION_TYPE: &str = r#"scope main;

const each := fn(text: String, handler: fn(text: String) -> Result(void, _)) {
    _ = handler(text);
};
"#;

const UNDERSCORE_FIELD: &str = r#"scope main;

const Job := struct {
    outcome: Result(u32, _);
};
"#;

const UNDERSCORE_GENERIC_ARGUMENT: &str = r#"scope main;

const first := fn(count: u32) -> Option(Result(u32, _)) {
    if count == 0 {
        return .none;
    }
    let outcome: Result(u32, union { empty; }) = .error(.empty);
    return outcome;
};
"#;

const UNDERSCORE_CYCLE: &str = r#"scope main;

const countdown := fn(count: u32) -> Result(u32, _)
limit depth 16
{
    if count == 0 {
        return .error(.exhausted);
    }
    if count == 1 {
        return 1;
    }
    return countdown(count - 1)!;
};
"#;

/// `_` stands only in the signature of a declared function that is not `pub` and on no call cycle: a `pub` function
/// spells its union out, a function value's type, a generic type's argument and a field type write it in full, the
/// argument refused even in a return type whose body returns one union to infer, and a function on a cycle is an error
/// offering the inferred union, whose fix checks, R-253.
#[test]
fn r253_underscore_stands_only_in_a_non_pub_acyclic_declared_signature() {
    errors_one_error_at(UNDERSCORE_PUB, "pub const parse", &[], "a `pub` function spells its union out");
    errors_one_error_at(UNDERSCORE_FUNCTION_TYPE, "handler: fn(", &[], "a function value's type writes its union");
    let needle = "-> Option(Result(u32, _))";
    errors_one_error_at(UNDERSCORE_GENERIC_ARGUMENT, needle, &[], "a generic type's argument writes its union");
    errors_one_error_at(UNDERSCORE_FIELD, "outcome: Result", &[], "a field type writes its union");
    let diagnostic = errors_one_error_at(UNDERSCORE_CYCLE, "const countdown", &[], "a function on a cycle");
    let fixed = errors_edits_apply(UNDERSCORE_CYCLE, &diagnostic);
    assert!(!fixed.contains("Result(u32, _)"), "the fix writes the inferred union: {fixed}");
    errors_checks_clean(&fixed, "the union the error offers checks");
}

const INTO_ERROR_ERROR: &str = r#"scope main;

const io := scope "std/io";
const error := scope "std/error";

const Malformed := struct {
    offset: u32;
};

const Malformed.exit_code: u8 = 65;

const unsealed := fn(step: u32) -> Result(void, union { sealed; }) {
    if step == 1 {
        return .error(.sealed);
    }
};

const box_open := fn(step: u32) -> Result(void, error.Error) {
    if step == 2 {
        return .error(.box_missing);
    }
};

const lid_open := fn(step: u32) -> Result(void, error.Error) {
    if step == 3 {
        return .error(error.create(.lid_stuck, "the lid is stuck"));
    }
};

const label_read := fn(step: u32) -> Result(void, union { malformed: Malformed; too_long: u64; }) {
    if step == 4 {
        return .error(.malformed(.{ offset = 7 }));
    }
    if step == 5 {
        return .error(.too_long(300));
    }
};

const opened := fn(step: u32) -> Result(void, error.Error) {
    unsealed(step)!;
    box_open(step)!;
    lid_open(step)!;
    label_read(step)!;
};

const report := fn(outcome: Result(void, error.Error)) {
    switch outcome {
        case .value(_): {
            io.println("opened");
        };
        case .error(failure): {
            io.println(failure.name);
            switch failure.exit_code {
                case 1: {
                    io.println("exit code 1");
                };
                case 65: {
                    io.println("exit code 65");
                };
                case _: {
                    io.println("wrong");
                };
            }
        };
    }
};

const main := fn() {
    report(opened(0));
    report(opened(1));
    report(opened(2));
    report(opened(3));
    report(opened(4));
    report(opened(5));
    switch opened(3) {
        case .value(_): {
            io.println("wrong");
        };
        case .error(failure): {
            io.println(failure.message);
        };
    }
};
"#;

/// Every error union converts to `error.Error` at a wrap site keeping its variant's static `name`, a function
/// returning `error.Error` builds `.error(.box_missing)` directly, and `error.create(.name, message)` builds one with
/// that name and message; its `exit_code` is the failing variant's payload type's, 65 for `Malformed`, and 1 for a
/// variant without a payload or whose payload, `u64`, attaches none, R-253, R-242.
#[test]
fn r253_every_error_union_converts_to_error_error_and_error_create_builds_one() {
    errors_run_prints(
        "r253_error_error",
        INTO_ERROR_ERROR,
        "opened\nsealed\nexit code 1\nbox_missing\nexit code 1\nlid_stuck\nexit code 1\nmalformed\nexit code 65\n\
         too_long\nexit code 1\nthe lid is stuck\n",
    );
}

const VALIDATED: &str = r#"const Validated := union(T: type) {
    @implicit valid: T;
    invalid: String;
};

const Validated.(_!) := fn(checked: Validated($T)) -> Branch(T, String) {
    return switch checked {
        case .valid(value): { .proceed(value) };
        case .invalid(reason): { .stop(reason) };
    };
};

const Validated.from_residual := fn(reason: String) -> Validated($T) {
    return .invalid(reason);
};

const age_check := fn(age: u32) -> Validated(u32) {
    if age > 150 {
        return .invalid("age past 150");
    }
    return age;
};
"#;

/// A program of the scope line, `imports`, `VALIDATED` and `rest`.
fn validated_program(imports: &str, rest: &str) -> String {
    format!("scope main;\n\n{imports}{VALIDATED}\n{rest}")
}

/// The import of `std/io` the programs printing their outcome make.
const IO_IMPORT: &str = "const io := scope \"std/io\";\n\n";

const VALIDATED_MAIN: &str = r#"const ages_sum := fn(first: u32, second: u32) -> Validated(u32) {
    return age_check(first)! + age_check(second)!;
};

const report := fn(checked: Validated(u32)) {
    switch checked {
        case .valid(total): {
            if total == 70 {
                io.println("valid 70");
            } else {
                io.println("wrong");
            }
        };
        case .invalid(reason): {
            io.println(reason);
        };
    }
};

const main := fn() {
    report(ages_sum(30, 40));
    report(ages_sum(30, 200));
};
"#;

/// A program's own `Validated(T)` attaches `(_!)` returning a `Branch` and `from_residual`, and reads, wraps by its
/// `@implicit` variant and propagates exactly as `Result(T, E)` does, R-236.
#[test]
fn r236_a_programs_own_validated_reads_wraps_and_propagates_as_result_does() {
    errors_run_prints("r236_validated", &validated_program(IO_IMPORT, VALIDATED_MAIN), "valid 70\nage past 150\n");
}

const OUTCOME: &str = r#"const Outcome := union(T: type) {
    @implicit done: T;
    missing;
    failed: String;
};

const Outcome.from_residual := fn(residual: void) -> Outcome($T) {
    return .missing;
};

const Outcome.from_residual := fn(residual: String) -> Outcome($T) {
    return .failed(residual);
};

const checked_age := fn(age: ?u32) -> Outcome(u32) {
    let present := age?;
    let checked := age_check(present)!;
    return checked;
};

const report := fn(outcome: Outcome(u32)) {
    switch outcome {
        case .done(age): {
            if age == 30 {
                io.println("done 30");
            } else {
                io.println("wrong");
            }
        };
        case .missing: {
            io.println("missing");
        };
        case .failed(reason): {
            io.println(reason);
        };
    }
};

const main := fn() {
    report(checked_age(30));
    report(checked_age(.none));
    report(checked_age(200));
};
"#;

const OUTCOME_RESIDUAL_REFUSED: &str = r#"const parsed := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const Outcome := union(T: type) {
    @implicit done: T;
    failed: String;
};

const Outcome.from_residual := fn(residual: String) -> Outcome($T) {
    return .failed(residual);
};

const length := fn(text: String) -> Outcome(u64) {
    let count := parsed(text)!;
    return count;
};

const main := fn() {
    switch length("abc") {
        case .done(_): {
            io.println("done");
        };
        case .failed(reason): {
            io.println(reason);
        };
    }
};
"#;

/// The early return calls `from_residual` of the enclosing function's return type, resolved over the residual's type
/// like any overloaded call: one overload per residual it accepts, and a residual no overload takes is an error at the
/// operator, R-236.
#[test]
fn r236_from_residual_resolves_over_the_residual_type_one_overload_per_residual() {
    errors_run_prints("r236_overloads", &validated_program(IO_IMPORT, OUTCOME), "done 30\nmissing\nage past 150\n");
    let refused = validated_program(IO_IMPORT, OUTCOME_RESIDUAL_REFUSED);
    errors_one_error_at(&refused, "let count := parsed(text)!;", &[], "`Outcome` takes no union residual");
}

const TALLY: &str = r#"const Coded := union(T: type) {
    @implicit fine: T;
    code: u8;
};

const Coded.(_!) := fn(coded: Coded($T)) -> Branch(T, u8) {
    return switch coded {
        case .fine(value): { .proceed(value) };
        case .code(code): { .stop(code) };
    };
};

const Tally := union(T: type) {
    @implicit counted: T;
    failed;
};

const Tally.from_residual := fn(residual: $R) -> Tally($T)
requires R: Integer
{
    return .failed;
};

const coded_age := fn(age: u32) -> Coded(u32) {
    if age > 150 {
        return .code(1);
    }
    return age;
};

const tallied := fn(age: u32) -> Tally(u32) {
    let checked := coded_age(age)!;
    return checked;
};
"#;

/// One `from_residual` generic in `$R` accepts every residual meeting what it states, and a residual that fails its
/// `requires` is an error at the operator, R-236.
#[test]
fn r236_a_generic_from_residual_states_what_its_residual_must_be() {
    let refused = validated_program(
        "",
        &format!(
            "{TALLY}\nconst refused := fn(age: u32) -> Tally(u32) {{\n    let validated := age_check(age)!;\n    \
         return validated;\n}};\n"
        ),
    );
    errors_one_error_at(&refused, "let validated := age_check(age)!;", &["Integer"], "a `String` residual");
    let accepted = format!("scope main;\n\n{TALLY}");
    errors_checks_clean(&accepted, "a `u8` residual meets `Integer`");
}

const OWN_TYPE_OPERATOR: &str = r#"scope main;

const io := scope "std/io";

const Checked := union(T: type) {
    @implicit fine: T;
    rejected;
};

const type.(~_) := fn(T: type) -> type {
    return Checked(T);
};

const as_shorthand := fn(pointer: *Checked(s32)) -> *(~s32) {
    return pointer;
};

const positive := fn(value: s32) -> ~s32 {
    if value < 0 {
        return .rejected;
    }
    return value;
};

const report := fn(checked: ~s32) {
    switch checked {
        case .fine(value): {
            if value == 4 {
                io.println("fine 4");
            } else {
                io.println("wrong");
            }
        };
        case .rejected: {
            io.println("rejected");
        };
    }
};

const main := fn() {
    let held: Checked(s32) = 4;
    report(as_shorthand(&held));
    report(positive(4));
    report(positive(-3));
};
"#;

const OWN_TYPE_OPERATOR_OTHER: &str = r#"scope main;

const Checked := union(T: type) {
    @implicit fine: T;
    rejected;
};

const type.(~_) := fn(T: type) -> type {
    return Checked(T);
};

const as_shorthand := fn(pointer: *Checked(u64)) -> *(~s32) {
    return pointer;
};
"#;

/// A program writes its own prefix type operator as `language/core` writes `(?_)`: `type.(~_)` returning `Checked(T)`
/// makes `~T` that type itself, wrapped by its `@implicit` variant and read by pattern, and `~s32` is not
/// `Checked(u64)`, R-236.
#[test]
fn r236_a_program_declares_its_own_prefix_type_operator() {
    errors_run_prints("r236_type_operator", OWN_TYPE_OPERATOR, "fine 4\nfine 4\nrejected\n");
    errors_one_error_at(OWN_TYPE_OPERATOR_OTHER, "return pointer;", &[], "`*Checked(u64)` is not `*(~s32)`");
}

const RANGES: &str = r#"scope main;

const bytes := fn() -> RangeInclusive(u8) {
    return 0..=255;
};

const counts := fn(end: u64) -> Range(u64) {
    return 0..end;
};

const lanes := fn(low: f32x4, high: f32x4) -> Range(f32x4) {
    return low..high;
};

const letters := fn() -> u32 {
    let mut total: u32 = 0;
    for letter in 'a'..='z' {
        total = total + 1;
    }
    return total;
};
"#;

const RANGE_CHARACTER_EXCLUSIVE: &str = r#"scope main;

const letters := fn() -> u32 {
    let mut total: u32 = 0;
    for letter in 'a'..'z' {
        total = total + 1;
    }
    return total;
};
"#;

const RANGE_TEXT: &str = r#"scope main;

const words := fn() -> Range(String) {
    return "a".."b";
};
"#;

const RANGE_FLOAT_INDEX: &str = r#"scope main;

const front := fn(values: Slice(*u32)) -> Slice(*u32) {
    return values[0.0..1.0];
};
"#;

/// `a..b` and `a..=b` are `language/core`'s generic operators over `Addable` types, the numbers and the vectors,
/// returning `Range(T)` and `RangeInclusive(T)`, so `0..=255` over `u8` is a value and `f32x4` makes a range; `walk`
/// takes an `Integer` range, or a `char` one only through `..=`, and indexing over a range requires `Integer`, R-236.
#[test]
fn r236_ranges_are_std_generic_operators_over_addable_types() {
    errors_one_error_at(RANGE_CHARACTER_EXCLUSIVE, "for letter in 'a'..'z'", &[], "`..` over `char` walks not");
    errors_one_error_at(RANGE_TEXT, "return \"a\"..\"b\";", &["Addable"], "`String` is not `Addable`");
    errors_one_error_at(RANGE_FLOAT_INDEX, "values[0.0..1.0]", &["Integer"], "an `f64` range indexes not");
    errors_checks_clean(RANGES, "ranges over `u8`, `u64`, `f32x4` and `char`");
}

const OWN_WALK_AND_PIPE: &str = r#"scope main;

const io := scope "std/io";

const Countdown := struct {
    remaining: u32;
};

const Countdown.walk := fn(countdown: Countdown) -> Countdown {
    return countdown;
};

const Countdown.next := fn(state: *mut Countdown) -> ?u32 {
    if state.remaining == 0 {
        return .none;
    }
    state.remaining = state.remaining - 1;
    return state.remaining;
};

const doubled := fn(value: u32) -> u32 {
    return value * 2;
};

const added := fn(value: u32, amount: u32) -> u32 {
    return value + amount;
};

const main := fn() {
    let start: Countdown = .{ remaining = 3 };
    let mut total: u32 = 0;
    for left in start {
        total = total + left;
    }
    let piped := total |> doubled |> added(1);
    if piped == 7 {
        io.println("walked 2, 1, 0 and piped to 7");
    } else {
        io.println("wrong");
    }
};
"#;

/// `for` takes any type that attaches `walk`, a program's own `Countdown` among them, and `|>` any call, a program's
/// own functions among them, a bare step called with the piped value alone, R-236, R-194, R-218.
#[test]
fn r236_for_takes_any_type_attaching_walk_and_pipe_any_call() {
    errors_run_prints("r236_own_walk", OWN_WALK_AND_PIPE, "walked 2, 1, 0 and piped to 7\n");
}

// P6: shapes, constructor shapes and the members `std` induces, R-223, R-373, R-237, R-226, R-030.

/// Where the shape tests write the programs they run, under the build's own directory.
const SHAPE_PROGRAM_DIRECTORY: &str = "target/frontend_tests/shapes";
const SHAPE_TRACE_PATH: &str = "/project/out/trace.json";
/// The name of the memoized membership query, COMPILER_SPEC, Overload resolution: one span per execution.
const MEMBERSHIP_QUERY: &str = "type_meets";

/// Three probes a program calls to ask whether a type meets a shape: each checks only its `requires` clause.
const SHAPE_PROBES: &str = r"
const equatable_probe := fn(T: type) -> u32
requires T: Equatable
{
    return 0;
};

const hashable_probe := fn(T: type) -> u32
requires T: Hashable
{
    return 0;
};

const ordered_probe := fn(T: type) -> u32
requires T: Ordered
{
    return 0;
};
";

/// A program's way to print a comparison's outcome.
const SHAPE_VERDICT: &str = r#"
const verdict := fn(holds: b8) -> String {
    if holds {
        return "equal";
    }
    return "apart";
};
"#;

/// The 1-based line of the first line of `source` holding `needle`.
fn shape_line(source: &str, needle: &str) -> u64 {
    let index = source.lines().position(|line| line.contains(needle));
    let index = index.unwrap_or_else(|| panic!("`{needle}` stands in the program"));
    u64::try_from(index + 1).expect("a line number fits")
}

/// The 1-based lines of every line of `source` holding `needle`, in order.
fn shape_lines(source: &str, needle: &str) -> Vec<u64> {
    let lines = source.lines().enumerate().filter(|(_, line)| line.contains(needle));
    lines.map(|(index, _)| u64::try_from(index + 1).expect("a line number fits")).collect()
}

/// The line an error without a primary span reports, so it never drops out of the lines a test compares.
const SHAPE_NO_LINE: u64 = 0;

/// `nya check -format json` over `source` on the simulated platform: the exit code, each error's line, in order, and
/// the errors.
fn shape_check(source: &str) -> (u8, Vec<u64>, Vec<serde_json::Value>) {
    shape_check_files(&[], source)
}

/// `shape_check` with `files`, each a path and its text, written beside the program first.
fn shape_check_files(files: &[(&str, &str)], source: &str) -> (u8, Vec<u64>, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let errors: Vec<serde_json::Value> =
        diagnostics.into_iter().filter(|diagnostic| diagnostic["severity"] == "error").collect();
    let line = |error: &serde_json::Value| error["spans"][0]["line"].as_u64().unwrap_or(SHAPE_NO_LINE);
    let lines = errors.iter().map(line).collect();
    (code, lines, errors)
}

/// `nya check -format json` over `source` on the simulated platform: the exit code and every event it writes.
fn shape_check_events(source: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["check", SOURCE_PATH, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    (code, events)
}

/// `nya check -compiler_trace` over `source` on the simulated platform: the exit code, the diagnostic count and the
/// executions of the membership query the trace holds.
fn shape_membership_queries(source: &str) -> (u8, usize, usize) {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["check", SOURCE_PATH, "-format", "json", "-compiler_trace", SHAPE_TRACE_PATH].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .count();
    let trace = platform.files.read(Path::new(SHAPE_TRACE_PATH)).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace holds traceEvents");
    let queries = events.iter().filter(|event| event["name"] == MEMBERSHIP_QUERY && event["ph"] == "B").count();
    (code, diagnostics, queries)
}

/// `nya run -format json` over `source`, written as the program `name` on the real platform: the exit code and the
/// program's standard output.
fn shape_run(name: &str, source: &str) -> (u8, String) {
    shape_run_files(name, &[], source)
}

/// `shape_run` with `files`, each a file name and its text, written beside the program's `main.nl` first.
fn shape_run_files(name: &str, files: &[(&str, &str)], source: &str) -> (u8, String) {
    shape_run_arguments(name, files, &[], source)
}

/// `shape_run` built in the build mode `mode`, `nya run <mode>`.
fn shape_run_mode(name: &str, mode: &str, source: &str) -> (u8, String) {
    shape_run_arguments(name, &[], &[mode], source)
}

/// `shape_run_files` with `extra` arguments after the program's path.
fn shape_run_arguments(name: &str, files: &[(&str, &str)], extra: &[&str], source: &str) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = Path::new(SHAPE_PROGRAM_DIRECTORY).join(name);
    for (file, text) in files {
        platform.files.write(&directory.join(file), text.as_bytes()).expect("the program's file writes");
    }
    let path = directory.join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let path = path.to_str().expect("the program's path is UTF-8").to_owned();
    let mut arguments = vec!["run".to_owned(), path, "-format".to_owned(), "json".to_owned()];
    arguments.extend(extra.iter().map(|argument| (*argument).to_owned()));
    let code = cli::run(&arguments, &platform);
    let stdout = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    (code, stdout)
}

#[test]
fn r223_shape_met_by_fields_and_attachments_never_declared() {
    let shape = r#"scope main;

const Named := struct {
    name: String;
};
const Named.label: fn(item: *Self) -> String;

const label_of := fn(item: *$T) -> String
requires T: Named
{
    let name := item.name;
    return item.label();
};

const Player := struct {
    name: String;
    level: u32;
};
const Player.label := fn(player: *Player) -> String {
    return player.name;
};
"#;
    let met = [
        shape,
        r#"
const main := fn() {
    let player: Player = .{ name = "ada", level = 3 };
    let label := label_of(&player);
};
"#,
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&met);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "a type with the fields and the attachment meets the shape: {diagnostics:?}"
    );
    let missed = [
        shape,
        r#"
const Rock := struct {
    name: String;
};

const Tag := struct {
    name: u32;
};
const Tag.label := fn(tag: *Tag) -> String {
    return "tag";
};

const Loose := struct {
    name: String;
};
const loose_label := fn(item: *Loose) -> String {
    return item.name;
};

const main := fn() {
    let rock: Rock = .{ name = "granite" };
    let tag: Tag = .{ name = 7 };
    let loose: Loose = .{ name = "free" };
    let rock_label := label_of(&rock);
    let tag_label := label_of(&tag);
    let loose_label_text := label_of(&loose);
};
"#,
    ]
    .concat();
    let expected = vec![
        shape_line(&missed, "label_of(&rock)"),
        shape_line(&missed, "label_of(&tag)"),
        shape_line(&missed, "label_of(&loose)"),
    ];
    let (code, lines, diagnostics) = shape_check(&missed);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a missing attachment, a field of another type and a free function each miss the shape at the call: \
         {diagnostics:?}"
    );
}

#[test]
fn r223_member_writing_through_mut_fails_a_reading_requirement() {
    let program = r"scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Resized := struct {};
const Resized.grow: fn(item: *mut Self) -> u32;

const Viewed := struct {};
const Viewed.view: fn(item: *mut Self) -> *Self;

const weight_of := fn(item: *$T) -> u32
requires T: Weighted
{
    return item.weight();
};

const grown := fn(item: *mut $T) -> u32
requires T: Resized
{
    return item.grow();
};

const viewed := fn(item: *mut $T) -> *T
requires T: Viewed
{
    return item.view();
};

const Stone := struct {
    mass: u32;
};
const Stone.weight := fn(stone: Stone) -> u32 {
    return stone.mass;
};

const Brick := struct {
    mass: u32;
};
const Brick.weight := fn(brick: *Brick) -> u32 {
    return brick.mass;
};
const Brick.grow := fn(brick: *Brick) -> u32 {
    return brick.mass;
};

const Chest := struct {
    mass: u32;
};
const Chest.weight := fn(chest: *mut Chest) -> u32 {
    chest.mass = chest.mass + 1;
    return chest.mass;
};
const Chest.grow := fn(chest: *mut Chest) -> u32 {
    chest.mass = chest.mass + 1;
    return chest.mass;
};

const Mirror := struct {
    mass: u32;
};
const Mirror.view := fn(mirror: *mut Mirror) -> *mut Mirror {
    return mirror;
};

const main := fn() {
    let mut stone: Stone = .{ mass = 1 };
    let mut brick: Brick = .{ mass = 2 };
    let mut chest: Chest = .{ mass = 3 };
    let mut mirror: Mirror = .{ mass = 4 };
    let stone_weight := weight_of(&stone);
    let brick_weight := weight_of(&brick);
    let brick_grown := grown(&mut brick);
    let chest_grown := grown(&mut chest);
    let mirror_view := viewed(&mut mirror);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "by value and `*T` meet `*Self`, `*T` and `*mut T` meet `*mut Self`, a returned `*mut T` meets `*T`: \
         {diagnostics:?}"
    );
    let writing =
        program.replace("    let mirror_view", "    let chest_weight := weight_of(&chest);\n    let mirror_view");
    let (code, lines, diagnostics) = shape_check(&writing);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&writing, "weight_of(&chest)")]),
        "a member taking `*mut T` never meets `fn(item: *Self)`: {diagnostics:?}"
    );
}

#[test]
fn r223_own_attachment_wins_over_shape_default() {
    let program = r#"scope main;

const io := scope "std/io";

const Greeter := struct {};
const Greeter.name: fn(item: *Self) -> String;
const Greeter.greeting := fn(item: *Self) -> String {
    return item.name();
};

const greet := fn(item: *$T) -> String
requires T: Greeter
{
    return item.greeting();
};

const Cat := struct {
    lives: u8;
};
const Cat.name := fn(cat: *Cat) -> String {
    return "cat";
};

const Dog := struct {
    age: u8;
};
const Dog.name := fn(dog: *Dog) -> String {
    return "dog";
};
const Dog.greeting := fn(dog: *Dog) -> String {
    return "woof";
};

const main := fn() {
    let cat: Cat = .{ lives = 9 };
    let dog: Dog = .{ age = 3 };
    io.println(cat.greeting());
    io.println(dog.greeting());
    io.println(greet(&cat));
    io.println(greet(&dog));
};
"#;
    assert_eq!(
        shape_run("r223_default", program),
        (0, "cat\nwoof\ncat\nwoof\n".to_owned()),
        "the default supplies `greeting` to a member without one, and a member's own attachment wins"
    );
}

#[test]
fn r223_two_defaults_at_one_step_error_at_each_use() {
    let shapes = r#"scope main;

const Loud := struct {};
const Loud.size: fn(item: *Self) -> u32;
const Loud.label := fn(item: *Self) -> String {
    return "loud";
};

const Quiet := struct {};
const Quiet.size: fn(item: *Self) -> u32;
const Quiet.label := fn(item: *Self) -> String {
    return "quiet";
};

const Bell := struct {
    mass: u32;
};
const Bell.size := fn(bell: *Bell) -> u32 {
    return bell.mass;
};
"#;
    let declared = [shapes, "\nconst main := fn() {\n    let bell: Bell = .{ mass = 2 };\n};\n"].concat();
    let (code, lines, diagnostics) = shape_check(&declared);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "two shapes defaulting one name are no error at the declarations: {diagnostics:?}"
    );
    let used = [
        shapes,
        r"
const main := fn() {
    let bell: Bell = .{ mass = 2 };
    let first := bell.label();
    let second := bell.label();
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&used);
    assert_eq!(
        (code, lines),
        (1, shape_lines(&used, "bell.label()")),
        "each use needing the function is an error: {diagnostics:?}"
    );
    for diagnostic in &diagnostics {
        let text = diagnostic.to_string();
        assert!(text.contains("Loud") && text.contains("Quiet"), "the error names both defaults: {text}");
    }
    let own = used.replace(
        "\nconst main",
        "const Bell.label := fn(bell: *Bell) -> String {\n    return \"bell\";\n};\n\nconst main",
    );
    let (code, lines, diagnostics) = shape_check(&own);
    assert_eq!((code, lines), (0, vec![]), "the member's own attachment wins over both defaults: {diagnostics:?}");
}

#[test]
fn r223_generic_body_takes_defaults_only_from_required_shapes() {
    let program = r"scope main;

const Measurable := struct {};
const Measurable.size: fn(item: *Self) -> u32;

const Loud := struct {};
const Loud.size: fn(item: *Self) -> u32;
const Loud.shout := fn(item: *Self) -> u32 {
    return item.size() * 2;
};

const Bell := struct {
    mass: u32;
};
const Bell.size := fn(bell: *Bell) -> u32 {
    return bell.mass;
};

const doubled_loud := fn(item: *$T) -> u32
requires T: Loud
{
    let shouted := item.shout();
    return shouted;
};

const doubled_measurable := fn(item: *$T) -> u32
requires T: Measurable
{
    return item.shout();
};

const main := fn() {
    let bell: Bell = .{ mass = 2 };
    let concrete := bell.shout();
    let through_loud := doubled_loud(&bell);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "return item.shout();")]),
        "a concrete type takes the default, a generic body only from the shapes its `requires` names: {diagnostics:?}"
    );
}

#[test]
fn r223_included_shapes_and_associated_types_are_required() {
    let shapes = r"scope main;

const Combinable := struct {};
const Combinable.combine: fn(left: *Self, right: *Self) -> Self;

const Collapsible := struct {} requires Self: Combinable;
const Collapsible.empty: fn() -> Self;

const doubled := fn(item: *$T) -> T
requires T: Collapsible
{
    return item.combine(item);
};

const Container := struct {};
const Container.Item: type;
const Container.first: fn(container: *Self) -> Self.Item;

const first_of := fn(container: *$T) -> T.Item
requires T: Container
{
    return container.first();
};

const Total := struct {
    amount: u32;
};
const Total.combine := fn(left: *Total, right: *Total) -> Total {
    return .{ amount = left.amount + right.amount };
};
const Total.empty := fn() -> Total {
    return .{ amount = 0 };
};

const Countdown := struct {
    start: u32;
};
const Countdown.Item := u32;
const Countdown.first := fn(countdown: *Countdown) -> u32 {
    return countdown.start;
};
";
    let met = [
        shapes,
        r"
const main := fn() {
    let total: Total = .{ amount = 2 };
    let countdown: Countdown = .{ start = 3 };
    let twice := doubled(&total);
    let first := first_of(&countdown);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&met);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "the included shape's names are required without restating, the associated type through `Self.Item`: \
         {diagnostics:?}"
    );
    let missed = [
        shapes,
        r"
const Emptied := struct {
    amount: u32;
};
const Emptied.empty := fn() -> Emptied {
    return .{ amount = 0 };
};

const Bare := struct {
    start: u32;
};
const Bare.first := fn(bare: *Bare) -> u32 {
    return bare.start;
};

const Narrow := struct {
    start: u32;
};
const Narrow.Item := u8;
const Narrow.first := fn(narrow: *Narrow) -> u32 {
    return narrow.start;
};

const main := fn() {
    let emptied: Emptied = .{ amount = 2 };
    let bare: Bare = .{ start = 3 };
    let narrow: Narrow = .{ start = 4 };
    let twice := doubled(&emptied);
    let bare_first := first_of(&bare);
    let narrow_first := first_of(&narrow);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&missed, "doubled(&emptied)"),
        shape_line(&missed, "first_of(&bare)"),
        shape_line(&missed, "first_of(&narrow)"),
    ];
    let (code, lines, diagnostics) = shape_check(&missed);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a type missing the included shape, the associated type, or matching it wrongly misses at the call: \
         {diagnostics:?}"
    );
}

#[test]
fn r223_shape_whose_defaults_reach_each_other_is_an_error() {
    let program = r"scope main;

const Looping := struct {};
const Looping.size: fn(item: *Self) -> u32;
const Looping.first := fn(item: *Self) -> u32 {
    return item.second();
};
const Looping.second := fn(item: *Self) -> u32 {
    return item.first();
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "const Looping := struct {};")]),
        "defaults reaching each other with no requirement between them are one error at the shape: {diagnostics:?}"
    );
    let text = diagnostics[0].to_string();
    assert!(text.contains("first") && text.contains("second"), "the error names the cycle: {text}");
    let broken = program.replace(
        "const Looping := struct {};\n",
        "const Looping := struct {};\nconst Looping.second: fn(item: *Self) -> u32;\n",
    );
    let broken = broken.replace("const Looping.second := fn(item: *Self) -> u32 {\n    return item.first();\n};\n", "");
    let (code, lines, diagnostics) = shape_check(&broken);
    assert_eq!((code, lines), (0, vec![]), "a requirement between the defaults breaks the cycle: {diagnostics:?}");
}

#[test]
fn r223_float_is_outside_the_shapes_and_total_order_is_inside() {
    let program = [
        "scope main;\n",
        SHAPE_PROBES,
        r"
const compared := fn(left: f32, right: f32) -> b8 {
    return left == right or left < right;
};

const main := fn() {
    let total_ordered := ordered_probe(Ordered.total(f32));
    let total_equatable := equatable_probe(Ordered.total(f32));
    let float_equatable := equatable_probe(f32);
    let float_ordered := ordered_probe(f32);
    let float_hashable := hashable_probe(f32);
    let double_equatable := equatable_probe(f64);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&program, "probe(f32)"),
        shape_line(&program, "ordered_probe(f32)"),
        shape_line(&program, "hashable_probe(f32)"),
        shape_line(&program, "probe(f64)"),
    ];
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a float keeps `==` and `<` but meets no `Equatable`, `Ordered` or `Hashable`; `Ordered.total(f32)` meets \
         `Ordered` and `Equatable`: {diagnostics:?}"
    );
}

#[test]
fn r223_total_order_of_f32_tells_zeros_apart_and_a_nan_equal() {
    let program = [
        "scope main;\n\nconst io := scope \"std/io\";\n",
        SHAPE_VERDICT,
        r"
const Total := Ordered.total(f32);

const main := fn() {
    let zero: f32 = 0.0;
    let negative_zero: f32 = -0.0;
    let total_zero: Total = 0.0;
    let total_negative_zero: Total = -0.0;
    io.println(verdict(negative_zero == zero));
    io.println(verdict(f32.nan == f32.nan));
    io.println(verdict(total_negative_zero == total_zero));
    io.println(verdict(Total.nan == Total.nan));
};
",
    ]
    .concat();
    assert_eq!(
        shape_run("r223_total_order", &program),
        (0, "equal\napart\napart\nequal\n".to_owned()),
        "a plain `f32` `==` is IEEE 754's, while `Ordered.total(f32)`'s own `(_ == _)` tells `-0.0` from `0.0` and \
         finds a NaN equal to itself"
    );
}

/// The integer types of R-223's table, each with whether it is signed.
const CORE_INTEGERS: [(&str, bool); 10] = [
    ("u8", false),
    ("u16", false),
    ("u32", false),
    ("u64", false),
    ("u128", false),
    ("s8", true),
    ("s16", true),
    ("s32", true),
    ("s64", true),
    ("s128", true),
];

/// The `language/core` shapes of R-223's table that `r223_core_shapes_hold_for_exactly_the_types_their_table_lists`
/// asks about, each with its probe's name.
const CORE_SHAPES: [(&str, &str); 10] = [
    ("addable", "Addable"),
    ("numeric", "Numeric"),
    ("integer", "Integer"),
    ("signed", "Signed"),
    ("unsigned", "Unsigned"),
    ("float", "Float"),
    ("ordered", "Ordered"),
    ("enumeration", "Enumeration"),
    ("structure", "Structure"),
    ("four_bytes", "Sized(4)"),
];

#[test]
fn r223_core_shapes_hold_for_exactly_the_types_their_table_lists() {
    // Each probe: a probe of `CORE_SHAPES`, a type, and whether the table makes the type a member.
    let mut probes: Vec<(&str, &str, bool)> = Vec::new();
    for (integer, signed) in CORE_INTEGERS {
        let four_bytes = integer == "u32" || integer == "s32";
        let shapes = [
            ("addable", true),
            ("numeric", true),
            ("integer", true),
            ("ordered", true),
            ("signed", signed),
            ("unsigned", !signed),
            ("float", false),
            ("four_bytes", four_bytes),
        ];
        probes.extend(shapes.map(|(probe, meets)| (probe, integer, meets)));
    }
    for float in ["f32", "f64"] {
        let shapes = [
            ("addable", true),
            ("numeric", true),
            ("float", true),
            ("integer", false),
            ("signed", false),
            ("unsigned", false),
            ("four_bytes", float == "f32"),
        ];
        probes.extend(shapes.map(|(probe, meets)| (probe, float, meets)));
    }
    probes.extend([("addable", "b8", false), ("numeric", "b8", false), ("integer", "b8", false)]);
    probes.extend([("addable", "u32x4", true), ("four_bytes", "u32x4", false)]);
    probes.extend([("enumeration", "Suit", true), ("structure", "Suit", false)]);
    probes.extend([("structure", "Cell", true), ("enumeration", "Cell", false), ("four_bytes", "Cell", false)]);

    let mut program = r"scope main;

const Suit := enum u8 {
    hearts;
    spades;
};

const Cell := struct {
    row: u8;
};
"
    .to_owned();
    for (probe, shape) in CORE_SHAPES {
        program.push_str(&format!(
            "\nconst {probe}_probe := fn(T: type) -> u32\nrequires T: {shape}\n{{\n    return 0;\n}};\n"
        ));
    }
    program.push_str("\nconst lane_of := fn(V: type) -> type\nrequires V: Vector\n{\n    return V.Lane;\n};\n");
    program.push_str("\nconst main := fn() {\n");
    let mut expected = Vec::new();
    for (index, (probe, type_name, meets)) in probes.iter().enumerate() {
        let line = format!("    let probe{index} := {probe}_probe({type_name});\n");
        program.push_str(&line);
        if !meets {
            expected.push(line);
        }
    }
    for (integer, _) in CORE_INTEGERS {
        program.push_str(&format!(
            "    let low_{integer}: {integer} = 1;\n    let high_{integer}: {integer} = 2;\n    let order_{integer}: Order = \
             {integer}.compare(&low_{integer}, &high_{integer});\n"
        ));
    }
    program.push_str("    let lane: lane_of(u32x4) = 7;\n    let lane_word: u32 = lane;\n");
    let scalar_lane = "    let scalar_lane: lane_of(u32) = 7;\n";
    program.push_str(scalar_lane);
    expected.push(scalar_lane.to_owned());
    program.push_str("};\n");
    let expected: Vec<u64> = expected.iter().map(|line| shape_line(&program, line.trim())).collect();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "every integer is `Integer`, `Numeric`, `Addable` and `Ordered` through the `compare` `std` attaches, only the \
         signed ones `Signed` and the unsigned `Unsigned`; a float is `Float` and `Numeric` but no `Integer`; `b8` is \
         not `Numeric`; a vector is `Addable` and `Vector` with its `Lane`; an enum is `Enumeration` and a struct \
         `Structure`; `Sized(4)` holds for 4 bytes only: {diagnostics:?}"
    );
}

/// The scope declaring the shape `Labelled` and its probe, for
/// `r223_type_meets_a_shape_only_through_attachments_in_a_scope_that_counts`.
const SHAPE_LABELLED_PATH: &str = "/project/shapes.nl";
const SHAPE_LABELLED: &str = r"scope shapes;

pub const Labelled := struct {};
pub const Labelled.label: fn(item: *Self) -> String;

pub const labelled_probe := fn(T: type) -> u32
requires T: Labelled
{
    return 0;
};
";

/// The scope declaring `Card` with a `pub` `label`, `Badge` with a non-`pub` one and `Token` with none.
const SHAPE_CARDS_PATH: &str = "/project/library.nl";
const SHAPE_CARDS: &str = r#"scope library;

const shapes := scope "shapes";

pub const Card := struct {
    number: u32;
};
pub const Card.label := fn(card: *Card) -> String {
    return "card";
};

pub const Badge := struct {
    number: u32;
};
const Badge.label := fn(badge: *Badge) -> String {
    return "badge";
};

pub const Token := struct {
    number: u32;
};

pub const BADGE_LABELLED := shapes.labelled_probe(Badge);
"#;

#[test]
fn r223_type_meets_a_shape_only_through_attachments_in_a_scope_that_counts() {
    let program = r#"scope main;

const shapes := scope "shapes";
const library := scope "library";

const library.Token.label := fn(token: *library.Token) -> String {
    return "token";
};

const main := fn() {
    let token: library.Token = .{ number = 1 };
    let served := token.label();
    let card_labelled := shapes.labelled_probe(library.Card);
    let badge_labelled := shapes.labelled_probe(library.Badge);
    let token_labelled := shapes.labelled_probe(library.Token);
};
"#;
    let expected = vec![
        shape_line(program, "shapes.labelled_probe(library.Badge)"),
        shape_line(program, "shapes.labelled_probe(library.Token)"),
    ];
    let files = [(SHAPE_LABELLED_PATH, SHAPE_LABELLED), (SHAPE_CARDS_PATH, SHAPE_CARDS)];
    let (code, lines, diagnostics) = shape_check_files(&files, program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a `pub` attachment of the declaring scope counts everywhere, a non-`pub` one only where it is seen, and a \
         foreign one serves the call but never makes `Token` meet `Labelled`: {diagnostics:?}"
    );
}

/// A program comparing two `Point`s with `<`, `<=` and `>`, beside `count` shapes that each require `compare` and
/// default a name of their own, so `Point` meets every one of them.
fn shape_unrelated_program(count: u32) -> String {
    let mut program = r"scope main;

const Point := struct {
    x: s32;
    y: s32;
};
const Point.compare := Ordered.lexicographic(Point);
"
    .to_owned();
    for index in 0..count {
        program.push_str(&format!(
            r"
const Extra{index} := struct {{}};
const Extra{index}.compare: fn(left: *Self, right: *Self) -> Order;
const Extra{index}.extra{index} := fn(item: *Self) -> u32 {{
    return {index};
}};
"
        ));
    }
    program.push_str(
        r"
const main := fn() {
    let first: Point = .{ x = 1, y = 2 };
    let second: Point = .{ x = 1, y = 3 };
    let less := first < second;
    let at_most := first <= second;
    let greater := first > second;
};
",
    );
    program
}

#[test]
fn r223_operator_on_concrete_type_never_iterates_every_shape() {
    let (code, diagnostics, one) = shape_membership_queries(&shape_unrelated_program(1));
    assert_eq!((code, diagnostics), (0, 0), "`Ordered`'s defaults give `Point` its comparisons");
    assert!(one > 0, "resolving `<` through a default asks the membership query: {one} executions");
    let (code, diagnostics, many) = shape_membership_queries(&shape_unrelated_program(64));
    assert_eq!((code, diagnostics), (0, 0), "64 more shapes `Point` meets change nothing");
    assert_eq!(many, one, "the index from `(_ < _)` to the shapes defaulting it leaves the other shapes unasked");
}

#[test]
fn r223_dollar_requirement_met_by_overloads_together_per_residual() {
    let program = r"scope main;

const Recovering := struct {};
const Recovering.from_residual: fn(residual: $R) -> Self;
const Recovering.made: fn(item: u32) -> Self;

const unwrapped := fn(T: type, value: ?u32) -> T
requires T: Recovering
{
    let item := value?;
    return T.made(item);
};

const resolved := fn(T: type, value: Result(u32, union { broken; })) -> T
requires T: Recovering
{
    let item := value!;
    return T.made(item);
};

const Outcome := struct {
    item: u32;
};
const Outcome.from_residual := fn(residual: void) -> Outcome {
    return .{ item = 0 };
};
const Outcome.from_residual := fn(residual: union { broken; }) -> Outcome {
    return .{ item = 1 };
};
const Outcome.made := fn(item: u32) -> Outcome {
    return .{ item = item };
};

const Partial := struct {
    item: u32;
};
const Partial.from_residual := fn(residual: union { broken; }) -> Partial {
    return .{ item = 1 };
};
const Partial.made := fn(item: u32) -> Partial {
    return .{ item = item };
};

const main := fn() {
    let missing: ?u32 = .none;
    let failed: Result(u32, union { broken; }) = .error(.broken);
    let whole := unwrapped(Outcome, missing);
    let whole_resolved := resolved(Outcome, failed);
    let partial_resolved := resolved(Partial, failed);
    let partial := unwrapped(Partial, missing);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "unwrapped(Partial, missing)")]),
        "both overloads together meet the `$R` requirement; the `void` residual `Partial` lacks is one error at the \
         call binding it, never at the generic body's `?`: {diagnostics:?}"
    );
    let text = diagnostics[0].to_string();
    assert!(
        text.contains("from_residual") && text.contains("Partial"),
        "the error names the residual's overload: {text}"
    );
}

#[test]
fn r223_check_lists_types_meeting_two_shapes_defaulting_one_name() {
    let program = r#"scope main;

const Loud := struct {};
const Loud.size: fn(item: *Self) -> u32;
const Loud.label := fn(item: *Self) -> String {
    return "loud";
};

const Quiet := struct {};
const Quiet.size: fn(item: *Self) -> u32;
const Quiet.label := fn(item: *Self) -> String {
    return "quiet";
};

const Bell := struct {
    mass: u32;
};
const Bell.size := fn(bell: *Bell) -> u32 {
    return bell.mass;
};

const Drum := struct {
    skin: u32;
};
"#;
    let (code, events) = shape_check_events(program);
    assert_eq!(code, 0, "meeting two shapes that default one name is no error: {events:?}");
    let listing = events.iter().map(serde_json::Value::to_string).find(|event| {
        ["Bell", "label", "Loud", "Quiet"].iter().all(|name| event.contains(name)) && !event.contains("Drum")
    });
    assert!(listing.is_some(), "`nya check` lists `Bell` with the name and both shapes defaulting it: {events:?}");
}

#[test]
fn r223_bodiless_attachment_without_self_is_a_forward_declaration() {
    let program = r#"scope main;

const Versioned.revision: fn() -> u32;

const Versioned := struct {};
const Versioned.label: fn(item: *Self) -> String;

const labelled := fn(item: *$T) -> String
requires T: Versioned
{
    return item.label();
};

const Plaque := struct {
    text: String;
};
const Plaque.label := fn(plaque: *Plaque) -> String {
    return plaque.text;
};

const Versioned.revision := fn() -> u32 {
    return 2;
};

const main := fn() {
    let plaque: Plaque = .{ text = "brass" };
    let label := labelled(&plaque);
};
"#;
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "`revision` mentions no `Self`, so it is no requirement and `Plaque` meets `Versioned` with `label` alone: \
         {diagnostics:?}"
    );
    let undefined = program.replace("const Versioned.revision := fn() -> u32 {\n    return 2;\n};\n\n", "");
    let (code, lines, diagnostics) = shape_check(&undefined);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&undefined, "const Versioned.revision: fn() -> u32;")]),
        "a forward declaration without its definition is one error naming it: {diagnostics:?}"
    );
    assert!(diagnostics[0].to_string().contains("revision"), "the error names `revision`: {diagnostics:?}");
}

#[test]
fn r223_struct_holding_a_requirement_is_never_a_value() {
    let program = r#"scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Named := struct {
    name: String;
};
const Named.label: fn(item: *Self) -> String;

const Empty := struct {};

const main := fn() {
    let empty: Empty = .{};
    let weighted: Weighted = .{};
    let named: Named = .{ name = "ada" };
};
"#;
    let expected = vec![shape_line(program, "let weighted: Weighted"), shape_line(program, "let named: Named")];
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a struct with no requirement is a value, one holding a requirement is a shape and none: {diagnostics:?}"
    );
}

/// A scope declaring the shape `Named`, which `r223_only_declaring_scope_gives_requirements_and_defaults` imports.
const SHAPE_TRAITS_PATH: &str = "/project/traits.nl";
const SHAPE_TRAITS: &str = r"scope traits;

pub const Named := struct {
    name: String;
};
pub const Named.label: fn(item: *Self) -> String;
";

#[test]
fn r223_only_declaring_scope_gives_requirements_and_defaults() {
    let program = r#"scope main;

const traits := scope "traits";

const traits.Named.badge: fn(item: *Self) -> u32;
const traits.Named.shout := fn(item: *Self) -> String {
    return item.label();
};

const Player := struct {
    name: String;
};
const Player.label := fn(player: *Player) -> String {
    return player.name;
};

const main := fn() {
    let player: Player = .{ name = "ada" };
    let shouted := player.shout();
};
"#;
    let expected = vec![shape_line(program, "const traits.Named.badge"), shape_line(program, "player.shout()")];
    let (code, lines, diagnostics) = shape_check_files(&[(SHAPE_TRAITS_PATH, SHAPE_TRAITS)], program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "another scope gives `Named` neither a requirement, an error at the bodiless attachment, nor a default, so \
         `Player`'s use of `shout` errs: {diagnostics:?}"
    );
}

/// A scope declaring `Badge` and the shape `Titled`, which defaults `title`, for
/// `r223_subject_scope_shapes_tried_before_caller_shapes`.
const SHAPE_LIBRARY: &str = r#"scope library;

pub const Badge := struct {
    number: u32;
};
pub const Badge.number_of := fn(badge: *Badge) -> u32 {
    return badge.number;
};

pub const Titled := struct {};
pub const Titled.number_of: fn(item: *Self) -> u32;
pub const Titled.title := fn(item: *Self) -> String {
    return "library";
};
"#;

#[test]
fn r223_subject_scope_shapes_tried_before_caller_shapes() {
    let program = r#"scope main;

const io := scope "std/io";
const library := scope "library";

const Captioned := struct {};
const Captioned.number_of: fn(item: *Self) -> u32;
const Captioned.title := fn(item: *Self) -> String {
    return "program";
};

const titled := fn(item: *$T) -> String
requires T: library.Titled and T: Captioned
{
    return item.title();
};

const main := fn() {
    let badge: library.Badge = .{ number = 7 };
    io.println(titled(&badge));
};
"#;
    assert_eq!(
        shape_run_files("r223_subject_scope", &[("library.nl", SHAPE_LIBRARY)], program),
        (0, "library\n".to_owned()),
        "the default of the shape in `Badge`'s declaring scope is tried before the caller's, so no two defaults meet"
    );
}

#[test]
fn r223_constructor_associated_constant_names_its_parameters() {
    let program = r"scope main;

const Container := struct {};
const Container.Item: type;
const Container.first: fn(container: *Self) -> Self.Item;

const first_of := fn(container: *$T) -> T.Item
requires T: Container
{
    return container.first();
};

const Mapped := struct(A: type, B: type) {
    source: A;
    target: B;
};
const Mapped.Item := B;
const Mapped.first := fn(mapped: *Mapped($S, $U)) -> U {
    return mapped.target;
};

const Swapped := struct(A: type, B: type) {
    source: A;
    target: B;
};
const Swapped.Item := A;
const Swapped.first := fn(swapped: *Swapped($S, $U)) -> U {
    return swapped.target;
};

const main := fn() {
    let mapped: Mapped(u8, u32) = .{ source = 1, target = 2 };
    let swapped: Swapped(u8, u32) = .{ source = 1, target = 2 };
    let target: u32 = first_of(&mapped);
    let wrong := first_of(&swapped);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "first_of(&swapped)")]),
        "`Mapped.Item := B` names the constructor's `B`, so `Mapped(u8, u32)` meets `Container` with `Item` `u32` and \
         `Swapped(u8, u32)`, whose `Item` is `u8`, misses: {diagnostics:?}"
    );
}

/// A constructor shape and two members: `Box(_)`, and `Tagged(_, E)` with `E` fixed.
const CONSTRUCTOR_SHAPE: &str = r"scope main;

const Mappable := struct {};
const Mappable.map: fn(value: Self($A), $transform: fn(item: A) -> $B) -> Self(B);

const incremented := fn(value: $M(u32)) -> M(u32)
requires M: Mappable
{
    return value.map(fn(item) item + 1);
};

const Box := struct(T: type) {
    item: T;
};
const Box.map := fn(value: Box($A), $transform: fn(item: A) -> $B) -> Box(B) {
    return .{ item = transform(value.item) };
};

const Tagged := struct(T: type, E: type) {
    item: T;
    tag: E;
};
const Tagged.map := fn(value: Tagged($A, $E), $transform: fn(item: A) -> $B) -> Tagged(B, E) {
    return .{ item = transform(value.item), tag = value.tag };
};
";

#[test]
fn r373_constructor_shape_met_by_attachments_and_called_as_method() {
    let program = [
        CONSTRUCTOR_SHAPE,
        "\nconst io := scope \"std/io\";\n",
        SHAPE_VERDICT,
        r"
const Crate := struct(T: type) {
    item: T;
};
const Crate.map := fn(value: Crate($A), transform: fn(item: A) -> $B) -> Crate(B) {
    return .{ item = transform(value.item) };
};

const main := fn() {
    let boxed: Box(u32) = .{ item = 41 };
    let tagged: Tagged(u32, u8) = .{ item = 6, tag = 9 };
    let crated: Crate(u32) = .{ item = 9 };
    let boxed_next := incremented(boxed);
    let tagged_next := incremented(tagged);
    let crated_next := incremented(crated);
    let doubled := boxed.map(fn(item) item * 2);
    io.println(verdict(boxed_next.item == 42));
    io.println(verdict(tagged_next.item == 7 and tagged_next.tag == 9));
    io.println(verdict(crated_next.item == 10));
    io.println(verdict(doubled.item == 82));
};
",
    ]
    .concat();
    assert_eq!(
        shape_run("r373_constructor", &program),
        (0, "equal\nequal\nequal\nequal\n".to_owned()),
        "`Box(_)`, `Tagged(_, u8)` and `Crate(_)`, whose `transform` is plain where `Mappable`'s is `$`, meet \
         `Mappable` through their attachments, called as methods"
    );
}

#[test]
fn r373_constructor_missing_a_shape_is_reported_with_the_attachment_to_write() {
    let program = [
        CONSTRUCTOR_SHAPE,
        r"
const Parser := struct(T: type) {
    item: T;
};

const main := fn() {
    let parsed: Parser(u32) = .{ item = 1 };
    let parsed_next := incremented(parsed);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&program, "incremented(parsed)")]),
        "a constructor without `map` misses `Mappable` at the use: {diagnostics:?}"
    );
    let text = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(
        text.contains("`Parser(_)` does not meet `Mappable`: missing")
            && text.contains("`const Parser.map := fn(value: Parser($A), $transform: fn(item: A) -> $B) -> Parser(B)`"),
        "the error states the attachment to write: {text}"
    );
}

#[test]
fn r373_member_bindings_match_the_requirement_one_way() {
    let program = [
        CONSTRUCTOR_SHAPE,
        r"
const Pinned := struct(T: type) {
    item: T;
};
const Pinned.map := fn(value: Pinned(u32), $transform: fn(item: u32) -> $B) -> Pinned(B) {
    return .{ item = transform(value.item) };
};

const Stuck := struct(T: type) {
    item: T;
};
const Stuck.map := fn(value: Stuck($A), $transform: fn(item: A) -> $B) -> Stuck(u32) {
    return .{ item = 0 };
};

const main := fn() {
    let pinned: Pinned(u32) = .{ item = 1 };
    let stuck: Stuck(u32) = .{ item = 1 };
    let pinned_next := incremented(pinned);
    let stuck_next := incremented(stuck);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&program, "incremented(pinned)"), shape_line(&program, "incremented(stuck)")]),
        "a `map` fixing the requirement's `$A` to `u32`, or its result to `Stuck(u32)`, is less general than \
         `Mappable.map` and misses it, though both unify with it at `u32`: {diagnostics:?}"
    );
    for diagnostic in &diagnostics {
        let text = diagnostic["message"].as_str().unwrap_or_default();
        assert!(text.contains("does not meet `Mappable`"), "each error is the missed shape: {text}");
    }
}

#[test]
fn r373_constructor_generic_body_checked_once_at_its_definition() {
    let program = [
        CONSTRUCTOR_SHAPE,
        r"
const Box.bind := fn(value: Box($A), $next: fn(item: A) -> Box($B)) -> Box(B) {
    return next(value.item);
};

const bound := fn(value: $M(u32)) -> M(u32)
requires M: Mappable
{
    return value.bind(fn(item) value);
};

const main := fn() {
    let boxed: Box(u32) = .{ item = 1 };
    let boxed_next := bound(boxed);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&program, "return value.bind(")]),
        "`bind` is no name `Mappable` requires, so the body errs once at its definition, though the one instance, \
         `Box`, attaches a `bind` it would check against, and the call does not err: {diagnostics:?}"
    );
}

#[test]
fn r373_generic_function_passes_only_to_a_dollar_parameter() {
    let program = r"scope main;

const identity := fn(item: $T) -> T {
    return item;
};

const apply_known := fn($step: fn(item: u32) -> u32, item: u32) -> u32 {
    return step(item);
};

const apply_later := fn(step: fn(item: u32) -> u32, item: u32) -> u32 {
    return step(item);
};

const main := fn() {
    let known := apply_known(identity, 3);
    let later := apply_later(identity, 3);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "apply_later(identity")]),
        "a generic function is instantiated per use for a `$` parameter and is never a run time value: {diagnostics:?}"
    );
}

#[test]
fn r373_dollar_constructor_binds_a_constructor_never_a_function_returning_a_type() {
    let program = r"scope main;

const Box := struct(T: type) {
    item: T;
};

const Doubled := fn(T: type) -> type {
    return Box(Box(T));
};

const holding := fn(value: $M($A), inner: A) -> u32 {
    return 0;
};

const main := fn() {
    let nested: Doubled(u32) = .{ item = .{ item = 2 } };
    let inner: Box(u32) = .{ item = 2 };
    let count: u32 = 2;
    let outer := holding(nested, inner);
    let wrong := holding(nested, count);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "holding(nested, count)")]),
        "`$M($A)` over a `Doubled(u32)` binds the constructor `Box` and `A` to `Box(u32)`, never `Doubled` and `u32`: \
         {diagnostics:?}"
    );
    let text = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(text.contains("Box(u32)"), "the error names the `A` that `Box` binds: {text}");
}

#[test]
fn r373_dollar_member_parameter_meets_only_in_compile_time_code() {
    let program = r"scope main;

const Applying := struct {};
const Applying.apply: fn(value: Self($A), step: fn(item: A) -> A) -> Self(A);

const stepped := fn(value: $M(u32), step: fn(item: u32) -> u32) -> M(u32)
requires M: Applying
{
    return value.apply(step);
};

const Cell := struct(T: type) {
    item: T;
};
const Cell.apply := fn(value: Cell($A), $step: fn(item: A) -> A) -> Cell(A) {
    return .{ item = step(value.item) };
};

const main := fn() {
    let cell: Cell(u32) = .{ item = 1 };
    let next := stepped(cell, fn(item) item + 1);
};
";
    // The body of `stepped` is checked once at its definition against `Applying`, R-084, where `step` is plain; only
    // the run time call that binds `M` to `Cell` uses `Cell.apply` through the shape, so the error stands at that call,
    // PROJECT_SPEC, Decisions, 2026-12-22.
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "stepped(cell,")]),
        "a run time use through the shape is one error at the use: {diagnostics:?}"
    );
    let text = diagnostics[0].to_string();
    assert!(text.contains("`step`"), "the error names the `$` parameter: {text}");
    let known = program.replace(
        r"const main := fn() {
    let cell: Cell(u32) = .{ item = 1 };
    let next := stepped(cell, fn(item) item + 1);
};
",
        "const NEXT := stepped(Cell(u32).{ item = 1 }, fn(item) item + 1);\n",
    );
    let (code, lines, diagnostics) = shape_check(&known);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "in compile time code, every argument known, the member meets: {diagnostics:?}"
    );
}

/// What every membership program adds to `CONSTRUCTOR_SHAPE`: a generic over any `$M($A)`, a function returning a
/// type, and a probe that asks whether a constructor meets `Mappable`.
const CONSTRUCTOR_MEMBERSHIP: &str = r"
const kept := fn(value: $M($A)) -> M(A)
requires M: Mappable
{
    return value.map(fn(item) item);
};

const Lift := fn(M: fn(T: type) -> type, A: type) -> type {
    return M(A);
};

const mappable_probe := fn(M: fn(T: type) -> type) -> u32
requires M: Mappable
{
    return 0;
};
";

/// One entry of a membership program: a function passing a value of a type to `kept`, or a probe of a constructor.
enum MembershipUse {
    Kept(&'static str),
    Probe(&'static str),
}

/// `CONSTRUCTOR_SHAPE` and `CONSTRUCTOR_MEMBERSHIP` with one declaration per entry of `uses`.
fn constructor_membership_program(uses: &[MembershipUse]) -> String {
    let mut program = [CONSTRUCTOR_SHAPE, CONSTRUCTOR_MEMBERSHIP].concat();
    for (index, used) in uses.iter().enumerate() {
        let declaration = match used {
            MembershipUse::Kept(applied) => {
                format!("\nconst step{index} := fn(value: {applied}) -> {applied} {{\n    return kept(value);\n}};\n")
            }
            MembershipUse::Probe(constructor) => format!("\nconst PROBE{index} := mappable_probe({constructor});\n"),
        };
        program.push_str(&declaration);
    }
    program
}

#[test]
fn r373_membership_memoized_per_constructor_and_fixed_arguments() {
    use MembershipUse::{Kept, Probe};
    let executions = |uses: &[MembershipUse], what: &str| {
        let (code, diagnostics, executions) = shape_membership_queries(&constructor_membership_program(uses));
        assert_eq!((code, diagnostics), (0, 0), "{what} checks");
        executions
    };
    let one = executions(&[Kept("Tagged(u32, u8)")], "`Tagged(_, u8)` meeting `Mappable`");
    assert!(one > 0, "the call asks the membership query: {one} executions");
    let same = executions(&[Kept("Tagged(u32, u8)"), Kept("Tagged(u32, u8)")], "two uses of `Tagged(u32, u8)`");
    assert_eq!(same, one, "a second use of the same type is a memo hit");
    let applied = executions(&[Kept("Tagged(u32, u8)"), Kept("Tagged(u64, u8)")], "`Tagged(u64, u8)` beside it");
    assert_eq!(applied, one, "the key is the constructor and its fixed arguments, never the applied type");
    let two = executions(&[Kept("Tagged(u32, u8)"), Kept("Tagged(u32, u16)")], "`Tagged(_, u16)` beside it");
    assert_eq!(two, one + 1, "`Tagged(_, u8)` and `Tagged(_, u16)` are two keys");
    let boxed = executions(&[Kept("Box(u32)")], "`Box(_)` meeting `Mappable`");
    let lifted = executions(&[Kept("Box(u32)"), Probe("Lift(Box, _)")], "`Lift(Box, _)` beside it");
    assert_eq!(lifted, boxed, "`Lift(Box, _)` is `Box`'s key, since what `Lift` returns has `meta.generic` `Box`");
}

#[test]
fn r237_equatable_and_hashable_induced_over_products_sums_and_enums() {
    let program = [
        r#"scope main;

const io := scope "std/io";
const hash := scope "std/hash";

const Cell := struct {
    row: u8;
    column: u32;
    open: b8;
};

const Suit := enum u8 {
    hearts;
    spades;
};

const Move := union {
    stay;
    step: Cell;
    jump: u32;
};
"#,
        SHAPE_VERDICT,
        r"
const main := fn() {
    let first: Cell = .{ row = 1, column = 2, open = true };
    let twin: Cell = .{ row = 1, column = 2, open = true };
    let other: Cell = .{ row = 1, column = 3, open = true };
    io.println(verdict(first == twin));
    io.println(verdict(first == other));
    io.println(verdict(hash.of(first) == hash.of(twin)));
    let pair: (u8, Suit) = (1, .hearts);
    let pair_twin: (u8, Suit) = (1, .hearts);
    let pair_other: (u8, Suit) = (1, .spades);
    io.println(verdict(pair == pair_twin));
    io.println(verdict(pair == pair_other));
    io.println(verdict(hash.of(pair) == hash.of(pair_twin)));
    let digits: u8[3] = .{ 1, 2, 3 };
    let digits_twin: u8[3] = .{ 1, 2, 3 };
    let digits_other: u8[3] = .{ 1, 2, 4 };
    io.println(verdict(digits == digits_twin));
    io.println(verdict(digits == digits_other));
    io.println(verdict(hash.of(digits) == hash.of(digits_twin)));
    let stepped: Move = .step(first);
    let stepped_twin: Move = .step(twin);
    let stepped_other: Move = .step(other);
    let jumped: Move = .jump(2);
    let stayed: Move = .stay;
    io.println(verdict(stepped == stepped_twin));
    io.println(verdict(stepped == stepped_other));
    io.println(verdict(stepped == jumped));
    io.println(verdict(stayed == Move.stay));
    io.println(verdict(hash.of(stepped) == hash.of(stepped_twin)));
    io.println(verdict(Suit.spades == Suit.spades));
    io.println(verdict(Suit.spades == Suit.hearts));
};
",
    ]
    .concat();
    let expected = [
        "equal", "apart", "equal", // a struct, part by part
        "equal", "apart", "equal", // a tuple with an enum part
        "equal", "apart", "equal", // an array
        "equal", "apart", "apart", "equal", "equal", // a union: the same variant with equal payloads
        "equal", "apart", // an enum, by value
    ];
    let expected: String = expected.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(
        shape_run("r237_induced", &program),
        (0, expected),
        "`==` and `hash` are induced over a struct, a tuple, an array, a union and an enum"
    );
}

/// A program's own shape with an attached `induced` summing its parts' weights, over the leaf `u64`.
const WEIGHED_SHAPE: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Weighed := struct {};
const Weighed.weight: fn(value: *Self) -> u64;
const Weighed.induced := fn(value: *$T) -> u64 {
    let mut total: u64 = 0;
    unroll for field in meta.fields(T) {
        let part := meta.field_get(*value, field);
        total += part.weight();
    }
    return total;
};
const u64.weight := fn(value: *u64) -> u64 {
    return *value;
};

const total_weight := fn(value: *$T) -> u64
requires T: Weighed
{
    return value.weight();
};

const Crate := struct {
    count: u64;
    extra: u64;
};

const Shelf := struct {
    crate: Crate;
    spare: u64;
};

const Sealed := struct {
    count: u64;
    extra: u64;
};
const Sealed.weight := fn(value: *Sealed) -> u64 {
    return 100;
};

const Labelled := struct {
    count: u64;
    label: String;
};
"#;

#[test]
fn r237_program_shape_induced_over_parts() {
    let program = [
        WEIGHED_SHAPE,
        r#"
const main := fn() {
    let crate: Crate = .{ count = 3, extra = 4 };
    let shelf: Shelf = .{ crate = crate, spare = 5 };
    let pair: (u64, Crate) = (1, crate);
    let sealed: Sealed = .{ count = 3, extra = 4 };
    io.println(f"{total_weight(&crate)}");
    io.println(f"{total_weight(&shelf)}");
    io.println(f"{total_weight(&pair)}");
    io.println(f"{total_weight(&sealed)}");
    io.println(f"{crate.weight()}");
};
"#,
    ]
    .concat();
    assert_eq!(
        shape_run("r237_program_shape", &program),
        (0, "7\n12\n8\n100\n7\n".to_owned()),
        "`Weighed.induced` supplies `weight` to a struct, a struct of an induced struct and a tuple whose parts are all \
         members, and `Sealed`, whose scope attaches its own, keeps it"
    );
    let non_member = [
        WEIGHED_SHAPE,
        r#"
const main := fn() {
    let crate: Crate = .{ count = 3, extra = 4 };
    let labelled: Labelled = .{ count = 3, label = "box" };
    let counted := total_weight(&crate);
    let unweighed := total_weight(&labelled);
};
"#,
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&non_member);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&non_member, "total_weight(&labelled)")]),
        "a struct with a `String` part, which meets no `Weighed`, is not induced one: {diagnostics:?}"
    );
}

#[test]
fn r237_induced_shapes_leave_float_pointer_and_marked_types() {
    let program = [
        "scope main;\n\nconst hash := scope \"std/hash\";\n",
        SHAPE_PROBES,
        r"
const Flagged := struct {
    count: u32;
    flag: b8;
};

const Measured := struct {
    count: u32;
    length: f32;
};

const Linked := struct {
    count: u32;
    next: *Linked;
};

@not(Equatable)
const Opaque := struct {
    count: u32;
};

const Keyed := struct {
    count: u32;
    ignored: u32;
};
const Keyed.(_ == _) := fn(left: *Keyed, right: *Keyed) -> b8 {
    return left.count == right.count;
};
const Keyed.hash := fn(value: *Keyed, hasher: *mut hash.Hasher) {
    value.count.hash(hasher);
};

@not(Hashable)
const Unkeyed := struct {
    count: u32;
    ignored: u32;
};
const Unkeyed.(_ == _) := fn(left: *Unkeyed, right: *Unkeyed) -> b8 {
    return left.count == right.count;
};

const Loose := struct {
    count: u32;
    ignored: u32;
};
const Loose.(_ == _) := fn(left: *Loose, right: *Loose) -> b8 {
    return left.count == right.count;
};

const Ranked := struct {
    count: u32;
};
const Ranked.compare := Ordered.lexicographic(Ranked);

const measured_same := fn(left: Measured, right: Measured) -> b8 {
    return left == right;
};

const main := fn() {
    let flagged_equatable := equatable_probe(Flagged);
    let flagged_hashable := hashable_probe(Flagged);
    let flagged_ordered := ordered_probe(Flagged);
    let measured_equatable := equatable_probe(Measured);
    let measured_hashable := hashable_probe(Measured);
    let linked_equatable := equatable_probe(Linked);
    let linked_hashable := hashable_probe(Linked);
    let opaque_equatable := equatable_probe(Opaque);
    let keyed_equatable := equatable_probe(Keyed);
    let keyed_hashable := hashable_probe(Keyed);
    let unkeyed_equatable := equatable_probe(Unkeyed);
    let unkeyed_hashable := hashable_probe(Unkeyed);
    let loose_equatable := equatable_probe(Loose);
    let loose_hashable := hashable_probe(Loose);
    let ranked_ordered := ordered_probe(Ranked);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&program, "const Loose.(_ == _)"),
        shape_line(&program, "return left == right;"),
        shape_line(&program, "ordered_probe(Flagged)"),
        shape_line(&program, "equatable_probe(Measured)"),
        shape_line(&program, "hashable_probe(Measured)"),
        shape_line(&program, "equatable_probe(Linked)"),
        shape_line(&program, "hashable_probe(Linked)"),
        shape_line(&program, "equatable_probe(Opaque)"),
        shape_line(&program, "hashable_probe(Unkeyed)"),
        shape_line(&program, "hashable_probe(Loose)"),
    ];
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "`Ordered` is never induced; a float or pointer part and `@not` leave the induced shapes; an own `==` with \
         its own `hash` stays hashable, and one with neither a `hash` nor `@not(Hashable)` errs at the `==` and is \
         not hashable: {diagnostics:?}"
    );
}

#[test]
fn r237_induced_hash_walks_parts_never_padding_or_packed_bits() {
    let program = [
        r#"scope main;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const hash := scope "std/hash";
const meta := scope "std/meta";

const Switches := struct {
    first: b1;
    second: b1;
    third: b1;
};

const Padded := struct {
    small: u8;
    large: u64;
};

const SWITCHES_HASH := hash.of(Switches.{ first = true, second = false, third = true });
const PADDED_HASH := hash.of(Padded.{ small = 1, large = 2 });
"#,
        SHAPE_VERDICT,
        r"
const main := fn() -> Result(void, error.Error) {
    let mut switches: Switches = .{ first = false, second = true, third = false };
    switches.first = true;
    switches.second = false;
    switches.third = true;
    io.println(verdict(hash.of(switches) == SWITCHES_HASH));
    let mut padded: Padded = meta.zero(Padded);
    padded.small = 1;
    padded.large = 2;
    io.println(verdict(hash.of(padded) == PADDED_HASH));
    let built: Padded = .{ small = 1, large = 2 };
    io.println(verdict(hash.of(built) == hash.of(padded)));
    let narrow: Switches = .{ first = true, second = false, third = false };
    io.println(verdict(hash.of(narrow) == SWITCHES_HASH));
    let mut memory := arena.Arena.create(.{ capacity_bytes = 4096 })!;
    defer memory.destroy();
    let dirty_padded := memory.push_uninitialized(Padded, 1)!;
    dirty_padded[0].small = 1;
    dirty_padded[0].large = 2;
    io.println(verdict(hash.of(dirty_padded[0]) == hash.of(padded)));
    let dirty_switches := memory.push_uninitialized(Switches, 1)!;
    dirty_switches[0].first = true;
    dirty_switches[0].second = false;
    dirty_switches[0].third = true;
    io.println(verdict(hash.of(dirty_switches[0]) == hash.of(switches)));
};
",
    ]
    .concat();
    // In a `debug` build an uninitialized push holds `0xaa` in every byte until written, R-328: after the fields are
    // set, `dirty_padded`'s seven padding bytes stay `0xaa` and so do the five unused bits of `dirty_switches`' `u8`
    // word, bits 3, 5 and 7 set, R-330, where `meta.zero`, a literal and a constant leave both zero. A hash over the
    // bytes prints `apart` on the last two lines; one walking the parts prints `equal`.
    assert_eq!(
        shape_run_mode("r237_hash_parts", "debug", &program),
        (0, "equal\nequal\nequal\napart\nequal\nequal\n".to_owned()),
        "equal values hash equal however their padding and packed words were filled, and each `b1` reaches the hash"
    );
}

#[test]
fn r237_formattable_and_defaultable_induced_print_the_debug_form_and_the_declared_default() {
    let program = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Cell := struct {
    row: u8;
    open: b8;
};

const Settings := struct {
    volume: u8 = 3;
    muted: b8 = false;
};

const shown := fn(value: $T) -> String
requires T: Formattable
{
    return f"{value}";
};

const filled := fn(T: type) -> T
requires T: Defaultable
{
    return meta.default(T);
};

const main := fn() {
    let cell: Cell = .{ row = 1, open = true };
    io.println(shown(cell));
    let settings := filled(Settings);
    io.println(f"{settings.volume} {settings.muted}");
    let absent := filled(?u32);
    io.println(f"{absent is .none}");
};
"#;
    assert_eq!(
        shape_run("r237_formattable_defaultable", program),
        (0, "Cell.{ row = 1, open = true }\n3 false\ntrue\n".to_owned()),
        "induced `Formattable` prints the debug form, induced `Defaultable` gives the field defaults and `.none`"
    );
}

#[test]
fn r237_plain_propagating_and_defaultable_induced_over_parts() {
    let program = r#"scope main;

const error := scope "std/error";

const plain_probe := fn(T: type) -> u32
requires T: Plain
{
    return 0;
};

const propagating_probe := fn(E: type) -> u32
requires E: error.Propagating
{
    return 0;
};

const defaultable_probe := fn(T: type) -> u32
requires T: Defaultable
{
    return 0;
};

@c_layout
const Version := struct {
    major: u16;
    minor: u16;
};

@c_layout
const Gapped := struct {
    small: u8;
    large: u32;
};

const Flags := struct {
    count: u32;
    flag: b8;
};

const Linked := struct {
    count: u32;
    next: *Linked;
};

const Fault := union {
    broken;
    code: u32;
};

const Settings := struct {
    volume: u8 = 3;
    muted: b8 = false;
};

const Partial := struct {
    volume: u8 = 3;
    level: u8;
};

const main := fn() {
    let words_plain := plain_probe(u32[4]);
    let version_plain := plain_probe(Version);
    let gapped_plain := plain_probe(Gapped);
    let flags_plain := plain_probe(Flags);
    let linked_plain := plain_probe(Linked);
    let char_plain := plain_probe(char);
    let anonymous_propagating := propagating_probe(union { broken; missing; });
    let fault_propagating := propagating_probe(Fault);
    let error_propagating := propagating_probe(error.Error);
    let noreturn_propagating := propagating_probe(noreturn);
    let count_propagating := propagating_probe(u32);
    let flags_propagating := propagating_probe(Flags);
    let settings_defaultable := defaultable_probe(Settings);
    let settings_array_defaultable := defaultable_probe(Settings[2]);
    let settings_tuple_defaultable := defaultable_probe((Settings, ?u32));
    let optional_defaultable := defaultable_probe(?u32);
    let partial_defaultable := defaultable_probe(Partial);
};
"#;
    let expected = vec![
        shape_line(program, "plain_probe(Gapped)"),
        shape_line(program, "plain_probe(Flags)"),
        shape_line(program, "plain_probe(Linked)"),
        shape_line(program, "plain_probe(char)"),
        shape_line(program, "propagating_probe(u32)"),
        shape_line(program, "propagating_probe(Flags)"),
        shape_line(program, "defaultable_probe(Partial)"),
    ];
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "`Plain` leaves padding, a `b8`, a pointer and `char`; `Propagating` holds for every error union, `error.Error` \
         and `noreturn`; `Defaultable` needs a default for every field: {diagnostics:?}"
    );
}

#[test]
fn r226_hash_of_is_stable_and_custom_identity_hashes_consistently() {
    let program = [
        r#"scope main;

const io := scope "std/io";
const hash := scope "std/hash";

const Cell := struct {
    row: u8;
    column: u32;
    open: b8;
};

const Badge := struct {
    number: u32;
    issued: u32;
};
const Badge.(_ == _) := fn(left: *Badge, right: *Badge) -> b8 {
    return left.number == right.number;
};
const Badge.hash := fn(value: *Badge, hasher: *mut hash.Hasher) {
    value.number.hash(hasher);
};

const ORIGIN_HASH := hash.of(Cell.{ row = 0, column = 0, open = false });
"#,
        SHAPE_VERDICT,
        r#"
const main := fn() {
    let origin: Cell = .{ row = 0, column = 0, open = false };
    io.println(verdict(hash.of(origin) == ORIGIN_HASH));
    let first: Badge = .{ number = 7, issued = 1 };
    let renewed: Badge = .{ number = 7, issued = 2 };
    io.println(verdict(first == renewed));
    io.println(verdict(hash.of(first) == hash.of(renewed)));
    io.println(f"{hash.of(origin)}");
};
"#,
    ]
    .concat();
    let (code, first) = shape_run("r226_stable", &program);
    assert_eq!(code, 0, "the program runs: {first:?}");
    let lines: Vec<&str> = first.lines().collect();
    assert_eq!(lines.len(), 4, "four lines: {first:?}");
    assert_eq!(
        lines[..3],
        ["equal", "equal", "equal"],
        "`hash.of` at compile time equals it at run time, and a custom identity hashes with its `==`"
    );
    assert!(
        !lines[3].is_empty() && lines[3].bytes().all(|byte| byte.is_ascii_digit()),
        "the hash prints as a number: {:?}",
        lines[3]
    );
    let (code, second) = shape_run("r226_stable", &program);
    assert_eq!((code, second), (0, first), "`hash.of` is unseeded: a second run prints the same hash");
}

#[test]
fn r226_hashable_and_equatable_members_exclude_floats_and_pointers() {
    let program = [
        "scope main;\n",
        SHAPE_PROBES,
        r"
const hashed := fn(value: $T) -> u32
requires T: Hashable
{
    return 0;
};

const Key := struct {
    row: u8;
    name: String;
};

const Weights := struct {
    first: u32;
    rest: u32[3];
    tags: (u8, b8);
};

const main := fn() {
    let count: u32 = 1;
    let key_hashable := hashable_probe(Key);
    let key_equatable := equatable_probe(Key);
    let weights_hashable := hashable_probe(Weights);
    let string_hashable := hashable_probe(String);
    let string_equatable := equatable_probe(String);
    let integer_hashed := hashed(count);
    let pointer_hashed := hashed(&count);
    let float_hashable := hashable_probe(f32);
    let float_equatable := equatable_probe(f64);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&program, "hashed(&count)"),
        shape_line(&program, "hashable_probe(f32)"),
        shape_line(&program, "equatable_probe(f64)"),
    ];
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "structs, arrays, tuples and `String` are members with no code; a raw pointer and the floats are not: \
         {diagnostics:?}"
    );
}

#[test]
fn r030_b8_and_b1_are_equatable_and_hashable_by_value() {
    let probes = [
        "scope main;\n",
        SHAPE_PROBES,
        r"
const main := fn() {
    let wide_equatable := equatable_probe(b8);
    let wide_hashable := hashable_probe(b8);
    let narrow_equatable := equatable_probe(b1);
    let narrow_hashable := hashable_probe(b1);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&probes);
    assert_eq!((code, lines), (0, vec![]), "`b8` and `b1` meet `Equatable` and `Hashable`: {diagnostics:?}");
    let program = [
        r#"scope main;

const io := scope "std/io";
const hash := scope "std/hash";

const same := fn(left: $T, right: T) -> b8
requires T: Equatable
{
    return left == right;
};

const same_hash := fn(left: $T, right: T) -> b8
requires T: Hashable
{
    return hash.of(left) == hash.of(right);
};
"#,
        SHAPE_VERDICT,
        r"
const main := fn() {
    let yes: b8 = true;
    let also_yes: b8 = true;
    let no: b8 = false;
    io.println(verdict(same(yes, also_yes)));
    io.println(verdict(same(yes, no)));
    io.println(verdict(same_hash(yes, also_yes)));
    io.println(verdict(same_hash(no, false)));
};
",
    ]
    .concat();
    assert_eq!(
        shape_run("r030_boolean", &program),
        (0, "equal\napart\nequal\nequal\n".to_owned()),
        "`b8` compares and hashes by value through the shapes"
    );
}

// ------------------------------------------------------------------------- P6's gate: containers and iteration

/// `nya check` over `source`: the exit code and the diagnostic events.
fn container_check(source: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    (code, diagnostics)
}

/// The scores table of R-193: a family declaring a reading `(_[_])` that returns `?u32` and the assignment shape.
const SCORES: &str = r#"scope main;

const Scores := struct {
    names: String[4] = .{};
    values: u32[4] = .{};
    count: u64 = 0;
};

const Scores.(_[_]) := fn(scores: *Scores, name: String) -> ?u32 {
    for index in 0..scores.count {
        if scores.names[index] == name {
            return scores.values[index];
        }
    }
    return .none;
};

const Scores.(_[_] = _) := fn(scores: *mut Scores, name: String, value: u32) {
    for index in 0..scores.count {
        if scores.names[index] == name {
            scores.values[index] = value;
            return;
        }
    }
    scores.names[scores.count] = name;
    scores.values[scores.count] = value;
    scores.count += 1;
};

const Catalog := struct {
    first: Scores = .{};
};

const Catalog.(_[_]) := fn(catalog: *Catalog, name: String) -> ?Scores {
    if name == "red" {
        return catalog.first;
    }
    return .none;
};
"#;

#[test]
fn r193_index_is_what_the_operator_returns_and_an_option_in_an_assignment_chain_is_no_place() {
    let option = format!(
        "{SCORES}\nconst lookup := fn(scores: *Scores) -> ?u32 {{\n    let found: ?u32 = scores[\"ada\"];\n    return found;\n}};\n"
    );
    let (code, diagnostics) = container_check(&option);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`scores[\"ada\"]` is the `?u32` its `(_[_])` returns: {diagnostics:?}"
    );

    let unwrapped = format!(
        "{SCORES}\nconst lookup := fn(scores: *Scores) -> u32 {{\n    let found: u32 = scores[\"ada\"];\n    return found;\n}};\n"
    );
    let (code, diagnostics) = container_check(&unwrapped);
    assert_eq!((code, diagnostics.len()), (1, 1), "a `?u32` index is no `u32`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(unwrapped.as_bytes(), "let found: u32")),
        "the error is at the binding: {diagnostics:?}"
    );

    let chained =
        format!("{SCORES}\nconst store := fn(catalog: *mut Catalog) {{\n    catalog[\"red\"][\"ada\"] = 1;\n}};\n");
    let (code, diagnostics) = container_check(&chained);
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "an `Option` left of the assignment shape is one error: {diagnostics:?}"
    );
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(chained.as_bytes(), "catalog[\"red\"][\"ada\"] = 1;")),
        "the error is at the assignment: {diagnostics:?}"
    );
    let message = diagnostics[0]["message"].as_str().expect("a diagnostic has a message");
    assert!(
        message.contains("`catalog[\"red\"]` is `?Scores`, not a place"),
        "the error names the option and the place it is not: {message}"
    );
}

/// `std`'s walks over a `*mut` array and a `Slice(*mut u32)` yield `*mut u32` entries, R-194, written through.
const WRITING_WALKS: &str = r#"scope main;

const double_slice := fn(values: Slice(*mut u32)) {
    for value in values {
        *value *= 2;
    }
};

const main := fn() {
    let mut values: u32[3] = .{ 1, 2, 3 };
    for value in &mut values {
        *value *= 2;
    }
    double_slice(values[..]);
};
"#;

/// `values[..]` on a `let mut` array is a reading `Slice(*u32)`, R-278, so its walk yields `*u32`, never written.
const READING_WALK: &str = r#"scope main;

const main := fn() {
    let mut values: u32[3] = .{ 1, 2, 3 };
    let view := values[..];
    for value in view {
        *value *= 2;
    }
};
"#;

#[test]
fn r194_for_over_a_mut_container_yields_the_mut_entries_its_next_returns() {
    let (code, diagnostics) = container_check(WRITING_WALKS);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a walk over `&mut values` or a `Slice(*mut u32)` yields `*mut u32` entries: {diagnostics:?}"
    );
    let (code, diagnostics) = container_check(READING_WALK);
    assert_eq!((code, diagnostics.len()), (1, 1), "a walk over a `Slice(*u32)` yields `*u32`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(READING_WALK.as_bytes(), "*value *= 2;")),
        "the error is at the write: {diagnostics:?}"
    );
}

const LAST_ITEM: &str = r#"scope main;

const .{ iter } := scope "std";

const last_item := fn(walk: $W, fallback: W.Item) -> W.Item {
    let mut last := fallback;
    for item in walk {
        last = item;
    }
    return last;
};

const first_item := fn(walk: $W) -> ?W.Item {
    let mut state := walk;
    return state.next();
};

const main := fn() {
    let numbers: Range(s32) = 0..5;
    let values: s32[3] = .{ 4, 5, 6 };
    let text: String = "nya";
    BINDING
};
"#;

/// One binding per walk and adapter of R-217: `first_item` returns `?W.Item`, so each binding checks only when the
/// walk's `Item` is the type its `next` yields.
const ITEM_BINDINGS: &[&str] = &[
    "let mapped: ?s32 = first_item(numbers |> iter.map(fn(n) n * 10));",
    "let filtered: ?s32 = first_item(numbers |> iter.filter(fn(n) n > 2));",
    "let filter_mapped: ?s32 = first_item(numbers |> iter.filter_map(fn(n: s32) -> ?s32 { return n; }));",
    "let flat_mapped: ?s32 = first_item(numbers |> iter.flat_map(fn(n) 0..n));",
    "if let .some((index, value)) := first_item(numbers |> iter.enumerate()) { _ = index; let number: s32 = value; }",
    "if let .some((left, right)) := first_item(numbers |> iter.zip(numbers)) { let both: s32 = left + right; }",
    "let chained: ?s32 = first_item(numbers |> iter.chain(numbers));",
    "let taken: ?s32 = first_item(numbers |> iter.take(2));",
    "let skipped: ?s32 = first_item(numbers |> iter.skip(2));",
    "let taken_while: ?s32 = first_item(numbers |> iter.take_while(fn(n) n < 3));",
    "let skipped_while: ?s32 = first_item(numbers |> iter.skip_while(fn(n) n < 3));",
    "let stepped: ?s32 = first_item(numbers |> iter.step(2));",
    "let reversed: ?s32 = first_item(numbers |> iter.reverse());",
    "if let .some(chunk) := first_item(values[..] |> iter.chunks(2)) { let size: u64 = chunk.count; }",
    "if let .some(part) := first_item(values[..] |> iter.windows(2)) { let size: u64 = part.count; }",
    "let scanned: ?s32 = first_item(numbers |> iter.scan(0, fn(total, n) total + n));",
    "let ranged: ?s32 = first_item(numbers);",
    "let sliced: ?*s32 = first_item(values[..]);",
    "if let .some(value) := first_item(values.walk()) { let number: s32 = value; }",
    "let character: ?char = first_item(text);",
    "let last: s32 = last_item(numbers |> iter.map(fn(n) n * 10), 0);",
];

#[test]
fn r217_every_walk_and_adapter_attaches_its_item() {
    let typed = LAST_ITEM.replace("BINDING", &ITEM_BINDINGS.join("\n    "));
    let (code, diagnostics) = container_check(&typed);
    assert_eq!((code, diagnostics.len()), (0, 0), "`W.Item` is the type each walk's `next` yields: {diagnostics:?}");
    let mistyped = LAST_ITEM.replace("BINDING", "let wrong: String = last_item(numbers |> iter.map(fn(n) n * 10), 0);");
    let (code, diagnostics) = container_check(&mistyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "a map's `Item` of `s32` is no `String`: {diagnostics:?}");
    assert_eq!(
        diagnostics[0]["spans"][0]["line"].as_u64(),
        Some(line_of(mistyped.as_bytes(), "let wrong: String")),
        "the error is at the binding: {diagnostics:?}"
    );
}

/// The diagnostics' codes and first lines, for one assertion over both.
pub fn codes_and_lines(diagnostics: &[serde_json::Value]) -> Vec<(String, u64)> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            let code = diagnostic["code"].as_str().unwrap_or_default().to_owned();
            (code, diagnostic["spans"][0]["line"].as_u64().unwrap_or_default())
        })
        .collect()
}

#[test]
fn c_import_symbol_is_one_a_c_library_can_define() {
    let platform = platform_with_std(Seed(0));
    let refused = [
        "@c_import(.{ symbol = \"\" }) const f: fn();",
        "@c_import(.{ symbol = \"ab\\0c\" }) const f: fn();",
        "@c_import(.{ symbol = \"\\u{1}\" }) const f: fn();",
        "@c_import(.{ symbol = \"llvm.trap\" }) const f: fn();",
        "@c_import(.{ symbol = \"gone)\" }) const f: fn();",
        "@c_import(.{ symbol = \"gone(\" }) const f: fn();",
        "@c_import(.{ symbol = \".LC0\" }) const f: fn() -> s32;",
        "@c_import(.{ symbol = \".L\" }) const f: fn() -> s32;",
        "@c_import(.{ symbol = \".text\" }) const f: fn() -> s32;",
        "@c_import(.{ symbol = \"main\" }) const f: fn() -> s32;",
        "@c_import const main: fn() -> s32;",
        "@c_import(.{ symbol = \"main.f() -> language.core.void\" }) const g: fn();",
    ];
    for declaration in refused {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{declaration}\n").as_bytes());
        assert_eq!(code, 1, "{declaration}: {diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "{declaration}");
    }
    for symbol in ["main_loop", "_main", "llvm", "llvm_trap", "f.part", "write@GLIBC_2.2.5"] {
        let source = format!("scope main;\n\n@c_import(.{{ symbol = \"{symbol}\" }}) const f: fn();\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "`{symbol}`: {diagnostics:?}");
    }
}

/// `nya check` over `source`, as `command_error_text` gives it.
pub fn check_error_text(platform: &Platform, source: &[u8]) -> (u8, String) {
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    command_error_text(platform, "check", Path::new(SOURCE_PATH))
}

/// `nya <command>` of the file at `path`: the exit code and what it wrote to standard error, without the text and the
/// place of a form of a later phase, which it must name.
fn command_error_text(platform: &Platform, command: &str, path: &Path) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let code = cli::run(&[command, crate::word(path)].map(str::to_owned), &platform);
    let errors = String::from_utf8_lossy(&console.error()).into_owned();
    if !errors.starts_with(&format!("nya {command}: not supported yet: P")) {
        return (code, errors);
    }
    let named = errors
        .split_once(", `")
        .filter(|(_, form)| form.contains("` at /") && [".nl:", ".ni:"].iter().any(|end| form.contains(end)));
    let (refused, _) = named.unwrap_or_else(|| panic!("a form of a later phase has its text and its place: {errors}"));
    (code, format!("{refused}\n"))
}

/// Checks `main` beside `doc.nl`, and gives each diagnostic's code and line.
fn check_beside(doc: &str, main: &str) -> Vec<(String, u64)> {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new("/project/doc.nl"), doc.as_bytes()).expect("the simulated file system writes");
    let (_, code, diagnostics) = check_run(&platform, main.as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    codes_and_lines(&diagnostics)
}

/// The codes and lines of `source` checked alone.
fn check_alone(source: &str) -> Vec<(String, u64)> {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    codes_and_lines(&diagnostics)
}

fn expected(errors: &[(&str, u64)]) -> Vec<(String, u64)> {
    errors.iter().map(|&(code, line)| (code.to_owned(), line)).collect()
}

const MISTYPED: &str = "const add := fn(count: u32) -> u32 {\n    return \"text\";\n};\n";

#[test]
fn a_scope_line_error_hides_no_error_below_it() {
    let above = check_alone(&format!("/// about\nscope main;\n\n{MISTYPED}"));
    assert_eq!(above, expected(&[("N0006", 1), ("N0009", 5)]), "a `///` above the scope line loses no declaration");
    let missing = check_alone(MISTYPED);
    assert_eq!(missing, expected(&[("N0001", 1), ("N0009", 2)]), "nor does a missing scope line");
    let main = "scope main;\n\nconst doc := scope \"doc\";\n\nconst main := fn() {\n    doc.nothing(2);\n};\n";
    let imported = check_beside("/// about\nscope doc;\n\npub const LIMIT := 2;\n", main);
    assert_eq!(imported, expected(&[("N0006", 1), ("N0008", 6)]), "an unknown member of such a file is reported");
}

#[test]
fn a_syntax_error_in_one_declaration_leaves_the_others_checked() {
    let faulty = "scope main;\n\nconst a := fn() -> u32 {\n    return 1 +;\n};\n\n";
    let both = check_alone(&format!("{faulty}{MISTYPED}"));
    assert_eq!(both, expected(&[("N0003", 4), ("N0009", 8)]), "each function's error is its own, R-142");
    let called = check_alone(&format!("{faulty}const b := fn() -> u32 {{\n    return a() + gone;\n}};\n"));
    assert_eq!(called, expected(&[("N0003", 4), ("N0008", 8)]), "a's signature read, and `gone` stands nowhere");
    let semicolon = "scope main;\n\nconst a := fn() -> u32 {\n    let b := \"text\"\n    return b;\n};\n";
    assert_eq!(check_alone(semicolon), expected(&[("N0003", 4), ("N0009", 5)]), "a missing `;` loses no token");
    let comment = check_alone(&format!("scope main;\n\n// a \0 byte\n{MISTYPED}"));
    assert_eq!(comment, expected(&[("N0005", 3), ("N0009", 5)]), "a comment's bad byte loses no declaration");
}

/// The tree around a malformed number is whole, so what stands beside it in one body is an error of its own, R-142.
#[test]
fn a_malformed_number_leaves_the_rest_of_its_body_checked() {
    for number in ["0755", "12km", "1__0", "0x1.8", "0b12"] {
        let body = format!("const a := fn() -> u32 {{\n    let b := {number};\n    return gone;\n}};\n\n");
        let found = check_alone(&format!("scope main;\n\n{body}{MISTYPED}"));
        assert_eq!(found, expected(&[("N0010", 4), ("N0008", 5), ("N0009", 9)]), "{number}");
    }
    let constant = check_alone(&format!("scope main;\n\nconst mode: u8 = 0755;\n\n{MISTYPED}"));
    assert_eq!(constant, expected(&[("N0010", 3), ("N0009", 6)]), "a constant's number is one error");
}

/// A field is looked up by no malformed number: the number is the one mistake, R-142, and what stands before its `.` is
/// checked all the same.
#[test]
fn a_malformed_number_after_a_dot_is_one_error() {
    let cases = [
        ("return pair.01;", &["N0010"][..]),
        ("pair.01 = 3;", &["N0010"]),
        ("return pair.01.a;", &["N0010"]),
        ("return count.01;", &["N0010"]),
        ("return count.01();", &["N0010"]),
        ("let b: Pair.01 = 3;", &["N0010"]),
        ("return gone.01;", &["N0008", "N0010"]),
        ("return pair.1;", &["N0020"]),
        ("return deep.01;", &["N0010", "N0020"]),
    ];
    for (statement, codes) in cases {
        let source = format!(
            "scope main;\n\nconst Pair := struct {{ a: u32; }};\n\nconst count: u32 = 2;\n\n\
             const b := fn(pair: *mut Pair, deep: **Pair) -> u32 {{\n    {statement}\n    return 1;\n}};\n"
        );
        let found: Vec<_> = check_alone(&source).into_iter().map(|(code, _)| code).collect();
        assert_eq!(found, codes, "{statement}");
    }
}

/// What a declaration with a syntax error would have given is missed in silence, R-380: each of these is one mistake.
#[test]
fn a_name_a_syntax_error_lost_is_not_missed_aloud() {
    let cases = [
        ("cosnt LIMIT := 2;", "LIMIT"),
        ("const LIMIT := ;", "LIMIT"),
        ("const Pair := strct { a: u32; };", "sized(2)"),
        ("const sized := fn(a: u32 -> u32 {\n    return a;\n};", "sized(2)"),
        ("const doc := scope \"doc;", "doc.area(2)"),
        ("const outer := fn() {\n    let a := (1;\n\nconst sized := fn(a: u32) -> u32 { return a; };", "sized(2)"),
    ];
    for (declaration, used) in cases {
        let source = format!("scope main;\n\nconst b := fn() -> u32 {{\n    return {used};\n}};\n\n{declaration}\n");
        let found = check_alone(&source);
        let below = found.iter().filter(|(_, line)| *line > 5).count();
        let expected_above = usize::from(declaration.contains("strct"));
        assert_eq!(found.len() - below, expected_above, "{declaration:?} cascades: {found:?}");
        assert!(below >= 1, "{declaration:?} is reported: {found:?}");
    }
    let typed = check_alone("scope main;\n\nconst Pair := strct { a: u32; };\n\nconst b := fn(pair: Pair) {};\n");
    assert_eq!(typed.iter().filter(|(_, line)| *line == 5).count(), 0, "a faulty type is missed as one: {typed:?}");
}

/// A string left open hides the declarations it swallowed and no other name, R-142 and R-380.
#[test]
fn a_string_left_open_loses_only_the_names_it_swallowed() {
    let program = |used: &str, below: &str| {
        let source = format!(
            "scope main;\n\nconst first := fn() -> u32 {{\n    return {used};\n}};\n\nconst second := fn() {{\n    \
             let words := \"a constant\";\n    let text := \"abc;\n}};\n{below}"
        );
        check_alone(&source).into_iter().filter(|&(_, line)| line == 4).collect::<Vec<_>>()
    };
    let limit = "\nconst LIMIT: u32 = 2;\n";
    let quoted = format!("{limit}\nconst late := fn(byte: u8) -> b8 {{\n    return byte == '\"';\n}};\n");
    for below in ["", limit, &quoted] {
        assert_eq!(program("gone", below), expected(&[("N0008", 4)]), "`gone` is its own mistake above {below:?}");
    }
    for below in [limit, &quoted] {
        assert_eq!(program("LIMIT", below), [], "the string took `LIMIT` with it: {below:?}");
    }
}

#[test]
fn a_conversion_is_found_from_the_scope_of_either_type() {
    let doc = "scope doc;\n\npub const Meters := struct { count: u32; };\n\n\
        pub const u32.(_) := fn(length: Meters) -> u32 {\n    return length.count;\n};\n";
    let main = "scope main;\n\nconst doc := scope \"doc\";\n\nconst count := fn(length: doc.Meters) -> u32 {\n    \
        return u32.(length);\n};\n\nconst wrong := fn(length: doc.Meters) -> u8 {\n    return u8.(length);\n};\n";
    assert_eq!(check_beside(doc, main), expected(&[("N0011", 10)]), "Meters' scope declares the one into u32");
    let lost = doc.replacen(
        "return length.count;\n};",
        "return length.count;\n};\n\npub const u8.(_) := fn(length: Meters -> u8 {\n    return 1;\n};",
        1,
    );
    let found = check_beside(&lost, main);
    assert!(found.iter().all(|(code, _)| code == "N0003"), "a conversion a syntax error lost is silent: {found:?}");
}

#[test]
fn an_import_path_literal_reads_as_any_string_literal() {
    let doc = "scope doc;\n\npub const LIMIT := 2;\n";
    let main = |path: &str, member: &str| {
        format!(
            "scope main;\n\nconst doc := scope \"{path}\";\n\nconst b := fn() -> u32 {{\n    return doc.{member};\n}};\n"
        )
    };
    assert_eq!(check_beside(doc, &main("d\\u{6f}c", "GONE")), expected(&[("N0008", 6)]), "the escape names doc.nl");
    assert_eq!(check_beside(doc, &main("d\\qoc", "LIMIT")), expected(&[("N0010", 3)]), "a bad escape is one error");
    assert_eq!(check_beside(doc, &main("d\\0oc", "LIMIT")), expected(&[("N0007", 3)]), "a zero byte names no file");
    for (escape, shown) in [("\\n", '\u{240a}'), ("\\u{1b}", '\u{241b}'), ("\\0", '\u{2400}')] {
        let source = main(&format!("a{escape}b"), "LIMIT");
        assert_eq!(check_beside(doc, &source), expected(&[("N0007", 3)]));
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        cli::run(&["check", SOURCE_PATH, "-format", "short"].map(str::to_owned), &platform);
        let output = String::from_utf8_lossy(&console.output()).into_owned();
        assert!(!output.contains(|c: char| c.is_control() && c != '\n'), "{output:?} writes a control character raw");
        assert!(output.contains(&format!("`a{shown}b`")), "{output:?} shows the path");
    }
}

/// The errors of `used`, a function of a file whose `declarations` one syntax error broke, are not its own.
fn check_with_use(declarations: &str, used: &str) -> Vec<(String, u64)> {
    let source = format!("scope main;\n\nconst b := {used};\n\n{declarations}\n");
    check_alone(&source).into_iter().filter(|(_, line)| *line == 3).collect()
}

#[test]
fn an_overload_a_syntax_error_lost_is_not_missed_aloud() {
    let first = "const f := fn(a: u32) -> u32 { return a; };\n";
    let second = "const f := fn(a: u32, c: u32) -> u32 { return a + c; };\n";
    let used = "fn(x: b8) -> u32 { return f(x); }";
    let unaided = check_with_use(&format!("{first}const g := 1 +;"), used);
    assert_eq!(unaided, expected(&[("N0009", 3)]), "no syntax error names `f`, so its one overload is meant");
    let lost = [
        "cosnt f := fn(a: b8) -> u32 { return 1; };",
        "const f := fm(a: b8) -> u32 { return 1; };",
        "const f := fn(a: b8 -> u32 { return 1; };",
    ];
    for lost in lost {
        for kept in [first.to_owned(), format!("{first}{second}")] {
            let declarations = format!("{kept}{lost}");
            assert_eq!(check_with_use(&declarations, used), [], "{declarations:?} lost the overload called");
            let two = "fn(x: b8) -> u32 { return f(x, x, x); }";
            assert_eq!(check_with_use(&declarations, two), [], "{declarations:?} may take any count");
            let gone = "fn(x: b8) -> u32 { return f(x, gone); }";
            assert_eq!(check_with_use(&declarations, gone), expected(&[("N0008", 3)]), "`gone` is its own mistake");
        }
        let literal = "fn() -> u32 { return f(\"text\"); }";
        assert_eq!(check_with_use(&format!("{first}{lost}"), literal), [], "a literal fits none that is left");
        let doc = format!("scope doc;\n\npub {first}pub {lost}\n");
        let main =
            "scope main;\n\nconst doc := scope \"doc\";\n\nconst b := fn(x: b8) -> u32 {\n    return doc.f(x);\n};\n";
        let found = check_beside(&doc, main);
        assert!(found.iter().all(|&(_, line)| line == 4), "{lost:?} is silent through an import: {found:?}");
    }
}

/// An overload whose clause fails is no candidate, R-186, so the call may have been of the one the caller's file lost.
/// The overloads left stand in a file without a syntax error, since a clause has no value beside one.
#[test]
fn a_call_whose_clause_fails_yields_to_a_lost_overload() {
    let refused = "pub const f := fn(a: u32) -> u32 requires 1 > 2 { return a; };\n";
    let second = "pub const f := fn(a: u32, c: u32) -> u32 { return a + c; };\n";
    for kept in [refused.to_owned(), format!("{refused}{second}")] {
        let errors_beside = |broken: &str| {
            let used = "const b := fn(x: u32) -> u32 { return f(x); };";
            let main = format!("scope main;\n\nconst .{{ f }} := scope \"doc\";\n{used}\n{broken}\n");
            let mut found = check_beside(&format!("scope doc;\n\n{kept}"), &main);
            found.retain(|&(_, line)| line == 4);
            found
        };
        let unaided = errors_beside("const g := 1 +;");
        assert_eq!(unaided, expected(&[("N0012", 4)]), "no syntax error names `f`: {kept:?}");
        for lost in ["cosnt f := fn(a: u32) -> u32 { return 1; };", "const f := fm(a: u32) -> u32 { return 1; };"] {
            assert_eq!(errors_beside(lost), [], "{kept:?} beside {lost:?}");
        }
    }
}

/// The one overload left takes the argument only through a conversion or a literal's class, so the lost one could be
/// the call's choice.
#[test]
fn a_call_that_only_converts_yields_to_a_lost_overload() {
    let uses = [
        ("u64", "fn(p: *u8) -> u32 { return f(p); }"),
        ("u64", "fn(x: u8) -> u32 { return f(x); }"),
        ("u8", "fn(p: *u8) -> u32 { return f(p); }"),
        ("f32", "fn() -> u32 { return f(1); }"),
    ];
    for (kept, used) in uses {
        let declarations =
            format!("const f := fn(a: {kept}) -> u8 {{ return 1; }};\nconst f := fm(a: b8) -> u32 {{ return 1; }};");
        assert_eq!(check_with_use(&declarations, used), [], "{used:?} beside `f({kept})`");
    }
}

/// A call in error may have been of a function that never returns, so the missing `return` after it is not its own
/// mistake; one of a function that returns leaves the path open, R-142.
#[test]
fn a_failed_call_ends_the_path_only_when_it_may_not_return() {
    let program = |declaration: &str, call: &str| {
        check_with_use(&format!("{declaration}\n"), &format!("fn(x: b8) -> u32 {{ {call}; }}"))
    };
    assert_eq!(program("const die := fn(code: s32 -> noreturn { die(code); };", "die(1)"), [], "a faulty signature");
    assert_eq!(program("cosnt die := fn(code: s32) -> noreturn { die(code); };", "die(1)"), [], "a lost declaration");
    let die = "const die := fn(code: u32) -> noreturn { die(code); };\nconst g := 1 +;";
    let mistakes = [("die(x)", "N0009"), ("die(gone)", "N0008"), ("die(1, 2)", "N0012")];
    for (call, code) in mistakes {
        assert_eq!(program(die, call), expected(&[(code, 3)]), "{call:?} is one mistake");
    }
    let gives = die.replacen("noreturn { die(code); }", "u32 { return code; }", 1);
    for (call, code) in mistakes {
        let mut found = program(&gives, call);
        found.sort();
        let mut both = expected(&[(code, 3), ("N0016", 3)]);
        both.sort();
        assert_eq!(found, both, "{call:?} returns, so the missing `return` is a mistake of its own");
    }
    let gives_up = expected(&[("N0008", 3), ("N0016", 3)]);
    for call in ["(die(gone))", "die(gone); const X := 1"] {
        assert_eq!(program(&gives, call), gives_up, "{call:?} returns too");
        assert_eq!(program(die, call), expected(&[("N0008", 3)]), "{call:?} never returns");
    }
    for call in ["u32(1)", "LIMIT(1)"] {
        let found = program("const LIMIT := 2;\nconst g := 1 +;", call);
        assert_eq!(found, expected(&[("N0017", 3), ("N0016", 3)]), "{call:?} calls no function");
    }
}

/// A function whose body alone holds the syntax error has its signature read, so each wrong use of it is its own error
/// beside the body's, R-142.
#[test]
fn a_function_with_a_faulty_body_is_checked_where_it_is_used() {
    let faulty = "const f := fn(a: u32) -> u32 {\n    return a +;\n};";
    let cases = [
        ("fn(x: b8) -> u32 { return f(x); }", "N0009"),
        ("fn() -> u32 { return f(\"text\"); }", "N0009"),
        ("fn() -> u32 { return f(1, 2); }", "N0012"),
    ];
    for (used, code) in cases {
        assert_eq!(check_with_use(faulty, used), expected(&[(code, 3)]), "{used:?} beside `f`");
        let member = used.replace("f(", "doc.f(");
        let main = format!("scope main;\n\nconst doc := scope \"doc\";\n\nconst b := {member};\n");
        let public = check_beside(&format!("scope doc;\n\npub {faulty}\n"), &main);
        assert_eq!(public, expected(&[("N0003", 4), (code, 5)]), "{member:?} through an import");
        let private = check_beside(&format!("scope doc;\n\n{faulty}\n"), &main);
        assert_eq!(private, expected(&[("N0003", 4), ("N0008", 5)]), "{member:?} on a private `f`");
    }
    let conversion = "const Meters := struct { count: u32; };\n\n\
        const Meters.(_) := fn(count: u32) -> Meters {\n    return count +;\n};";
    let converted = check_with_use(conversion, "fn(x: b8) -> Meters { return Meters.(x); }");
    assert_eq!(converted, expected(&[("N0011", 3)]), "a conversion's own `_` is not lost");
    let swallowed = "const f := fn(a: u32) -> u32 {\n    let b := (a;\n\nconst f := fn(a: b8) -> u32 { return 1; };";
    assert_eq!(check_with_use(swallowed, "fn(x: b8) -> u32 { return f(x); }"), [], "its swallowed overload is");
}

/// A body with a syntax error loses the declarations it swallowed, and no name it only uses, R-142.
#[test]
fn a_name_a_faulty_body_uses_is_still_missed_in_another() {
    let used = "fn() -> u32 { return gone; }";
    let faulty = "const a := fn() -> u32 {\n    let total := gone;\n    return gone +;\n};";
    assert_eq!(check_with_use(faulty, used), expected(&[("N0008", 3)]), "`gone` is declared nowhere");
    let constant = "const a := fn() -> u32 {\n    const step = gone;\n    return step +;\n};";
    assert_eq!(check_with_use(constant, used), expected(&[("N0008", 3)]), "nor by the value of a constant in it");
    let swallowed = "const Size := struct { count: u32; };\nconst outer := fn() {\n    let a := (1;\n\n\
        const u8.(_) := fn(size: Size) -> u8 { return 1; };";
    let converted = check_with_use(swallowed, "fn(size: Size) -> u8 { return u8.(size); }");
    assert_eq!(converted, [], "a conversion is swallowed too");
}

/// A body without its `}` runs to the end of the file, whose last `;` is a statement's in it and not its declaration's.
#[test]
fn a_body_left_open_loses_the_names_it_swallowed() {
    for (body, open) in [("return;", 1), ("if true {\n        return;", 2)] {
        let source = format!(
            "scope main;\n\nconst first := fn() -> u32 {{\n    return LIMIT;\n}};\n\nconst second := fn() {{\n    \
             {body}\n\nconst LIMIT: u32 = 2;\n"
        );
        let found = check_alone(&source);
        assert!(found.iter().all(|(code, _)| code == "N0003"), "`LIMIT` is swallowed, {open} open: {found:?}");
        assert!(!found.is_empty(), "the missing `}}` is reported, {open} open");
    }
}

#[test]
fn a_form_of_a_later_phase_hides_no_error() {
    let syntax = "const a := fn() -> u32 {\n    return 1 +;\n};\n\n";
    let later = "const b := fn() -> u32 {\n    return 1 + 2 * 3;\n};\n\n";
    let platform = platform_with_std(Seed(0));
    let main = format!("scope main;\n\nconst zed := scope \"zed\";\n\n{syntax}{later}{MISTYPED}");
    let zed = format!("scope zed;\n\npub const LIMIT := ;\n\n{MISTYPED}");
    platform.files.write(Path::new("/project/zed.nl"), zed.as_bytes()).expect("the simulated file system writes");
    let (_, code, diagnostics) = check_run(&platform, main.as_bytes());
    assert_eq!(code, 1, "mixed operators are P1b's and wait for a program without an error: {diagnostics:?}");
    let all = expected(&[("N0003", 6), ("N0009", 14), ("N0003", 3), ("N0009", 6)]);
    assert_eq!(codes_and_lines(&diagnostics), all, "every other error of both files is reported");
}

/// A pattern over an import binds its names; one over a value waits for a later phase and binds nothing yet, so a use of
/// its names is no error beside that.
#[test]
fn a_name_a_pattern_binds_is_not_missed() {
    let platform = platform_with_std(Seed(0));
    let using = |pattern: &str, name: &str| {
        format!(
            "scope main;\n\nconst {pattern} := scope \"std/io\";\n\nconst main := fn() {{\n    {name}(\"x\");\n}};\n"
        )
    };
    let main = |pattern: &str| using(pattern, "say");
    let (_, code, diagnostics) = check_run(&platform, main(".{ println as say }").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (0, Vec::new()), "the pattern binds `say`");
    let value = main(".{ println as say }").replace("scope \"std/io\"", "bounds()");
    let (_, code, diagnostics) = check_run(&platform, value.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (2, Vec::new()), "the pattern is refused, not its use");
    let (_, code, diagnostics) = check_run(&platform, main(".{ println = say }").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected(&[("N0032", 3)])), "one mistake is one error");
    let renamed = using(".{ println as say }", "println");
    let (_, code, diagnostics) = check_run(&platform, renamed.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected(&[("N0008", 6)])), "the field's name is not bound");
    let own = "const println := fn(value: u32) -> u32 {\n    return value;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, format!("{renamed}\n{own}").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected(&[("N0009", 6)])), "nor lost to an own function");
    let hole = "scope main;\n\nconst P := struct { x: u32; };\n\nconst (low, _) := bounds();\n\n\
                const work := fn(p: P) {\n    p + p;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, hole.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a `_` binds no operator: {diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics)[0].1, 8, "{diagnostics:?}");
}

/// A statement that ends without its value and an unexpected token that takes the rest of its line are one mistake.
#[test]
fn a_declaration_an_unexpected_token_cut_short_is_not_missed_aloud() {
    let constants = ["const LIMIT := , 2;", "const LIMIT := ) 2;", "const LIMIT := : u32 = 2;", "const LIMIT := := 2;"];
    for declaration in constants {
        let found = check_alone(&format!("scope main;\n\n{declaration}\n"));
        assert_eq!(found, expected(&[("N0003", 3)]), "{declaration:?} is one mistake");
        let used = check_with_use(declaration, "fn() -> u32 { return LIMIT; }");
        assert_eq!(used, [], "{declaration:?} is not missed where it is used");
    }
    for unended in ["const LIMIT := 2 3;", "const LIMIT := 2) 3;", "const LIMIT := 2\n) 3;"] {
        let used = check_with_use(unended, "fn() -> b8 { return LIMIT; }");
        assert_eq!(used, [], "{unended:?} goes on past its value");
    }
    let function = "const f := := fn(a: u32) -> u32 { return a; };";
    assert_eq!(check_with_use(function, "fn() -> u32 { return f(1); }"), [], "{function:?}");
    for whole in ["const LIMIT: u32 = 2;\n) 3;", "const LIMIT: u32 = 2;\n, 3;", "const LIMIT: u32 = 2;;"] {
        let used = check_with_use(whole, "fn() -> b8 { return LIMIT; }");
        assert_eq!(used, expected(&[("N0009", 3)]), "{whole:?} leaves `LIMIT` whole");
    }
    let marked = check_alone("scope main;\n@single\n) 2;\n\nconst b := fn() -> u32 { return single; };\n");
    let errors = expected(&[("N0003", 3), ("N0003", 3), ("N0008", 5)]);
    assert_eq!(marked, errors, "a scope line's mark ends it whole");
}

/// A declaration whose name is missing could have declared any name, and one whose operator name lacks its hole `_`.
#[test]
fn a_declaration_without_its_name_is_not_missed_aloud() {
    let used = "fn() -> u32 { return LIMIT; }";
    for declaration in ["const := 2;", "const : u32 = 2;", "pub := 2;", "const 7 := 2;", "@inline const := 2;"] {
        assert_eq!(check_with_use(declaration, used), [], "{declaration:?} may have declared `LIMIT`");
    }
    for declaration in ["const enum { a; };", "const scope \"doc\";", "const $ := 2;", "const (2);", "const () := 2;"] {
        assert_eq!(check_with_use(declaration, used), [], "{declaration:?} names nothing");
    }
    for declaration in ["const := struct { count: u32; };", "const struct { count: u32; };", "const distinct u32;"] {
        let used = check_with_use(declaration, "fn(size: Size) -> u32 { return size.count; }");
        assert_eq!(used, [], "{declaration:?} is a type whose name is missing");
    }
    let main = "scope main;\n\nconst doc := scope \"doc\";\n\nconst b := fn() -> u32 { return doc.LIMIT; };\n";
    assert_eq!(check_beside("scope doc;\n\npub const := 2;\n", main), expected(&[("N0003", 3)]), "nor by an importer");
    let pair = "const Pair := struct { count: u32; };\n\n";
    let converts = "fn(count: u32) -> Pair { return Pair.(count); }";
    let conversion = format!("{pair}const Pair.() := fn(count: u32) -> Pair {{ return gone; }};");
    assert_eq!(check_with_use(&conversion, converts), [], "`Pair.()` meant `Pair.(_)`");
    let gone = check_with_use(&conversion, "fn() -> u32 { return absent; }");
    assert_eq!(gone, expected(&[("N0008", 3)]), "and no other name");
    for pattern in [".{ a }", "(a, b)"] {
        let found = check_with_use(&format!("{pair}const {pattern} := 2 +;"), converts);
        assert_eq!(found, expected(&[("N0011", 3)]), "{pattern} declares no operator");
    }
}
