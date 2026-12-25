//! R-378: every stage and crate ships with its layout asserts, bench, gate, tests, fuzz target, spans, log events,
//! counters and dump, each named by its row of `benches/budgets.toml`, and every source file under `crates/` belongs
//! to a row.

#[path = "../benches/inputs.rs"]
mod inputs;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::checkout::std_write;
use harness::log::Level;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, RealFileSystem, Seed, SimulatedConsole, SimulatedEnvironment,
};
use harness::trace::{EventKind, SessionOptions, session_begin};

const BUDGETS_PATH: &str = "benches/budgets.toml";
const CRATES_PATH: &str = "crates";
const TARGETS_PATH: &str = "crates/fuzz/src/targets.rs";
const DUMP_SOURCE_PATH: &str = "examples/hello/main.nl";
const DUMP_SIMULATED_PATH: &str = "/project/main.nl";
const BENCH_PREFIX: &str = "compile_frontend::";
/// The header `bind`'s dump is over.
const DUMP_HEADER_PATH: &str = "/project/hello.h";
const DUMP_HEADER: &[u8] = b"#define HELLO_LIMIT 16\nint hello(const char *name);\n";
const SOURCE_EXTENSIONS: &[&str] = &["rs", "cpp", "h"];
const REGRESSION_DIVISOR: f64 = 1.11;
const WITHIN_BUDGET_DIVISOR: f64 = 1.09;
const REGRESSION_BUDGETS_PATH: &str = "target/checklist/budgets_regressed.toml";
const WITHIN_BUDGETS_PATH: &str = "target/checklist/budgets_within.toml";
const RATE_BUDGETS_PATH: &str = "target/checklist/budgets_rate.toml";
const STD_SIMULATED_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_SIMULATED_PATH: &str = "/toolchain";
/// The stages hello reaches, each a stage row and never an infrastructure one, PROJECT_SPEC, Week 4.
const HELLO_STAGES: &[&str] = &["lex", "parse", "load", "check", "codegen"];
const SYNTAX_PATH: &str = "crates/frontend/src/syntax.rs";
const STAGE_CRATES: &[&str] = &["crates/frontend/", "crates/backend/"];
const REFERENCE_CPU: &str = "AMD Ryzen 9 9950X3D, 16 cores, 32 threads";
const REFERENCE_MEMORY_GB: i64 = 64;
const P0_CPU_HOURS: i64 = 2;
/// The scratch trees `cargo xtask structure` runs over for salsa's fence: a clean one holding salsa's macros in the one
/// module they may stand in and a salsa type that is no macro elsewhere, and a planted one adding each other file with
/// one of salsa's macros, the last through a `use`.
const SALSA_FENCE_CLEAN: &str = "target/checklist/salsa_fence/clean";
const SALSA_FENCE_PLANTED: &str = "target/checklist/salsa_fence/planted";
const SALSA_FENCE_ALLOWED: &[(&str, &str)] = &[
    (
        "crates/frontend/src/database.rs",
        "#[salsa::input(singleton)]\npub struct Program {\n    pub files: Vec<u32>,\n}\n\n\
#[salsa::tracked]\npub fn file_count(db: &dyn salsa::Database, program: Program) -> usize {\n    program.files(db).len()\n}\n",
    ),
    ("crates/frontend/src/summary.rs", "pub fn summary_count(_db: &dyn salsa::Database) -> u32 {\n    0\n}\n"),
];
const SALSA_FENCE_PLANTED_FILES: &[(&str, &str)] = &[
    (
        "crates/frontend/src/check.rs",
        "#[salsa::tracked]\npub fn body_check(_db: &dyn salsa::Database) -> u32 {\n    0\n}\n",
    ),
    ("crates/frontend/src/resolve.rs", "#[salsa::interned]\npub struct OverloadKey<'db> {\n    pub name: String,\n}\n"),
    (
        "crates/lsp/src/language_server.rs",
        "#[salsa::db]\n#[derive(Clone, Default)]\npub struct Session {\n    storage: salsa::Storage<Self>,\n}\n",
    ),
    ("crates/cli/src/queries.rs", "#[salsa::input]\npub struct Input {\n    pub text: String,\n}\n"),
    (
        "crates/frontend/src/loader.rs",
        "use salsa::tracked;\n\n#[tracked]\npub fn file_parse(_db: &dyn salsa::Database) -> u32 {\n    0\n}\n",
    ),
];
/// The stage rows of R-014's frontend: lexing, parsing with the syntax-only fold, loading with name resolution, and a
/// file's declarations and signatures, `summary.rs`; each held to its instruction count by `cargo xtask bench --check`.
const FRONTEND_STAGES: &[&str] = &["lex", "parse", "load", "summary"];
/// The stage row of checking bodies, templates expanded, which R-014 budgets apart from the frontend, under 0.7 s.
const BODY_STAGE: &str = "check";
/// The lines of the generated corpus each R-014 row's bench input runs over, `nya develop corpus -lines 1000000`.
const CORPUS_LINES: u64 = 1_000_000;
const MUTANT_FILES: &[&str] = &["crates/frontend/src/check.rs", "crates/frontend/src/resolve.rs"];
const CI_PATH: &str = "xtask/src/ci.rs";
/// The call of the mutants step `cargo xtask ci full` makes, inside its block for that mode.
const CI_MUTANTS_STEP: &str = r#"self.step_xtask(&["mutants", "--check"])"#;
const CI_FULL_BLOCK: &str = "if self.mode == Mode::Full {";
/// The scratch trees `cargo xtask mutants --check` runs over: one crate `frontend` whose `check.rs` and `resolve.rs`
/// the row names, under a budget of no survivor; in the first a test kills every mutant of both, in the second
/// `check.rs`'s test asserts nothing, so its mutants survive.
const MUTANTS_KILLED: &str = "target/checklist/mutants/killed";
const MUTANTS_SURVIVING: &str = "target/checklist/mutants/surviving";
const MUTANTS_SCRATCH_FILES: &[(&str, &str)] = &[
    ("Cargo.toml", "[workspace]\nmembers = [\"crates/frontend\"]\nresolver = \"3\"\n"),
    ("crates/frontend/Cargo.toml", "[package]\nname = \"frontend\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"),
    ("crates/frontend/src/lib.rs", "pub mod check;\npub mod resolve;\n"),
    (
        "crates/frontend/src/resolve.rs",
        "pub fn triple(value: u32) -> u32 {\n    value * 3\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    \
fn triple_triples() {\n        assert_eq!(super::triple(5), 15);\n    }\n}\n",
    ),
    (
        "benches/budgets.toml",
        "[mutants.frontend]\nsurvivors = 0.0\nfiles = [\"crates/frontend/src/check.rs\", \"crates/frontend/src/resolve.rs\"]\n",
    ),
];
const MUTANTS_CHECK_KILLED: &str = "pub fn double(value: u32) -> u32 {\n    value * 2\n}\n\n#[cfg(test)]\nmod tests {\n    \
#[test]\n    fn double_doubles() {\n        assert_eq!(super::double(3), 6);\n    }\n}\n";
const MUTANTS_CHECK_SURVIVING: &str = "pub fn double(value: u32) -> u32 {\n    value * 2\n}\n\n#[cfg(test)]\nmod tests {\n    \
#[test]\n    fn double_runs() {\n        let _ = super::double(3);\n    }\n}\n";
const TOOL_VERSIONS: &[(&str, &str)] = &[
    ("tree_sitter", "0.26.9"),
    ("cargo_fuzz", "0.13.2"),
    ("cargo_mutants", "27.1.0"),
    ("valgrind", "3.25.1"),
    ("llvm", "23.1.7"),
];

