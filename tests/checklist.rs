//! R-378: every stage and crate ships with its layout asserts, bench, gate, tests, fuzz target, spans, log events,
//! counters and dump, each named by its row of `benches/budgets.toml`, and every source file under `crates/` belongs
//! to a row.

#[path = "../benches/inputs.rs"]
mod inputs;

use std::path::{Path, PathBuf};
use std::sync::Arc;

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
const SOURCE_EXTENSIONS: &[&str] = &["rs", "cpp", "h"];
const REGRESSION_DIVISOR: f64 = 1.11;
const WITHIN_BUDGET_DIVISOR: f64 = 1.09;
const REGRESSION_BUDGETS_PATH: &str = "target/checklist/budgets_regressed.toml";
const WITHIN_BUDGETS_PATH: &str = "target/checklist/budgets_within.toml";
const STD_SOURCE_DIRECTORY: &str = "std";
const STD_SIMULATED_PATH: &str = "/toolchain/std";
/// The stages hello reaches, each a stage row and never an infrastructure one, PROJECT_SPEC, Week 4.
const HELLO_STAGES: &[&str] = &["lex", "parse", "load", "check", "codegen"];
const SYNTAX_PATH: &str = "crates/frontend/src/syntax.rs";
const STAGE_CRATES: &[&str] = &["crates/frontend/", "crates/backend/"];
const REFERENCE_CPU: &str = "AMD Ryzen 9 9950X3D, 16 cores, 32 threads";
const REFERENCE_MEMORY_GB: i64 = 64;
const P0_CPU_HOURS: i64 = 2;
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

/// The stage's dump over hello under `-format json`: its `dump` events.
fn dump_events(stage: &str) -> usize {
    let console = Arc::new(SimulatedConsole::new());
    let environment =
        SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_SIMULATED_PATH.to_owned())], 1);
    let platform = Platform {
        console: console.clone(),
        environment: Arc::new(environment),
        ..Platform::simulated(Seed(0), Faults::NONE)
    };
    let files = RealFileSystem::new();
    for path in files.read_dir(Path::new(STD_SOURCE_DIRECTORY)).unwrap_or_default() {
        let name = path.file_name().expect("a std file has a name");
        let bytes = files.read(&path).expect("a std file reads");
        let target = Path::new(STD_SIMULATED_PATH).join(name);
        platform.files.write(&target, &bytes).expect("the simulated file system writes");
    }
    let source = RealFileSystem::new().read(Path::new(DUMP_SOURCE_PATH)).expect("hello reads");
    platform.files.write(Path::new(DUMP_SIMULATED_PATH), &source).expect("the simulated file system writes");
    let arguments: Vec<String> =
        ["check", DUMP_SIMULATED_PATH, "-compiler_dump", stage, "-format", "json"].map(str::to_owned).to_vec();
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
    if row.get("instructions").and_then(toml::Value::as_integer).is_none() {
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
    for source in strings(row, "sources") {
        if let Ok(bytes) = RealFileSystem::new().read(Path::new(&source)) {
            for name in size_asserts_missing(&String::from_utf8_lossy(&bytes)) {
                problem(format!("{source} stores {name} in an array without a const size assert"));
            }
        }
    }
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
