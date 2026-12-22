//! `nya check` over the simulated platform: week 4's integer conversions, scalar C imports and string literals,
//! P1a's gate over it: fields, scalars and `b8`, `mut` on locals, fields and pointers, `&` and `&mut` over places, the
//! pointer read, labelled blocks, returns only through `return`, `meta.element`, declarations in any order, `const`
//! and `let`, unions in `switch`, brackets and cycles, number literals, visibility and stable symbols; P1b's: the
//! boolean operators, R-101, generic instantiation, `Option` and the unions of `std`, arrays, slices, their type
//! shorthands and `&` on an indexed element, `for` over ranges and slices and the functions attached to a type; P2's:
//! every independent error once, R-142, `+strict` and `./ci` running it, R-144, and each known cascade one diagnostic,
//! R-380; the helpers the other parts share, `nya run`'s among them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::lines::line_of;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, RealFileSystem, Seed, SimulatedConsole, SimulatedEnvironment,
    directory_copy, wall_time_clause_runs,
};

pub const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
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

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names.
pub fn platform_with_std(seed: Seed) -> Platform {
    let platform = Platform::simulated(seed, Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    directory_copy(
        &RealFileSystem::new(),
        Path::new(STD_SOURCE_DIRECTORY),
        platform.files.as_ref(),
        Path::new(STD_PATH),
    )
    .expect("std/ copies onto the simulated file system");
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
    let platform = Platform { console: console.clone(), ..Platform::real() };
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
         case true { write(1, label, count); }\n        case false { write(1, \"wrong\\n\", 6); }\n    }\n};\n\n",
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
    let wrong = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn(text: String) {\n    let written := write(text, \"hi\", 2);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, wrong);
    assert_eq!((code, diagnostics.len()), (1, 1), "a String for an s32 is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(6), "the error is at the argument");
}

#[test]
fn r106_string_literal_is_utf8_with_escapes_and_alone_takes_a_pointer() {
    let platform = platform_with_std(Seed(0));
    let variable = b"scope main;\n\n@c_import const puts: fn(bytes: *u8) -> s32;\n\nconst main := fn(text: String) {\n    let written := puts(text);\n};\n";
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
    let returning = b"scope main;\n\n@c_import const exit: fn(status: s32) -> noreturn;\n@c_import const abs: fn(value: s32) -> s32;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n\nconst parity := fn(value: u32) -> u32 {\n    return switch (value % 2) == 0 {\n        case true { 0 }\n        case false { 1 }\n    };\n};\n\nconst stop := fn() -> u32 {\n    exit(3);\n};\n\nconst nothing := fn() {\n    let value: u32 = 1;\n};\n\nconst twice := fn(value: u32) -> u32 {\n    const double := fn(input: u32) -> u32 {\n        return input * 2;\n    };\n    return double(value);\n};\n\nconst magnitude := fn(value: s32) -> s32 {\n    return abs(value);\n};\n";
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
        case .circle(value) { value }
        case .empty { 0 }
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
    let limit: *s32 = &LIMIT;
    let bound: s32 = *limit;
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
                case true { break scan index; }
                case false {}
            }
            switch index == 6 {
                case true { break; }
                case false {}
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
                case true { break skip; }
                case false {}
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
    assert_eq!(primary_line(&diagnostics[0]), Some(3), "the cycle is at the struct");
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
    let cases = [(MUTUAL_TYPES, "Alpha", "Beta"), (MUTUAL_VALUES, "FIRST", "SECOND")];
    for (source, smallest, other) in cases {
        let (code, first) = check_source(source);
        assert_eq!((code, first.len()), (1, 1), "one cycle is one diagnostic: {first:?}");
        let text = diagnostic_text(&first[0]);
        let (smallest_at, other_at) = (text.find(smallest), text.find(other));
        assert!(
            smallest_at.is_some() && other_at.is_some() && smallest_at < other_at,
            "the cycle names each step from `{smallest}`, the smallest key: {text}"
        );
        let start = line_of(source.as_bytes(), &format!("const {smallest} "));
        assert_eq!(primary_line(&first[0]), Some(start), "it starts there");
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
    io.print_line(\"counted\");
};
";

#[test]
fn r210_const_and_let_forms_name_every_value() {
    let (code, diagnostics) = check_source(FORMS);
    assert_eq!((code, diagnostics.len()), (0, 0), "const, let and let mut in their forms check: {diagnostics:?}");
    let cases = [
        ("const STEP: u32 = 1;", "const STEP: u32 = \"one\";", "const STEP", "a stated type the value does not fit"),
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
        case true {
            let count: u32 = 2;
            let base: u32 = 3;
            return count + base;
        }
        case false {}
    }
    switch sample {
        case .counted(count) {
            return count;
        }
        case .missing {}
    }
    return count + base;
};
";

const SHADOW_MUTABLE: &str = "scope main;

const shadow := fn(flag: b8) -> u32 {
    let mut total: u32 = 1;
    switch flag {
        case true {
            let total: u32 = 2;
            return total;
        }
        case false {}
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
        case .counted(count) {
            return count;
        }
        case .missing {}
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
        case .counted(count) { count }
        case .pair(pair) { pair.high }
        case .pointed(pointer) { pointer.low }
        case .missing { 0 }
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
        case .counted(count) { count }
        case .flagged(flagged) { flagged }
        case .missing { false }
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
        case .counted(count) { count }
        case .absent { 0 }
        case .missing { 0 }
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
    let (code, diagnostics) = check_source(ANGLES_OVER_TYPES);
    assert_eq!((code, diagnostics.len()), (1, 2), "over types they stay two comparisons, two errors: {diagnostics:?}");
    let line = line_of(ANGLES_OVER_TYPES.as_bytes(), "both(u32");
    let mut symbols: Vec<&str> = Vec::new();
    for diagnostic in &diagnostics {
        assert_eq!(primary_line(diagnostic), Some(line), "each error is at its comparison: {diagnostic:?}");
        let spans = diagnostic["spans"].as_array().map(Vec::as_slice).unwrap_or_default();
        let text = spans.iter().find(|span| span["primary"] == true).and_then(|span| span["text"].as_str());
        match text {
            Some(text) if text.contains('<') && !text.contains('>') => symbols.push("<"),
            Some(text) if text.contains('>') && !text.contains('<') => symbols.push(">"),
            _ => panic!("each error covers one comparison: {diagnostic:?}"),
        }
    }
    symbols.sort_unstable();
    assert_eq!(symbols, vec!["<", ">"], "one error per comparison");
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
    for literal in [past_widest.as_str(), "1e100001", "1e-100001"] {
        literal_error_code(&platform, "u64", literal);
    }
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
    "main.count(std.core.String) -> u64",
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
    let exported = b"scope main;\n\nconst inventory := scope \"inventory\";\n\nconst main := fn() {\n    let limit := inventory.capacity();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, exported);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "a pub declaration is seen, and uses its own module's: {diagnostics:?}"
    );
    let unexported = b"scope main;\n\nconst inventory := scope \"inventory\";\n\nconst main := fn() {\n    let limit := inventory.weight_limit();\n};\n";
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
    let platform = Platform { console: console.clone(), ..Platform::real() };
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
    let (_, code, strict) = check_run_with(&platform, RECURSIVE, &["+strict"]);
    assert_eq!((code, strict.len()), (1, 1), "the warning fails `nya check +strict`: {strict:?}");
    assert_eq!(strict[0]["severity"], "warning", "`+strict` fails on the warning as it is: {strict:?}");
    let bounded = String::from_utf8_lossy(RECURSIVE).replace("-> u32 {\n    if", "-> u32\nlimit none\n{\n    if");
    let (_, code, diagnostics) = check_run_with(&platform, bounded.as_bytes(), &["+strict"]);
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
        let arguments = ["build", RECURSIVE_BUILD_PATH, "-mode", mode, "-format", "json"].map(str::to_owned);
        let code = cli::run(&arguments, &platform);
        let diagnostics: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["event"] == "diagnostic")
            .collect();
        assert_eq!((code, diagnostics.len()), (0, 1), "`-mode {mode}` builds with the warning: {diagnostics:?}");
        assert_eq!(diagnostics[0]["severity"], "warning", "`-mode {mode}` reports the warning: {diagnostics:?}");
        assert!(files.exists(executable), "`-mode {mode}` writes {RECURSIVE_EXECUTABLE_PATH}");
    }
}

/// The gate script, `./ci`, a Nushell script of `def` steps and the `main` that runs them.
const CI_PATH: &str = "ci";

/// Each `def` of the script with its name, the text from its line to the next `def`.
fn ci_definitions(script: &str) -> Vec<(String, String)> {
    let mut definitions: Vec<(String, String)> = Vec::new();
    for line in script.lines() {
        if let Some(rest) = line.strip_prefix("def ") {
            let name = rest.split_whitespace().find(|word| !word.starts_with("--")).expect("a def has a name");
            definitions.push((name.to_owned(), String::new()));
        }
        if let Some((_, body)) = definitions.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    definitions
}

#[test]
fn r144_ci_runs_nya_check_strict_over_examples_and_std() {
    let script = RealFileSystem::new().read(Path::new(CI_PATH)).expect("./ci reads");
    let definitions = ci_definitions(&String::from_utf8_lossy(&script));
    let strict: Vec<&(String, String)> =
        definitions.iter().filter(|(_, body)| body.lines().any(|line| line.contains(" check +strict"))).collect();
    let [(step, body)] = strict.as_slice() else {
        panic!("one step of ./ci runs the built `nya check +strict`: {strict:?}")
    };
    for sources in ["examples", "std"] {
        assert!(body.contains(sources), "`{step}` checks `{sources}/` under `+strict`: {body}");
    }
    let (_, main) = definitions.iter().find(|(name, _)| name == "main").expect("./ci has a main");
    assert!(
        main.contains(&format!("$failures += ({step}")),
        "`main` runs `{step}` and counts its failure, so a warning fails ./ci: {main}"
    );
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
    let source = b"scope main;\n\nconst absent := scope \"std/absent\";\n\nconst main := fn() {\n    absent.print_line(\"one\");\n    absent.print_error(\"two\");\n    absent.print_line(\"three\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "the import, once, and its names silent: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3));
}

#[test]
fn r380_missing_path_imported_twice_is_reported_once() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst absent := scope \"std/absent\";\nconst missing := scope \"std/absent\";\n\nconst main := fn() {\n    absent.print_line(\"one\");\n    missing.print_line(\"two\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one path, one diagnostic: {diagnostics:?}");
    assert_eq!(primary_line_and_text(&diagnostics[0]).0, Some(3), "at the path's first import");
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
    let platform = Platform { console: console.clone(), ..Platform::real() };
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
        io.print_line(text);
    } else {
        io.print_line("elsewhere");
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
    let rational: u8 = 7 / 2.0 * 2 - 7;
    let fraction: u8 = 7 / 2.0; // error: 7 / 2.0 is 3.5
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
    let remainder: f64 = 7.5 % 2; // error: % with a float operand
    let quotient: u8 = 1 / 0; // error: division by zero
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

#[test]
fn r261_untyped_operators_fold_exactly_and_stay_untyped() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FOLD_SOURCE);
    assert_errors_at_marks(&platform, UNTYPED_FOLD_ERROR_SOURCE);
    let (_, _, diagnostics) = check_run(&platform, UNTYPED_FOLD_ERROR_SOURCE.as_bytes());
    let mut spans: Vec<(u64, u64)> = diagnostics.iter().map(primary_byte_range).collect();
    spans.sort_unstable();
    let operators = [("7.5 % 2", "%"), ("1 / 0", "/"), ("1.0 / 0", "/")]
        .map(|(expression, operator)| operator_at(UNTYPED_FOLD_ERROR_SOURCE, expression, operator));
    assert_eq!(spans.len(), operators.len(), "{diagnostics:?}");
    for ((start, end), (expression_start, expression_end, operator)) in spans.into_iter().zip(operators) {
        assert!(
            expression_start <= start && start <= operator && operator < end && end <= expression_end,
            "the error spans {start}..{end}, inside {expression_start}..{expression_end} and over the operator at \
             {operator}: {diagnostics:?}"
        );
    }
}

const UNTYPED_PLACE_SOURCE: &str = r#"scope main;

const NS: u64 = 1e9;

const scale := fn(value: u16) -> u16 {
    return value;
};

const f32.(_ & _) := fn(left: f32, right: f32) -> f32 {
    return left;
};

const place := fn(count: u8) {
    let sum := count + 250;
    let back: u8 = sum;
    let over := count + 300; // error: 300 takes u8 from the other operand
    let fits := scale(60000);
    let narrow: u16 = fits;
    let past := scale(70000); // error: 70000 takes u16 from the parameter
    let masked := 0.5 & 0.25;
    let single: f32 = masked;
    let big: u8 = 256; // error: u8 cannot hold 256
    let negative: u32 = -1; // error: u32 cannot hold -1
    let half: u32 = 0.5; // error: u32 cannot hold 0.5
    let tenth: f32 = 0.1;
    let billion: u64 = 1e9;
    let negative_zero: u8 = -0.0;
    let integer_zero: u8 = -0;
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

const convert := fn(length: Meters, count: u32, ratio: f64, single: f32, small: u8) {
    let inside: Meters = Meters.(count);
    let base: u32 = u32.(length);
    let precise: f64 = f64.(single);
    let counted: f64 = f64.(count);
    let small_single: f32 = f32.(small);
    let signed_wide: s64 = s64.(count);
    let literal: f32 = f32.(1.5);
    let typed := u8.(200);
    let typed_back: u8 = typed;
    let wide: u64 = length; // error: a distinct type stays out of widening
    let built := Tally.(.{ count = 1 }); // error: a .{ ... } is never converted
    let narrow := f32.(ratio); // error: f64 to f32 is a std/convert call
    let rounded := f32.(count); // error: u32 to f32 may round, a std/convert call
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
        case .some(port) {
            chosen = port;
            present = true;
        }
        case .none {}
    }
    if not present {
        switch fallback {
            case .some(port) {
                chosen = port;
                present = true;
            }
            case .none {}
        }
    }
    let result: Branch(u16, void) = switch present {
        case true { .proceed(chosen) }
        case false { .stop(.{}) }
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
    io.print_line("picked");
};
"#;

/// The 1-based line of std/core.nl's declaration marked `@lang(.<item>)`, the line after the mark, R-401.
fn core_line_marked(item: &str) -> u64 {
    let core = RealFileSystem::new().read(&Path::new(STD_SOURCE_DIRECTORY).join("core.nl")).expect("std/core.nl reads");
    let core = String::from_utf8(core).expect("std/core.nl is UTF-8");
    let mark = format!("@lang(.{item})");
    let index = core.lines().position(|line| line.trim() == mark).expect("std/core.nl marks the item");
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
            "scope main;\n\nconst main := fn() {\n    io.print_line(\"picked\");\n};\n",
            "io.print_line",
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
        case .some(entry) if let .some(port) := entry.port and port > 1024 {
            result = port;
        }
        case _ {}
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
        case .circle(value) { value }
        case .point { 0 }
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
        case .circle(value) {
            return value;
        }
        case .point {}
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
        case .circle(value) { value }
        case .point { 0 }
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
        case .some(value) { value }
        case .none { 0 }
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
        case .some(value) { value }
        case .nothing { 0 }
        case .none { 0 }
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
        case .some(value) { .just(value) }
        case .none { .nothing }
    };
};

const to_option := fn(maybe: Maybe(u32)) -> ?u32 {
    return switch maybe {
        case .just(value) { .some(value) }
        case .nothing { .none }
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
        case .some(value) {
            return .just(value);
        }
        case .none {}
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
        "`T[N]`, `Array`, `Slice`, nesting and `.count` as std/core declares them",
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