fn budgets_read() -> toml::Table {
    let text = RealFileSystem::new().read(Path::new(BUDGETS_PATH)).expect("benches/budgets.toml reads");
    String::from_utf8(text).expect("budgets.toml is UTF-8").parse().expect("budgets.toml parses")
}

fn text_read(path: &Path) -> String {
    let bytes = RealFileSystem::new().read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
    String::from_utf8(bytes).unwrap_or_else(|_| panic!("{} is UTF-8", path.display()))
}

fn sources_collect(files: &dyn FileSystem, directory: &Path, sources: &mut Vec<PathBuf>) {
    for entry in files.read_dir(directory).unwrap_or_else(|error| panic!("{} lists: {error}", directory.display())) {
        if files.read_dir(&entry).is_ok() {
            sources_collect(files, &entry, sources);
        } else if entry.extension().is_some_and(|extension| SOURCE_EXTENSIONS.iter().any(|known| extension == *known)) {
            sources.push(entry);
        }
    }
}

/// Matches `*` within one path segment and `**` across any number of them.
fn glob_matches(pattern: &str, path: &str) -> bool {
    fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
            Some((segment, rest)) => path
                .split_first()
                .is_some_and(|(first, path_rest)| segment_match(segment, first) && segments_match(rest, path_rest)),
        }
    }
    fn segment_match(pattern: &str, segment: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == segment,
            Some((prefix, suffix)) => {
                segment.len() >= prefix.len() + suffix.len() && segment.starts_with(prefix) && segment.ends_with(suffix)
            }
        }
    }
    let pattern: Vec<&str> = pattern.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    segments_match(&pattern, &path)
}

/// A crate root holding no item but `//!` and module lines belongs to no row.
fn crate_root_is_empty(path: &str, text: &str) -> bool {
    let root = path.ends_with("/src/lib.rs") || path.ends_with("/src/main.rs");
    root && text.lines().map(str::trim).all(|line| {
        line.is_empty()
            || line.starts_with("//!")
            || (line.ends_with(';') && (line.starts_with("mod ") || line.starts_with("pub mod ")))
    })
}

fn strings(row: &toml::Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(toml::Value::as_array)
        .map(|values| values.iter().filter_map(toml::Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

fn input_find(bench: &str) -> Option<&'static inputs::Input> {
    let name = bench.strip_prefix(BENCH_PREFIX)?;
    inputs::INPUTS.iter().find(|input| input.name == name)
}

/// `tests/<file>.rs::<function>` or `tests/<dir>/<part>.rs::<function>` names an existing function.
fn test_function_exists(id: &str) -> bool {
    let Some((path, function)) = id.split_once("::") else { return false };
    let Ok(bytes) = RealFileSystem::new().read(Path::new(path)) else { return false };
    String::from_utf8_lossy(&bytes).contains(&format!("fn {function}("))
}

/// Each type stored as an array element, `Vec<Name>` of a type the file declares, has a `size_of::<Name>()` assert.
fn size_asserts_missing(text: &str) -> Vec<String> {
    let declared: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim_start().trim_start_matches("pub ").trim_start_matches("pub(crate) ");
            let rest = line.strip_prefix("struct ").or_else(|| line.strip_prefix("enum "))?;
            rest.split(|character: char| !character.is_alphanumeric() && character != '_').next()
        })
        .collect();
    declared
        .into_iter()
        .filter(|name| text.contains(&format!("Vec<{name}>")) && !text.contains(&format!("size_of::<{name}>()")))
        .map(str::to_owned)
        .collect()
}

/// The stage's dump under `-format json`, over a header for `bind`, which reads no nya, and over hello for any other:
/// its `dump` events.
fn dump_events(stage: &str) -> usize {
    let console = Arc::new(SimulatedConsole::new());
    let environment =
        SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_SIMULATED_PATH.to_owned())], 1);
    let platform = Platform {
        console: console.clone(),
        environment: Arc::new(environment),
        ..Platform::simulated(Seed(0), Faults::NONE)
    };
    std_write(platform.files.as_ref(), Path::new(STD_SIMULATED_PATH));
    let source = RealFileSystem::new().read(Path::new(DUMP_SOURCE_PATH)).expect("hello reads");
    platform.files.write(Path::new(DUMP_SIMULATED_PATH), &source).expect("the simulated file system writes");
    let (command, path) = if stage == "bind" { ("bind", DUMP_HEADER_PATH) } else { ("check", DUMP_SIMULATED_PATH) };
    platform.files.write(Path::new(DUMP_HEADER_PATH), DUMP_HEADER).expect("the simulated file system writes");
    let arguments: Vec<String> =
        [command, path, "-compiler_dump", stage, "-format", "json"].map(str::to_owned).to_vec();
    cli::run(&arguments, &platform);
    String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "dump")
        .count()
}

/// Runs the row's bench input once with tracing on and returns what of its probes, log events and counters is missing.
fn trace_names_missing(input: &inputs::Input, probes: &[String], logs: &[String], counters: &[String]) -> Vec<String> {
    let session = session_begin(SessionOptions {
        clock: Platform::simulated(Seed(0), Faults::NONE).clock,
        fault_probe: None,
        log_level: Level::Trace,
    });
    (input.run)();
    let trace = session.end();
    let found =
        |kind: EventKind, name: &str| trace.events.iter().any(|event| event.kind == kind && trace.name(event) == name);
    let mut missing = Vec::new();
    missing.extend(probes.iter().filter(|name| !found(EventKind::SpanBegin, name)).map(|name| format!("probe {name}")));
    missing.extend(logs.iter().filter(|name| !found(EventKind::Log, name)).map(|name| format!("log {name}")));
    missing
        .extend(counters.iter().filter(|name| !found(EventKind::Counter, name)).map(|name| format!("counter {name}")));
    missing
}

fn stage_row_check(name: &str, row: &toml::Value, targets: &str, problems: &mut Vec<String>) {
    let mut problem = |text: String| problems.push(format!("[stage.{name}] {text}"));
    let bench = row.get("bench").and_then(toml::Value::as_str).unwrap_or_default();
    let input = input_find(bench);
    if input.is_none() {
        problem(format!("bench {bench:?} names no function of benches/inputs.rs"));
    }
    let gate = row.get("gate").and_then(toml::Value::as_str).unwrap_or_default();
    if input_find(gate).is_none() {
        problem(format!("gate {gate:?} names no function of benches/inputs.rs"));
    }
    let budgets = ["instructions", "instructions_per_byte"];
    if budgets.iter().filter_map(|&key| row.get(key)).filter_map(toml::Value::as_integer).count() != 1 {
        problem("has no instructions budget".to_owned());
    }
    let fuzz = row.get("fuzz").and_then(toml::Value::as_str).unwrap_or_default();
    if fuzz.is_empty() || !targets.contains(&format!("pub fn {fuzz}(")) {
        problem(format!("fuzz {fuzz:?} is no target of {TARGETS_PATH}"));
    }
    let tests = row.get("tests");
    let unit = tests.and_then(|tests| tests.get("unit")).and_then(toml::Value::as_str).unwrap_or_default();
    let unit_has_tests = RealFileSystem::new()
        .read(Path::new(unit))
        .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains("#[cfg(test)]"));
    if !unit_has_tests {
        problem(format!("unit tests {unit:?} hold no #[cfg(test)] module"));
    }
    for kind in ["property", "simulation"] {
        let id = tests.and_then(|tests| tests.get(kind)).and_then(toml::Value::as_str).unwrap_or_default();
        if !test_function_exists(id) {
            problem(format!("{kind} test {id:?} does not exist"));
        }
    }
    let probes = strings(row, "probes");
    let logs = strings(row, "log");
    let counters = strings(row, "counters");
    for (kind, names) in [("probes", &probes), ("log", &logs), ("counters", &counters)] {
        if names.is_empty() {
            problem(format!("names no {kind}"));
        }
    }
    if let Some(input) = input {
        for missing in trace_names_missing(input, &probes, &logs, &counters) {
            problem(format!("{missing} is not in the trace of its bench input"));
        }
    }
    let dump = row.get("dump").and_then(toml::Value::as_str).unwrap_or_default();
    if dump.is_empty() || dump_events(dump) == 0 {
        problem(format!("dump {dump:?} gives no dump event"));
    }
    stored_types_check(&RealFileSystem::new(), &strings(row, "sources"), &mut problem);
}

