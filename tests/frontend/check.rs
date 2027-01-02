//! `nya check` over the simulated platform, a whole run: every independent error once, R-142, each known cascade one
//! diagnostic, R-380, `nya check release` and `cargo xtask ci` running it, R-144, what an error or a syntax error loses
//! and what it does not, and the frontend's time over a million lines, R-014. `check/` holds the tests of each part of
//! the checker; the helpers they share stand here, `nya run`'s among them.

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
mod contexts;
mod control;
mod conversions;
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
mod induced;
mod input;
mod integers;
mod literals;
mod loops;
mod names;
mod niches;
mod open_values;
mod operator_uses;
mod operators;
mod options;
mod patterns;
mod places;
mod range_variables;
mod reflection;
mod results;
mod scope_parameters;
mod scopes;
mod shaders;
mod shapes;
mod shifts;
mod show;
mod signatures;
mod slices;
mod string_switch;
mod strings;
mod tags;
mod tail_calls;
mod test_functions;
mod tuples;
mod types;
mod union_conversions;
mod uses;
mod values;
mod vectors;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::checkout::std_write;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Random, RealFileSystem, Seed, SeededTest,
    SimulatedConsole, SimulatedEnvironment, seeded_run, wall_time_clause_runs,
};

use crate::lines::line_of;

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

/// `nya check` over one source at `SOURCE_PATH` on a platform from seed 0.
fn check_source(source: &str) -> (u8, Vec<serde_json::Value>) {
    check_path(&platform_with_std(Seed(0)), SOURCE_PATH, source.as_bytes())
}

/// The line of a diagnostic's primary span.
fn primary_line(diagnostic: &serde_json::Value) -> Option<u64> {
    primary_span(diagnostic)["line"].as_u64()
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

/// The 1-based line and byte column of the first `needle` in `source`, R-140.
pub fn position(source: &[u8], needle: &str) -> (u64, u64) {
    let offset = source.windows(needle.len()).position(|window| window == needle.as_bytes()).expect("the needle is in");
    let line_start = source[..offset].iter().rposition(|byte| *byte == b'\n').map_or(0, |newline| newline + 1);
    let line = source[..offset].iter().filter(|byte| **byte == b'\n').count() + 1;
    (line as u64, (offset - line_start + 1) as u64)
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

/// The declarations, then `const main := fn() { <statements> };` after a blank line, each line ended by a newline.
pub fn with_main(declarations: &[&str], statements: &[&str]) -> String {
    let mut lines: Vec<&str> = declarations.to_vec();
    lines.extend(["", "const main := fn() {"]);
    lines.extend(statements);
    lines.push("};");
    lines.iter().flat_map(|line| [line, "\n"]).collect()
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

/// Where the shape tests write the programs they run, under the build's own directory.
const SHAPE_PROGRAM_DIRECTORY: &str = "target/frontend_tests/shapes";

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

/// `nya run -format json` over `source`, written as the program `name` on the real platform: the exit code and the
/// program's standard output.
fn shape_run(name: &str, source: &str) -> (u8, String) {
    shape_run_files(name, &[], source)
}

/// `shape_run` with `files`, each a file name and its text, written beside the program's `main.nl` first.
fn shape_run_files(name: &str, files: &[(&str, &str)], source: &str) -> (u8, String) {
    shape_run_arguments(name, files, &[], source)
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

/// `nya check` over `source`: the exit code and the diagnostic events.
fn container_check(source: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    (code, diagnostics)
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