/// Every file the globs `sources` match holds a size assert for each type it stores in an array, and each glob matches
/// a file.
fn stored_types_check(files: &dyn FileSystem, sources: &[String], problem: &mut dyn FnMut(String)) {
    let mut paths = Vec::new();
    sources_collect(files, Path::new(CRATES_PATH), &mut paths);
    for pattern in sources {
        let mut matched = false;
        for path in paths.iter().filter(|path| glob_matches(pattern, &path.to_string_lossy())) {
            matched = true;
            let path = path.to_string_lossy();
            let bytes = files.read(Path::new(path.as_ref())).unwrap_or_else(|error| panic!("{path} reads: {error}"));
            for name in size_asserts_missing(&String::from_utf8_lossy(&bytes)) {
                problem(format!("{path} stores {name} in an array without a const size assert"));
            }
        }
        if !matched {
            problem(format!("its source {pattern} matches no file to read"));
        }
    }
}

/// A glob is read like a path: a type stored without its assert in a file it matches is found, and so is a glob that
/// matches nothing.
#[test]
fn stored_types_are_checked_in_every_file_a_glob_matches() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let files = platform.files.as_ref();
    let asserted = "struct Row(u32);\nconst _: () = assert!(size_of::<Row>() == 4);\nfn rows() -> Vec<Row> {}\n";
    for (path, text) in [
        ("crates/frontend/src/check.rs", asserted),
        ("crates/frontend/src/check/deep/part.rs", "pub(crate) struct Bare(u32);\nfn bares() -> Vec<Bare> {}\n"),
    ] {
        files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let problems_of = |pattern: &str| {
        let mut problems = Vec::new();
        stored_types_check(files, &[pattern.to_owned()], &mut |text| problems.push(text));
        problems
    };
    assert_eq!(problems_of("crates/frontend/src/check.rs"), [""; 0]);
    let missing = "crates/frontend/src/check/deep/part.rs stores Bare in an array without a const size assert";
    assert_eq!(problems_of("crates/frontend/src/check/**"), [missing]);
    let unmatched = "its source crates/frontend/src/lower/** matches no file to read";
    assert_eq!(problems_of("crates/frontend/src/lower/**"), [unmatched]);
}

fn infrastructure_row_check(name: &str, row: &toml::Value, problems: &mut Vec<String>) {
    let bench = row.get("bench").and_then(toml::Value::as_str).unwrap_or_default();
    if input_find(bench).is_none() {
        problems.push(format!("[stage.{name}] bench {bench:?} names no function of benches/inputs.rs"));
    }
    let tests = strings(row, "tests");
    if tests.is_empty() {
        problems.push(format!("[stage.{name}] names no tests"));
    }
    for test in tests {
        let path = test.split_once("::").map_or(test.as_str(), |(path, _)| path);
        let exists = RealFileSystem::new().exists(Path::new(path));
        if !exists || (test.contains("::") && !test_function_exists(&test)) {
            problems.push(format!("[stage.{name}] test {test:?} does not exist"));
        }
    }
}

#[test]
fn r378_checklist_passes_over_every_crate() {
    let budgets = budgets_read();
    let stages = budgets.get("stage").and_then(toml::Value::as_table).expect("budgets.toml has [stage] rows");
    let targets = text_read(Path::new(TARGETS_PATH));
    let mut sources = Vec::new();
    sources_collect(&RealFileSystem::new(), Path::new(CRATES_PATH), &mut sources);
    let mut problems = Vec::new();
    let mut crates_with_row: Vec<String> = Vec::new();
    for source in &sources {
        let path = source.to_string_lossy().into_owned();
        let in_row =
            stages.values().any(|row| strings(row, "sources").iter().any(|pattern| glob_matches(pattern, &path)));
        let crate_name = path.split('/').nth(1).unwrap_or_default().to_owned();
        if in_row {
            crates_with_row.push(crate_name);
        } else if !crate_root_is_empty(&path, &text_read(source)) {
            problems.push(format!("{path} belongs to no row of {BUDGETS_PATH}"));
        }
    }
    for source in &sources {
        let path = source.to_string_lossy().into_owned();
        let crate_name = path.split('/').nth(1).unwrap_or_default();
        if !crates_with_row.iter().any(|name| name == crate_name) && !crate_root_is_empty(&path, &text_read(source)) {
            problems.push(format!("{path} holds code in a crate with no row"));
        }
    }
    for (name, row) in stages {
        for pattern in strings(row, "sources") {
            if !sources.iter().any(|source| glob_matches(&pattern, &source.to_string_lossy())) {
                problems.push(format!("[stage.{name}] source {pattern} matches no file"));
            }
        }
        if row.get("infrastructure").and_then(toml::Value::as_bool).unwrap_or(false) {
            infrastructure_row_check(name, row, &mut problems);
        } else {
            stage_row_check(name, row, &targets, &mut problems);
        }
    }
    for stage in HELLO_STAGES {
        let row = stages.get(*stage);
        let infrastructure = row.and_then(|row| row.get("infrastructure")).and_then(toml::Value::as_bool);
        if row.is_none() || infrastructure == Some(true) {
            problems.push(format!("[stage.{stage}] is not a stage row"));
        }
    }
    for stage in ["lex", "parse"] {
        let sources = stages.get(stage).map(|row| strings(row, "sources")).unwrap_or_default();
        if !sources.iter().any(|path| path == SYNTAX_PATH) {
            problems.push(format!("[stage.{stage}] does not name {SYNTAX_PATH}"));
        }
    }
    for (name, row) in stages {
        if !row.get("infrastructure").and_then(toml::Value::as_bool).unwrap_or(false) {
            continue;
        }
        for pattern in strings(row, "sources") {
            if STAGE_CRATES.iter().any(|stage_crate| pattern.starts_with(stage_crate)) {
                problems.push(format!("[stage.{name}] is infrastructure but names the stage source {pattern}"));
            }
        }
    }
    for infrastructure in ["harness", "driver", "generator"] {
        let row = stages.get(infrastructure);
        if !row.and_then(|row| row.get("infrastructure")).and_then(toml::Value::as_bool).unwrap_or(false) {
            problems.push(format!("[stage.{infrastructure}] is not an infrastructure row"));
        }
    }
    assert!(problems.is_empty(), "the R-378 checklist fails:\n{}", problems.join("\n"));
}

fn cargo_run(platform: &Platform, arguments: &[&str]) -> harness::sim::ProcessOutput {
    let cargo = platform.environment.variable("CARGO").expect("cargo test sets CARGO");
    platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from(cargo),
            arguments: arguments.iter().map(|argument| (*argument).to_owned()).collect(),
            directory: None,
            environment: Vec::new(),
        })
        .expect("cargo runs")
}

#[test]
fn r378_bench_check_fails_planted_regression() {
    let platform = Platform::real();
    let measured = cargo_run(&platform, &["xtask", "bench"]);
    assert_eq!(measured.code, Some(0), "cargo xtask bench: {}", String::from_utf8_lossy(&measured.stderr));
    let measured = String::from_utf8_lossy(&measured.stdout).into_owned();
    let lex_line: Vec<&str> = measured
        .lines()
        .find_map(|line| line.strip_prefix("bench lex instructions "))
        .expect("cargo xtask bench reports `bench lex instructions <count> wall_ns <ns>`")
        .split_whitespace()
        .collect();
    let lex_instructions: f64 = lex_line[0].parse().expect("the count is a number");
    let wall_reported =
        lex_line.get(1) == Some(&"wall_ns") && lex_line.get(2).is_some_and(|wall| wall.parse::<u64>().is_ok());
    assert!(wall_reported, "the wall time is reported beside the count: {lex_line:?}");
    let within_path = budgets_lex_scaled(&platform, lex_instructions, WITHIN_BUDGET_DIVISOR, WITHIN_BUDGETS_PATH);
    let within = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", &within_path]);
    let within_stdout = String::from_utf8_lossy(&within.stdout).into_owned();
    assert_eq!(within.code, Some(0), "a count 9% over its budget passes: {within_stdout}");
    assert!(!within_stdout.contains("ci: FAIL bench"), "a count 9% over its budget passes: {within_stdout}");
    let regressed_path = budgets_lex_scaled(&platform, lex_instructions, REGRESSION_DIVISOR, REGRESSION_BUDGETS_PATH);
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", &regressed_path]);
    assert_ne!(checked.code, Some(0), "a 10% regression passes the bench check");
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    let failures: Vec<&str> = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).collect();
    assert_eq!(failures.len(), 1, "one bench failure line, got: {failures:?}");
    assert!(failures[0].contains("lex"), "the failure names the lex row: {}", failures[0]);
}

/// The rows of `[stage]` budgeted per byte.
const ROWS_PER_BYTE: &[&str] = &["outline", "query"];

/// The planted regression in the rows budgeted per byte: each fails under a rate 10% below what it measures and passes
/// under one 9% below. A rate is a whole number, so the first is rounded down and the second up.
#[test]
fn bench_check_fails_a_planted_regression_of_a_row_per_byte() {
    let platform = Platform::real();
    let measured = cargo_run(&platform, &["xtask", "bench"]);
    let stderr = String::from_utf8_lossy(&measured.stderr);
    let code = measured.code;
    let measured = String::from_utf8_lossy(&measured.stdout).into_owned();
    assert_eq!(code, Some(0), "cargo xtask bench: {measured}{stderr}");
    let rate_measured = |name: &str| {
        let line = measured.lines().find_map(|line| line.strip_prefix(&format!("bench {name} instructions ")));
        let count = line.and_then(|line| line.split_whitespace().next()).expect("cargo xtask bench reports the row");
        let count: f64 = count.parse().expect("the count is a number");
        let input = input_find(&format!("compile_frontend::{name}")).expect("the row names an input");
        let bytes = inputs::bytes_read(input).expect("the input says how many bytes it reads");
        #[expect(clippy::cast_precision_loss, reason = "the bytes of std/ are far under 2^52")]
        let rate = count / bytes as f64;
        rate
    };
    let check_run = |divisor: f64, rounded: fn(f64) -> f64| {
        let mut budgets = budgets_read();
        for name in ROWS_PER_BYTE {
            #[expect(clippy::cast_possible_truncation, reason = "a rate fits an i64")]
            let planted = toml::Value::Integer(rounded(rate_measured(name) / divisor) as i64);
            let row = budgets.get_mut("stage").and_then(|stages| stages.get_mut(name));
            let row = row.and_then(toml::Value::as_table_mut).expect("budgets.toml has the row");
            assert!(row.insert("instructions_per_byte".to_owned(), planted).is_some(), "{name} is budgeted per byte");
        }
        let text = toml::to_string(&budgets).expect("budgets serialize");
        platform.files.write(Path::new(RATE_BUDGETS_PATH), text.as_bytes()).expect("the copy writes");
        let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", RATE_BUDGETS_PATH]);
        let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
        let failures = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).map(str::to_owned);
        (checked.code, failures.collect::<Vec<_>>())
    };
    assert_eq!(check_run(WITHIN_BUDGET_DIVISOR, f64::ceil), (Some(0), Vec::new()), "a count 9% over its rate passes");
    let (code, regressed) = check_run(REGRESSION_DIVISOR, f64::floor);
    assert_ne!(code, Some(0), "a 10% regression passes the bench check");
    assert_eq!(regressed.len(), ROWS_PER_BYTE.len(), "one bench failure line a row, got: {regressed:?}");
    for name in ROWS_PER_BYTE {
        let failure = format!("ci: FAIL bench {name} ");
        assert!(regressed.iter().any(|line| line.starts_with(&failure)), "a failure names {name}: {regressed:?}");
    }
}

/// The benches as cargo compiles them: the name of each executable, and the files whose edit compiles one again.
struct BenchBuild {
    executables: Vec<String>,
    watched: Vec<String>,
}

/// Compiles every bench and reads what cargo watches from its own files, not by an edit of the tree: the dependencies
/// rustc wrote beside each output, and the paths each build script printed.
fn benches_build(platform: &Platform) -> BenchBuild {
    let compiled = cargo_run(platform, &["bench", "--locked", "--benches", "--no-run", "--message-format", "json"]);
    assert_eq!(compiled.code, Some(0), "cargo bench --no-run: {}", String::from_utf8_lossy(&compiled.stderr));
    let mut build = BenchBuild { executables: Vec::new(), watched: Vec::new() };
    for line in String::from_utf8_lossy(&compiled.stdout).lines() {
        let message: serde_json::Value = serde_json::from_str(line).expect("cargo writes JSON lines");
        // A package of the registry is locked to its version, so no edit reaches it.
        if !message["package_id"].as_str().unwrap_or_default().starts_with("path+") {
            continue;
        }
        if let Some(directory) = message["out_dir"].as_str() {
            let printed = text_read(&Path::new(directory).with_file_name("run").join("stdout"));
            let paths = printed.lines().filter_map(|line| line.split_once("rerun-if-changed="));
            build.watched.extend(paths.map(|(_, path)| path.to_owned()));
        }
        if message["executable"].is_string() {
            build.executables.push(message["target"]["name"].as_str().expect("an artifact has a name").to_owned());
        }
        for output in message["filenames"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str) {
            let output = Path::new(output);
            let stem = output.file_stem().and_then(|stem| stem.to_str()).expect("an output has a name");
            let dependencies = output.with_file_name(format!("{}.d", stem.strip_prefix("lib").unwrap_or(stem)));
            if output.extension().is_none_or(|extension| extension == "rlib") && dependencies.exists() {
                let listed = text_read(&dependencies);
                build.watched.extend(listed.split_whitespace().map(str::to_owned));
            }
        }
    }
    build
}

/// Only the `nya` executable records the commit and the state of the tree, so a commit or an edit of a document leaves
/// every bench executable, and with it every kept count, as it is.
#[test]
fn an_edit_of_a_document_compiles_no_bench_again() {
    let platform = Platform::real();
    let BenchBuild { executables, watched } = benches_build(&platform);
    for bench in ["compile_frontend", "compile_frontend_ir", "hot_reload", "hot_reload_ir"] {
        assert!(executables.iter().any(|name| name == bench), "{bench} is compiled: {executables:?}");
    }
    for source in ["benches/compile_frontend.rs", "crates/frontend/src/lib.rs", "src/signal.c"] {
        assert!(watched.iter().any(|path| path == source), "cargo watches {source}: {watched:?}");
    }
    let root = platform.environment.current_directory().expect("the test knows its directory");
    let documents = root.join("docs");
    for path in &watched {
        let path = root.join(path);
        assert!(!path.starts_with(&documents), "a document compiles a bench again: {}", path.display());
        assert!(!documents.starts_with(&path), "an edit below {} compiles a bench again", path.display());
    }
    // The commit reaches a build through that package's build script alone.
    let nya =
        cargo_run(&platform, &["tree", "--locked", "--package", "nya-tests", "--edges", "all", "--prefix", "none"]);
    assert_eq!(nya.code, Some(0), "cargo tree: {}", String::from_utf8_lossy(&nya.stderr));
    let packages = String::from_utf8_lossy(&nya.stdout).into_owned();
    assert!(packages.lines().any(|line| line.starts_with("cli v")), "the benches link the cli library: {packages}");
    assert!(!packages.lines().any(|line| line.starts_with("nya v")), "a bench depends on the package of the stamp");
}

/// A copy of the budgets with the lex row's budget at the measured count over `divisor`; its path.
fn budgets_lex_scaled(platform: &Platform, measured: f64, divisor: f64, path: &str) -> String {
    let mut budgets = budgets_read();
    let lex = budgets
        .get_mut("stage")
        .and_then(|stages| stages.get_mut("lex"))
        .and_then(toml::Value::as_table_mut)
        .expect("budgets.toml has [stage.lex]");
    #[expect(clippy::cast_possible_truncation, reason = "an instruction count fits an i64")]
    let scaled = (measured / divisor) as i64;
    lex.insert("instructions".to_owned(), toml::Value::Integer(scaled));
    let text = toml::to_string(&budgets).expect("budgets serialize");
    platform.files.write(Path::new(path), text.as_bytes()).expect("the copy writes");
    path.to_owned()
}

#[test]
fn r378_budgets_name_reference_machine_and_tools() {
    let budgets = budgets_read();
    let machine = budgets.get("reference_machine").expect("budgets.toml has [reference_machine]");
    assert_eq!(machine.get("cpu").and_then(toml::Value::as_str), Some(REFERENCE_CPU));
    assert_eq!(machine.get("memory_gb").and_then(toml::Value::as_integer), Some(REFERENCE_MEMORY_GB));
    let cpu_hours = budgets.get("gate").and_then(|gate| gate.get("P0")).and_then(|p0| p0.get("cpu_hours"));
    assert_eq!(cpu_hours.and_then(toml::Value::as_integer), Some(P0_CPU_HOURS));
    let tools = budgets.get("tools").expect("budgets.toml has [tools]");
    for (tool, version) in TOOL_VERSIONS {
        assert_eq!(tools.get(*tool).and_then(toml::Value::as_str), Some(*version), "tool {tool}");
    }
}

/// The test file `cargo xtask structure` asks of a source under `crates/`, `tests/<crate>/<part>.rs`.
fn test_mirror(source: &str) -> String {
    let (crate_name, part) = source
        .strip_prefix("crates/")
        .and_then(|path| path.split_once("/src/"))
        .expect("a planted source sits under crates/<crate>/src/");
    format!("tests/{crate_name}/{part}")
}

/// `cargo xtask structure` over the tree at `root`, its working directory: the exit code and its `ci: FAIL` lines.
fn structure_failures(platform: &Platform, root: &str) -> (Option<i32>, Vec<String>) {
    let repository = platform.environment.current_directory().expect("the test knows its directory");
    let manifest = repository.join("Cargo.toml").to_string_lossy().into_owned();
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from(platform.environment.variable("CARGO").expect("cargo test sets CARGO")),
            arguments: ["run", "--quiet", "--manifest-path", &manifest, "--package", "xtask", "--", "structure"]
                .map(str::to_owned)
                .to_vec(),
            directory: Some(repository.join(root)),
            environment: Vec::new(),
        })
        .expect("cargo runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    (output.code, stdout.lines().filter(|line| line.starts_with("ci: FAIL")).map(str::to_owned).collect())
}

#[test]
fn r003_salsa_macros_only_in_the_database_module() {
    let platform = Platform::real();
    let files = RealFileSystem::new();
    for (root, planted) in [(SALSA_FENCE_CLEAN, &[][..]), (SALSA_FENCE_PLANTED, SALSA_FENCE_PLANTED_FILES)] {
        for (path, text) in SALSA_FENCE_ALLOWED.iter().chain(planted) {
            files.write(&Path::new(root).join(path), text.as_bytes()).expect("the planted source writes");
            files.write(&Path::new(root).join(test_mirror(path)), b"").expect("its test mirror writes");
        }
    }
    let (code, failures) = structure_failures(&platform, SALSA_FENCE_CLEAN);
    assert_eq!((code, failures.as_slice()), (Some(0), &[][..]), "salsa's macros in database.rs alone pass");
    let (code, failures) = structure_failures(&platform, SALSA_FENCE_PLANTED);
    assert_ne!(code, Some(0), "salsa's macros outside database.rs fail the structure check: {failures:?}");
    assert_eq!(failures.len(), SALSA_FENCE_PLANTED_FILES.len(), "one failure per planted file: {failures:?}");
    for (path, _) in SALSA_FENCE_PLANTED_FILES {
        let prefix = format!("ci: FAIL structure {path}");
        let named = failures.iter().filter(|line| line.starts_with(&prefix) && line.contains("salsa")).count();
        assert_eq!(named, 1, "one failure names {path} and salsa: {failures:?}");
    }
}

/// Each of `stages` is a stage row of `benches/budgets.toml` with an instruction budget, whose bench input, named by
/// the input after the bench file's `<file>::`, runs over the 1M-line generated corpus, and `cargo xtask bench --check`
/// holds every budget and prints each row's count.
fn stages_held_over_the_corpus(stages: &[&str]) {
    let budgets = budgets_read();
    let rows = budgets.get("stage").and_then(toml::Value::as_table).expect("budgets.toml has [stage] rows");
    for stage in stages {
        let row = rows.get(*stage).unwrap_or_else(|| panic!("budgets.toml has [stage.{stage}]"));
        let infrastructure = row.get("infrastructure").and_then(toml::Value::as_bool).unwrap_or(false);
        assert!(!infrastructure, "[stage.{stage}] is a stage row");
        let budget = row.get("instructions").and_then(toml::Value::as_integer);
        assert!(
            budget.is_some_and(|budget| budget > 0),
            "[stage.{stage}] has a measured instruction budget: {budget:?}"
        );
        let bench = row.get("bench").and_then(toml::Value::as_str).unwrap_or_default();
        let name = bench.split_once("::").map_or(bench, |(_, name)| name);
        let input = inputs::INPUTS.iter().find(|input| input.name == name);
        let items = input.map(|input| input.items);
        assert_eq!(items, Some(CORPUS_LINES), "[stage.{stage}]'s bench {bench:?} runs over the 1M-line corpus");
    }
    let platform = Platform::real();
    // Named, the budgets are compared with and never written: a test leaves the tracked tree as it is.
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", BUDGETS_PATH]);
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    assert_eq!(checked.code, Some(0), "cargo xtask bench --check holds every budget:\n{stdout}");
    for stage in stages {
        let prefix = format!("bench {stage} instructions ");
        assert!(
            stdout.lines().any(|line| line.starts_with(&prefix)),
            "the {stage} row is held to its count:\n{stdout}"
        );
    }
}

#[test]
fn r014_frontend_stages_held_to_instruction_counts() {
    stages_held_over_the_corpus(FRONTEND_STAGES);
}

/// The body check's 0.7 s at 1M lines on one core, R-014, held per change by its row's instruction count over the
/// corpus at P1b's mix, `benches/compile_body`; its wall time is the reference-machine clause of
/// `tests/frontend/check.rs`.
#[test]
fn r014_body_check_held_to_its_instruction_count() {
    stages_held_over_the_corpus(&[BODY_STAGE]);
}

/// `cargo xtask mutants --check` over the tree at `root`, its working directory: the exit code and its `ci: FAIL`
/// lines.
fn mutants_failures(platform: &Platform, root: &str) -> (Option<i32>, Vec<String>) {
    let repository = platform.environment.current_directory().expect("the test knows its directory");
    let manifest = repository.join("Cargo.toml").to_string_lossy().into_owned();
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from(platform.environment.variable("CARGO").expect("cargo test sets CARGO")),
            arguments: [
                "run",
                "--quiet",
                "--manifest-path",
                &manifest,
                "--package",
                "xtask",
                "--",
                "mutants",
                "--check",
            ]
            .map(str::to_owned)
            .to_vec(),
            directory: Some(repository.join(root)),
            environment: Vec::new(),
        })
        .expect("cargo runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    (output.code, stdout.lines().filter(|line| line.starts_with("ci: FAIL")).map(str::to_owned).collect())
}

/// PROJECT_SPEC, Development: `cargo-mutants` runs in `cargo xtask ci full` over the checker and resolver, and each
/// crate's surviving mutant share is a budget that may not rise. The row records the share and names the two files,
/// `cargo xtask ci full` calls the step, and the step passes a tree whose mutants all die and fails one whose share
/// rises past its budget with one `ci: FAIL mutants` line naming the crate.
#[test]
fn r346_ci_full_fails_a_surviving_mutant_share_over_its_budget() {
    let budgets = budgets_read();
    let row = budgets.get("mutants").and_then(|mutants| mutants.get("frontend"));
    let survivors = row
        .and_then(|frontend| frontend.get("survivors"))
        .and_then(toml::Value::as_float)
        .expect("budgets.toml records [mutants.frontend] survivors");
    assert!((0.0..=1.0).contains(&survivors), "the surviving share {survivors} is a share");
    let files: Vec<&str> = row
        .and_then(|frontend| frontend.get("files"))
        .and_then(toml::Value::as_array)
        .map(|files| files.iter().filter_map(toml::Value::as_str).collect())
        .unwrap_or_default();
    for file in MUTANT_FILES {
        assert!(files.contains(file), "[mutants.frontend] names {file}, the checker and the resolver: {files:?}");
    }
    let platform = Platform::real();
    let commands = cargo_run(&platform, &["xtask", "commands"]);
    let commands = String::from_utf8_lossy(&commands.stdout).into_owned();
    assert!(commands.lines().any(|line| line == "mutants"), "cargo xtask lists `mutants`:\n{commands}");
    let ci = String::from_utf8(RealFileSystem::new().read(Path::new(CI_PATH)).expect("ci reads")).expect("ci is text");
    let full = ci.find(CI_FULL_BLOCK).map(|start| &ci[start..]).expect("ci has its full block");
    let full = &full[..full.find("\n        }\n").unwrap_or(full.len())];
    assert!(full.contains(CI_MUTANTS_STEP), "the gate's full mode runs `{CI_MUTANTS_STEP}`:\n{full}");
    let files = RealFileSystem::new();
    for (root, check) in [(MUTANTS_KILLED, MUTANTS_CHECK_KILLED), (MUTANTS_SURVIVING, MUTANTS_CHECK_SURVIVING)] {
        let check_file = ("crates/frontend/src/check.rs", check);
        for (path, text) in MUTANTS_SCRATCH_FILES.iter().chain([&check_file]) {
            files.write(&Path::new(root).join(path), text.as_bytes()).expect("the scratch source writes");
        }
    }
    let (code, failures) = mutants_failures(&platform, MUTANTS_KILLED);
    assert_eq!((code, failures.as_slice()), (Some(0), &[][..]), "a tree whose mutants all die passes");
    let (code, failures) = mutants_failures(&platform, MUTANTS_SURVIVING);
    assert_ne!(code, Some(0), "a surviving share over its budget fails the mutants step: {failures:?}");
    assert_eq!(failures.len(), 1, "one failure line: {failures:?}");
    assert!(
        failures[0].starts_with("ci: FAIL mutants ") && failures[0].contains("frontend"),
        "the failure is the mutants step's and names the crate: {failures:?}"
    );
}

const SALSA_DATABASE_PATH: &str = "crates/frontend/src/database.rs";
/// A `database.rs` as R-003 asks: an input, an interned kind declared immortal, `file_parse` under the one LRU, and a
/// query without one.
const SALSA_DATABASE: &str = "#[salsa::input]\npub struct SourceFile {\n    pub text: String,\n}\n\n\
     #[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = NameId)]\npub struct Name {\n    \
     #[returns(copy)]\n    pub text: u32,\n}\n\n#[salsa::tracked(returns(clone), lru = 1)]\n\
     fn file_parse(db: &dyn salsa::Database, file: SourceFile) -> usize {\n    file.text(db).len()\n}\n\n\
     #[salsa::tracked]\nfn file_summary(db: &dyn salsa::Database, file: SourceFile) -> usize {\n    \
     file_parse(db, file)\n}\n";
/// Each test file a planted source of `crates/` needs, `tests/<crate>/<part>.rs`.
const SALSA_MIRRORS: &[(&str, &str)] = &[
    ("tests/frontend/database.rs", "//! The queries.\n"),
    ("tests/frontend/check.rs", "//! The checker.\n"),
    ("tests/frontend/resolve.rs", "//! The resolver.\n"),
];
/// salsa's macros outside `database.rs`, one per file, each a failure of `cargo xtask structure`; the interned kind is
/// declared immortal, so the fence is the one rule it breaks.
const SALSA_PLANTED: &[(&str, &str)] = &[
    (
        "crates/frontend/src/check.rs",
        "#[salsa::tracked]\nfn body_length(db: &dyn salsa::Database, text: String) -> usize {\n    text.len()\n}\n",
    ),
    (
        "crates/frontend/src/resolve.rs",
        "#[salsa::interned(revisions = usize::MAX)]\npub struct Candidate {\n    pub name: String,\n}\n",
    ),
];
/// Interned kinds salsa may collect, one without `revisions` and one keeping salsa's default of 3, each a failure.
const SALSA_MORTAL_KINDS: &str = "\n#[salsa::interned(unsafe(no_lifetime), id = TypeId)]\npub struct Type {\n    \
     #[returns(copy)]\n    pub index: u32,\n}\n\n#[salsa::interned(unsafe(no_lifetime), revisions = 3, id = InstanceId)]\n\
     pub struct Instance {\n    #[returns(copy)]\n    pub index: u32,\n}\n";
/// A query on the hot path under an LRU besides `file_parse`, a failure.
const SALSA_HOT_LRU: &str = "\n#[salsa::tracked(returns(clone), lru = 64)]\n\
     fn body_check(db: &dyn salsa::Database, file: SourceFile) -> usize {\n    file_summary(db, file)\n}\n";

/// Writes `files` and the mirrors their sources need under `root`, and runs `cargo xtask structure` with `root` as its
/// working directory, so it checks the tree there: its exit code and its `ci: FAIL structure` lines.
fn structure_tree_run(platform: &Platform, root: &str, files: &[(&str, &str)]) -> (Option<i32>, Vec<String>) {
    for (path, text) in SALSA_MIRRORS.iter().chain(files) {
        platform.files.write(&Path::new(root).join(path), text.as_bytes()).expect("the tree writes");
    }
    let cargo = platform.environment.variable("CARGO").expect("cargo test sets CARGO");
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from(cargo),
            arguments: ["xtask", "structure"].map(str::to_owned).to_vec(),
            directory: Some(PathBuf::from(root)),
            environment: Vec::new(),
        })
        .expect("cargo runs");
    let failures = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.starts_with("ci: FAIL structure "))
        .map(str::to_owned)
        .collect();
    (output.code, failures)
}

/// A clean tree of `clean` passes `cargo xtask structure`, and the planted one fails once per planted violation, each
/// failure naming its file.
fn structure_finds(name: &str, clean: &[(&str, &str)], planted: &[(&str, &str)], named: &[&str]) {
    let platform = Platform::real();
    let (code, failures) = structure_tree_run(&platform, &format!("target/checklist/{name}/clean"), clean);
    assert_eq!((code, failures.len()), (Some(0), 0), "the clean tree passes: {failures:?}");
    let (code, failures) = structure_tree_run(&platform, &format!("target/checklist/{name}/planted"), planted);
    assert_ne!(code, Some(0), "the planted tree passes");
    assert_eq!(failures.len(), named.len(), "one failure per planted violation: {failures:?}");
    for path in named {
        let prefix = format!("ci: FAIL structure {path}");
        let expected = named.iter().filter(|other| *other == path).count();
        let found = failures.iter().filter(|line| line.starts_with(&prefix)).count();
        assert_eq!(found, expected, "{expected} failures name {path}: {failures:?}");
    }
}

#[test]
fn r003_structure_finds_salsa_macros_only_in_database_rs() {
    let clean = [(SALSA_DATABASE_PATH, SALSA_DATABASE)];
    let planted: Vec<(&str, &str)> = clean.iter().chain(SALSA_PLANTED).copied().collect();
    let named: Vec<&str> = SALSA_PLANTED.iter().map(|(path, _)| *path).collect();
    structure_finds("salsa_fence", &clean, &planted, &named);
}

#[test]
fn r003_structure_finds_every_interned_kind_declared_immortal() {
    let mortal = format!("{SALSA_DATABASE}{SALSA_MORTAL_KINDS}");
    let planted = [(SALSA_DATABASE_PATH, mortal.as_str())];
    structure_finds("salsa_interned", &[(SALSA_DATABASE_PATH, SALSA_DATABASE)], &planted, &[SALSA_DATABASE_PATH; 2]);
}

#[test]
fn r003_structure_finds_lru_only_on_file_parse() {
    let hot = format!("{SALSA_DATABASE}{SALSA_HOT_LRU}");
    let planted = [(SALSA_DATABASE_PATH, hot.as_str())];
    structure_finds("salsa_lru", &[(SALSA_DATABASE_PATH, SALSA_DATABASE)], &planted, &[SALSA_DATABASE_PATH]);
}

/// A source and manifests naming an LLVM crate outside `crates/nya_native`, each a failure of `cargo xtask structure`:
/// `llvm_sys` in a source, and `inkwell` under another name, as a crate's dependency and as the workspace's pin, which
/// would let a crate take it by `workspace = true` with nothing naming LLVM; the workspace is no root `Cargo.toml`,
/// which the `cargo` that runs the check in the tree would read as its own.
const LLVM_PLANTED: &[(&str, &str)] = &[
    ("crates/Cargo.toml", "[workspace.dependencies]\nbinding = { package = \"inkwell\", version = \"=0.11.0\" }\n"),
    ("crates/harness/Cargo.toml", "[package]\nname = \"harness\"\n\n[dependencies]\nbinding.workspace = true\n"),
    ("crates/frontend/src/check.rs", "pub fn version() -> u32 {\n    llvm_sys::core::VERSION\n}\n"),
    (
        "crates/frontend/Cargo.toml",
        "[package]\nname = \"frontend\"\n\n[dependencies]\n\
         engine = { package = \"inkwell\", version = \"=0.11.0\" }\n",
    ),
];
/// What `crates/nya_native` may hold, none a failure.
const LLVM_ALLOWED: &[(&str, &str)] = &[
    ("crates/nya_native/src/lib.rs", "pub use inkwell::context::Context;\n"),
    (
        "crates/nya_native/Cargo.toml",
        "[package]\nname = \"nya_native\"\n\n[dependencies]\ninkwell.workspace = true\nllvm-sys = \"=231.0.6\"\n",
    ),
];

#[test]
fn structure_finds_llvm_crates_only_in_nya_native() {
    let planted: Vec<(&str, &str)> = LLVM_ALLOWED.iter().chain(LLVM_PLANTED).copied().collect();
    // The workspace's pin is the failure; the crate taking it by `workspace = true` names no LLVM crate itself.
    let named: Vec<&str> =
        LLVM_PLANTED.iter().map(|(path, _)| *path).filter(|path| *path != "crates/harness/Cargo.toml").collect();
    structure_finds("llvm_fence", LLVM_ALLOWED, &planted, &named);
}

const LLVM_PREFIX_VARIABLE: &str = "LLVM_SYS_231_PREFIX";
const LLVM_RULE_DIRECTORY: &str = "target/checklist/llvm_rule";

/// The LLVM version rule of COMPILER_SPEC, Dependencies, R-069: `crates/nya_native/build.rs`, compiled as cargo would
/// and run alone, passes the devenv's prefix and stops with the spec's line on another point release, on a prefix
/// without `llvm-config` and without a prefix, and never reads the `llvm-config` a `PATH` offers.
#[test]
fn llvm_build_stops_on_every_version_but_the_pinned_one() {
    let platform = Platform::real();
    let variable = |name: &str| platform.environment.variable(name);
    let current = platform.environment.current_directory().expect("the current directory reads");
    let directory = current.join(LLVM_RULE_DIRECTORY);
    let script = directory.join("build_script");
    let run = |program: &Path, arguments: &[&str], environment: Vec<(String, String)>| {
        let arguments = arguments.iter().map(|argument| (*argument).to_owned()).collect();
        let command = ProcessCommand { program: program.to_path_buf(), arguments, directory: None, environment };
        platform.processes.run(&command).unwrap_or_else(|error| panic!("{} runs: {error}", program.display()))
    };
    let script_text = script.to_str().expect("the build directory is UTF-8");
    platform.files.write(&directory.join("made"), b"").expect("the directory is made");
    let compiled = run(
        Path::new(&variable("RUSTC").unwrap_or_else(|| "rustc".to_owned())),
        &[
            "--edition",
            "2024",
            "--cfg",
            "feature=\"llvm\"",
            "-Clinker=clang",
            "-Clink-arg=-fuse-ld=mold",
            "-o",
            script_text,
            "crates/nya_native/build.rs",
        ],
        Vec::new(),
    );
    assert_eq!(compiled.code, Some(0), "build.rs compiles: {}", String::from_utf8_lossy(&compiled.stderr));

    // `sh` writes the fake `llvm-config` and starts the script, since `Processes` neither marks a file executable nor
    // removes a variable.
    let shell = |prefix: &str, line: &str| {
        let environment = vec![(LLVM_PREFIX_VARIABLE.to_owned(), prefix.to_owned())];
        run(Path::new("sh"), &["-c", line, "sh", script_text], environment)
    };
    let other = directory.join("other");
    let other = other.to_str().expect("the build directory is UTF-8");
    let written = shell(
        other,
        "mkdir -p \"$LLVM_SYS_231_PREFIX/bin\" && cd \"$LLVM_SYS_231_PREFIX/bin\" && \
         printf '#!/bin/sh\\necho 23.1.6\\n' > llvm-config && chmod +x llvm-config",
    );
    assert_eq!(written.code, Some(0), "the other llvm-config is written");
    let pinned = variable(LLVM_PREFIX_VARIABLE).expect("the devenv exports the prefix");
    let empty = directory.join("empty");
    let missing = "LLVM_SYS_231_PREFIX unset: enter the devenv, devenv shell";
    let required = "23.1.7 required: the devenv's LLVM, PROJECT_SPEC Week 1";
    let on_path = format!("PATH=\"{pinned}/bin:$PATH\" exec \"$1\"");
    for (prefix, line, code, message) in [
        (pinned.as_str(), "exec \"$1\"", 0, ""),
        (other, "exec \"$1\"", 1, "LLVM 23.1.6 found, "),
        (other, on_path.as_str(), 1, "LLVM 23.1.6 found, "),
        (empty.to_str().expect("the build directory is UTF-8"), "exec \"$1\"", 1, "LLVM none ("),
        ("", on_path.as_str(), 1, missing),
        ("", "unset LLVM_SYS_231_PREFIX; exec \"$1\"", 1, missing),
    ] {
        let ran = shell(prefix, line);
        let error = String::from_utf8_lossy(&ran.stderr).into_owned();
        assert_eq!(ran.code, Some(code), "prefix `{prefix}`, `{line}`: {error}");
        assert!(error.contains(message), "prefix `{prefix}`, `{line}` says `{message}`: {error}");
        let versioned = message.starts_with("LLVM ");
        assert_eq!(error.contains(required), versioned, "prefix `{prefix}`, `{line}` names the pin: {error}");
    }
}

/// The items of `benches/compile_time_execution`, a compile time corpus taken from nyangine, COMPILER_SPEC, nya IR:
/// its books read by a reader the bench writes, since `std/serde` is P8's, its SoA tables, its tag sets and one shader.
const COMPILE_TIME_ITEMS: &[&str] = &["books", "soa_tables", "tag_sets", "shader"];
const COMPILE_TIME_BUDGETS_PATH: &str = "target/checklist/budgets_compile_time.toml";
const COMPILE_TIME_PLANTED_PATH: &str = "target/checklist/budgets_compile_time_planted.toml";
const RUNTIME_RELEASE_KEY: &str = "checked_over_sum_wrap_max";
/// R-032's bound: a checked summing loop at most 1.5 times its `math.sum_wrap` twin.
const RUNTIME_RELEASE_RATIO_MAX: f64 = 1.5;
/// A bound no checked loop meets, half its twin's time.
const RUNTIME_RELEASE_RATIO_PLANTED: f64 = 0.5;
const RUNTIME_RELEASE_WITHIN_PATH: &str = "target/checklist/budgets_runtime_within.toml";
const RUNTIME_RELEASE_PLANTED_PATH: &str = "target/checklist/budgets_runtime_planted.toml";

/// A copy of the budgets at `path`, `[runtime_release]`'s bound set to `ratio` when given; its path.
fn budgets_copy(platform: &Platform, ratio: Option<f64>, path: &str) -> String {
    let mut budgets = budgets_read();
    if let Some(ratio) = ratio {
        let row = budgets.entry("runtime_release").or_insert_with(|| toml::Value::Table(toml::Table::new()));
        let row = row.as_table_mut().expect("[runtime_release] is a table");
        row.insert(RUNTIME_RELEASE_KEY.to_owned(), toml::Value::Float(ratio));
    }
    let text = toml::to_string(&budgets).expect("budgets serialize");
    platform.files.write(Path::new(path), text.as_bytes()).expect("the copy writes");
    path.to_owned()
}

/// Each item's instruction budget in `benches/budgets.toml`, `[compile_time_execution.<item>] instructions`.
fn compile_time_budget(budgets: &toml::Table, item: &str) -> Option<i64> {
    budgets.get("compile_time_execution")?.get(item)?.get("instructions")?.as_integer()
}

/// Each item's count as `cargo xtask bench` reports it, `bench compile_time_execution::<item> instructions <count>`.
fn compile_time_counts(stdout: &str) -> Vec<(&'static str, Option<u64>)> {
    let count = |item: &str| {
        let prefix = format!("bench compile_time_execution::{item} instructions ");
        let rest = stdout.lines().find_map(|line| line.strip_prefix(prefix.as_str()))?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    };
    COMPILE_TIME_ITEMS.iter().map(|item| (*item, count(item))).collect()
}

#[test]
fn r070_compile_time_execution_runs_the_nyangine_corpus_within_its_item_budgets() {
    let budgets = budgets_read();
    let budgeted: Vec<(&str, bool)> = COMPILE_TIME_ITEMS
        .iter()
        .map(|item| (*item, compile_time_budget(&budgets, item).is_some_and(|budget| budget > 0)))
        .collect();
    let every: Vec<(&str, bool)> = COMPILE_TIME_ITEMS.iter().map(|item| (*item, true)).collect();
    assert_eq!(budgeted, every, "budgets.toml holds a measured instruction budget for each item");
    let platform = Platform::real();
    let budgets_path = budgets_copy(&platform, None, COMPILE_TIME_BUDGETS_PATH);
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", &budgets_path]);
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    let counts = compile_time_counts(&stdout);
    for (item, count) in &counts {
        assert!(count.is_some_and(|count| count > 0), "cargo xtask bench measures {item}: {stdout}");
    }
    let failures: Vec<&str> = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).collect();
    assert_eq!(failures, Vec::<&str>::new(), "every item within its budget");
    assert_eq!(checked.code, Some(0), "cargo xtask bench --check: {}", String::from_utf8_lossy(&checked.stderr));
    let (planted_item, planted_count) = counts[0];
    let planted_count = planted_count.expect("the first item is measured");
    let mut planted = budgets_read();
    let row = planted
        .get_mut("compile_time_execution")
        .and_then(|rows| rows.get_mut(planted_item))
        .and_then(toml::Value::as_table_mut)
        .expect("budgets.toml has the first item's row");
    #[expect(clippy::cast_possible_truncation, reason = "an instruction count fits an i64")]
    #[expect(clippy::cast_precision_loss, reason = "a count past 2^52 instructions loses only its low bits here")]
    let below = (planted_count as f64 / REGRESSION_DIVISOR) as i64;
    row.insert("instructions".to_owned(), toml::Value::Integer(below));
    let text = toml::to_string(&planted).expect("budgets serialize");
    platform.files.write(Path::new(COMPILE_TIME_PLANTED_PATH), text.as_bytes()).expect("the copy writes");
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", COMPILE_TIME_PLANTED_PATH]);
    assert_ne!(checked.code, Some(0), "an item 11% over its budget passes the bench check");
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    let failures: Vec<&str> = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).collect();
    assert_eq!(failures.len(), 1, "one bench failure line, got: {failures:?}");
    let named = format!("compile_time_execution::{planted_item}");
    assert!(failures[0].contains(&named), "the failure names {named}: {}", failures[0]);
}

#[test]
fn r032_runtime_release_fails_a_checked_sum_slower_than_1_5x_its_sum_wrap_twin() {
    let budgets = budgets_read();
    let ratio =
        budgets.get("runtime_release").and_then(|row| row.get(RUNTIME_RELEASE_KEY)).and_then(toml::Value::as_float);
    assert_eq!(ratio, Some(RUNTIME_RELEASE_RATIO_MAX), "budgets.toml holds R-032's bound under [runtime_release]");
    let platform = Platform::real();
    if !harness::sim::wall_time_clause_runs(
        "r032_runtime_release_fails_a_checked_sum_slower_than_1_5x_its_sum_wrap_twin",
        &platform,
    ) {
        return;
    }
    let within = budgets_copy(&platform, Some(RUNTIME_RELEASE_RATIO_MAX), RUNTIME_RELEASE_WITHIN_PATH);
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", &within]);
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    for loop_name in ["sum_checked", "sum_wrap"] {
        let prefix = format!("bench runtime_release::{loop_name} wall_ns ");
        let wall = stdout.lines().find_map(|line| line.strip_prefix(prefix.as_str())).map(str::parse::<u64>);
        assert!(matches!(wall, Some(Ok(_))), "cargo xtask bench times {loop_name}: {stdout}");
    }
    assert_eq!(checked.code, Some(0), "the checked loop within 1.5x its twin: {stdout}");
    let planted = budgets_copy(&platform, Some(RUNTIME_RELEASE_RATIO_PLANTED), RUNTIME_RELEASE_PLANTED_PATH);
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", &planted]);
    assert_ne!(checked.code, Some(0), "a checked loop past its bound passes the bench check");
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    let failures: Vec<&str> = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).collect();
    assert_eq!(failures.len(), 1, "one bench failure line, got: {failures:?}");
    assert!(failures[0].contains("runtime_release"), "the failure names runtime_release: {}", failures[0]);
}
