//! The command table, its flags and exit codes, through `cli::run`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use harness::sim::{
    Console, Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Processes, RealFileSystem,
    SIMULATED_CURRENT_DIRECTORY, Seed, SimulatedConsole, SimulatedEnvironment, directory_copy,
};

const SOURCE_PATH: &str = "/project/main.nl";
const SOURCE: &[u8] = b"scope main;\n";
const CRASH_DIRECTORY: &str = "/project/out/crash/compiler";
const EXIT_USAGE: u8 = 2;
const EXIT_INTERNAL: u8 = 4;
const COMMIT_HEX_LENGTH: usize = 40;
/// The declared commands that land after P1a, each with a line that parses; each exits 2 naming its phase, R-337.
const COMMANDS_LATER: &[&[&str]] = &[
    &["watch", SOURCE_PATH],
    &["doc"],
    &["lsp"],
    &["test", SOURCE_PATH],
    &["fuzz", SOURCE_PATH, "-runs", "1"],
    &["bench", SOURCE_PATH],
    &["explain", "N0001"],
    &["fix", SOURCE_PATH],
    &["query", "symbols", "main"],
    &["eval", "1", "-in", SOURCE_PATH],
    &["mcp"],
    &["update", "github.com/lsck0/sdl"],
    &["bind", "/project/sdl.h"],
    &["debug", SOURCE_PATH],
    &["crash", "/project/report.json"],
    &["version", "+skill"],
];

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// A simulated platform holding the one source file, with its console.
fn platform_simulated() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::simulated(Seed(1), Faults::NONE) };
    platform.files.write(Path::new(SOURCE_PATH), SOURCE).expect("the simulated file system writes");
    (platform, console)
}

fn git_head() -> String {
    let platform = Platform::real();
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: "git".into(),
            arguments: arguments(&["rev-parse", "HEAD"]),
            directory: None,
            environment: Vec::new(),
        })
        .expect("git runs");
    String::from_utf8(output.stdout).expect("git prints UTF-8").trim().to_owned()
}

#[test]
fn r010_version_prints_commit_and_dirty_flag() {
    let (platform, console) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["version"]), &platform), 0);
    let output = String::from_utf8(console.output()).expect("version prints UTF-8");
    let head = git_head();
    assert_eq!(head.len(), COMMIT_HEX_LENGTH);
    assert!(output.contains(&format!("commit {head}")), "version names the commit {head}: {output}");
    assert!(output.contains("dirty true") || output.contains("dirty false"), "version prints the dirty flag: {output}");
}

#[test]
fn r337_declared_commands_exit_2_until_their_phase() {
    for command in COMMANDS_LATER {
        let (platform, console) = platform_simulated();
        let code = cli::run(&arguments(command), &platform);
        let error = String::from_utf8_lossy(&console.error()).into_owned();
        assert_eq!(code, EXIT_USAGE, "nya {} exits 2", command.join(" "));
        let phase = error
            .split("not supported yet: P")
            .nth(1)
            .unwrap_or_else(|| panic!("nya {} names its phase: {error}", command.join(" ")));
        assert!(!phase.starts_with('0'), "nya {} names a later phase than P0: {error}", command.join(" "));
    }
}

#[test]
fn r337_usage_errors_exit_2() {
    let usage_errors: &[&[&str]] = &[
        &["frobnicate"],
        &["check", SOURCE_PATH, "-frobnicate", "1"],
        &["check", SOURCE_PATH, "-format"],
        &["check", SOURCE_PATH, "-format", "pretty"],
        &["check", "/project/missing.nl"],
        &["check", SOURCE_PATH, "-compiler_threads", "none"],
    ];
    for command in usage_errors {
        let (platform, console) = platform_simulated();
        assert_eq!(cli::run(&arguments(command), &platform), EXIT_USAGE, "nya {} is a usage error", command.join(" "));
        assert!(!console.error().is_empty(), "nya {} says what is wrong", command.join(" "));
    }
    let (platform, _) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["check", SOURCE_PATH]), &platform), 0, "a checked file exits 0");
}

#[test]
fn r337_compiler_fault_exits_4_with_crash_report() {
    let (platform, _) = platform_simulated();
    let code = cli::run(&arguments(&["check", SOURCE_PATH, "-compiler_fault", "lex"]), &platform);
    assert_eq!(code, EXIT_INTERNAL);
    let reports = platform.files.read_dir(Path::new(CRASH_DIRECTORY)).expect("the crash directory is written");
    assert_eq!(reports.len(), 1, "one crash report");
    assert_eq!(reports[0].extension().and_then(|extension| extension.to_str()), Some("json"));
    let report: serde_json::Value =
        serde_json::from_slice(&platform.files.read(&reports[0]).expect("the report reads")).expect("JSON");
    let command = report["command"].as_array().expect("the report names its command");
    assert!(command.iter().any(|word| word == "check"));
    assert_eq!(report["seed"], 1);
    assert!(report["events"].as_array().is_some_and(|events| !events.is_empty()), "the report holds the last events");
}

/// The JSON events of one run's standard output.
fn json_events(console: &SimulatedConsole) -> Vec<serde_json::Value> {
    String::from_utf8(console.output())
        .expect("json lines are UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON event"))
        .collect()
}

#[test]
fn json_output_ends_in_exactly_one_summary() {
    let lines: &[&[&str]] = &[
        &["version", "-format", "json"],
        &["check", SOURCE_PATH, "-format", "json"],
        &["check", "/project/missing.nl", "-format", "json"],
        &["lsp", "-format", "json"],
        &["check", SOURCE_PATH, "-compiler_fault", "lex", "-format", "json"],
        &["check", SOURCE_PATH, "-format", "json", "-frobnicate", "1"],
        &["check", SOURCE_PATH, "-frobnicate", "1", "-format", "json"],
    ];
    for line in lines {
        let (platform, console) = platform_simulated();
        let code = cli::run(&arguments(line), &platform);
        let events = json_events(&console);
        assert!(events.iter().all(|event| event["nya"] == 1), "nya {}: every event has the envelope", line.join(" "));
        let summaries: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "summary").collect();
        assert_eq!(summaries.len(), 1, "nya {}: one summary", line.join(" "));
        let summary = events.last().expect("a summary closes the output");
        assert_eq!(summary["event"], "summary");
        assert_eq!(summary["command"], line[0]);
        assert_eq!(summary["exit_code"], code);
        assert!(summary["counts"].is_object() && summary["time_ms"].is_u64() && summary["trust"].is_object());
    }
}

#[test]
fn json_usage_error_of_an_unknown_command_names_no_command() {
    let (platform, console) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["frobnicate", "-format", "json"]), &platform), EXIT_USAGE);
    let events = json_events(&console);
    assert_eq!(events.len(), 1, "the summary alone: {events:?}");
    assert_eq!(events[0]["event"], "summary");
    assert!(events[0]["command"].is_null());
    assert_eq!(events[0]["exit_code"], EXIT_USAGE);
    assert!(String::from_utf8_lossy(&console.error()).contains("unknown command `frobnicate`"));
}

#[test]
fn every_event_kind_matches_the_schema() {
    let lines: &[&[&str]] = &[
        &["version", "-format", "json"],
        &["check", SOURCE_PATH, "-compiler_dump", "tokens", "-format", "json"],
        &["check", "/project/other.nl", "-format", "json"],
        &["frobnicate", "-format", "json"],
    ];
    let mut seen = Vec::new();
    for line in lines {
        let (platform, console) = platform_simulated();
        platform
            .files
            .write(Path::new("/project/other.nl"), b"const x := 1;\n")
            .expect("the simulated file system writes");
        cli::run(&arguments(line), &platform);
        for event in json_events(&console) {
            let name = event["event"].as_str().expect("every event names its kind");
            let kind = frontend::diagnostic::event_kind(name).unwrap_or_else(|| panic!("`{name}` is in the schema"));
            for field in kind.fields {
                assert!(event.get(*field).is_some(), "nya {}: `{name}` carries `{field}`: {event}", line.join(" "));
            }
            for span in event["spans"].as_array().into_iter().flatten() {
                for field in frontend::diagnostic::SPAN_FIELDS {
                    assert!(span.get(*field).is_some(), "every span carries `{field}`: {span}");
                }
            }
            seen.push(kind.name);
        }
    }
    for kind in frontend::diagnostic::EVENT_KINDS {
        assert!(seen.contains(&kind.name), "a line writes a `{}` event", kind.name);
    }
}

#[test]
fn short_and_human_write_diagnostics_then_the_summary_line() {
    for format in ["short", "human"] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..Platform::simulated(Seed(1), Faults::NONE) };
        platform
            .files
            .write(Path::new("/project/other.nl"), b"const x := 1;\n")
            .expect("the simulated file system writes");
        let line = ["check", "/project/other.nl", "-format", format];
        assert_eq!(cli::run(&arguments(&line), &platform), 1, "-format {format}");
        let output = String::from_utf8(console.output()).expect("UTF-8");
        assert!(output.contains("error[N0001]"), "-format {format}: {output}");
        assert!(output.ends_with("check: errors 1\n"), "-format {format} ends in its summary line: {output}");
    }
}

#[test]
fn compiler_seed_reseeds_the_file_read_faults() {
    let outcome = |platform_seed: u64, compiler_seed: u64| {
        let console = Arc::new(SimulatedConsole::new());
        let platform =
            Platform { console: console.clone(), ..Platform::simulated(Seed(platform_seed), Faults::STANDARD) };
        platform.files.write(Path::new(SOURCE_PATH), SOURCE).expect("the simulated file system writes");
        let seed = compiler_seed.to_string();
        let code = cli::run(&arguments(&["check", SOURCE_PATH, "-compiler_seed", &seed, "-format", "json"]), &platform);
        (code, console.output())
    };
    let outcomes: Vec<(u8, Vec<u8>)> = (0..200).map(|seed| outcome(1, seed)).collect();
    for (seed, seeded) in outcomes.iter().enumerate() {
        assert_eq!(
            *seeded,
            outcome(seed as u64, seed as u64),
            "-compiler_seed {seed} replays the faults of seed {seed}"
        );
    }
    assert!(outcomes.iter().any(|(code, _)| *code == 0), "some seed reads the file");
    assert!(outcomes.iter().any(|(code, _)| *code == 1), "some seed faults the read on platform seed 1");
}

/// The day count from 1970-01-01 of a civil date, Howard Hinnant's `days_from_civil`, the inverse of what `build.rs`
/// formats with.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[test]
fn days_from_civil_matches_known_dates() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 2, 29), 11_016);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    assert_eq!(days_from_civil(1969, 12, 31), -1);
}

#[test]
fn build_timestamp_is_the_source_date_epoch_or_the_commit_time() {
    let platform = Platform::real();
    let expected: i64 = match platform.environment.variable("SOURCE_DATE_EPOCH") {
        Some(text) => text.trim().parse().expect("SOURCE_DATE_EPOCH is a number"),
        None => {
            let output = platform
                .processes
                .run(&ProcessCommand {
                    program: "git".into(),
                    arguments: arguments(&["log", "-1", "--format=%ct", "HEAD"]),
                    directory: None,
                    environment: Vec::new(),
                })
                .expect("git runs");
            String::from_utf8(output.stdout).expect("UTF-8").trim().parse().expect("the commit time is a number")
        }
    };
    let built = cli::BUILD.built;
    let number = |range: std::ops::Range<usize>| -> i64 { built[range].parse().expect("a number") };
    assert_eq!(built.len(), "2026-12-23T08:26:40Z".len(), "{built}");
    assert_eq!(
        (&built[4..5], &built[7..8], &built[10..11], &built[13..14], &built[16..17], &built[19..]),
        ("-", "-", "T", ":", ":", "Z")
    );
    let days = days_from_civil(number(0..4), number(5..7), number(8..10));
    let seconds = days * 86_400 + number(11..13) * 3600 + number(14..16) * 60 + number(17..19);
    assert_eq!(seconds, expected, "{built}");
}

#[test]
fn version_json_carries_the_build_metadata() {
    let (platform, console) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["version", "-format", "json"]), &platform), 0);
    let events = json_events(&console);
    assert_eq!(events[0]["event"], "version");
    assert_eq!(events[0]["commit"].as_str().map(str::len), Some(COMMIT_HEX_LENGTH));
    assert!(events[0]["dirty"].is_boolean());
    assert!(events[0]["built"].is_string() && events[0]["mode"].is_string());
}

#[test]
fn check_reports_missing_scope_line_and_exits_1() {
    let (platform, console) = platform_simulated();
    platform.files.write(Path::new("/project/other.nl"), b"const x := 1;\n").expect("the simulated file system writes");
    assert_eq!(cli::run(&arguments(&["check", "/project/other.nl", "-format", "short"]), &platform), 1);
    let output = String::from_utf8(console.output()).expect("short output is UTF-8");
    assert!(output.starts_with("/project/other.nl:1:1: error[N0001]: missing scope line\n"), "{output}");
    assert!(output.ends_with("check: errors 1\n"), "{output}");
}

#[test]
fn check_read_failure_is_one_diagnostic_naming_path_and_os_error() {
    let console = Arc::new(SimulatedConsole::new());
    let faults = Faults { read_error_per_mille: 1000, ..Faults::NONE };
    let platform = Platform { console: console.clone(), ..Platform::simulated(Seed(1), faults) };
    platform.files.write(Path::new(SOURCE_PATH), SOURCE).expect("the simulated file system writes");
    assert_eq!(cli::run(&arguments(&["check", SOURCE_PATH, "-format", "json"]), &platform), 1);
    let events = json_events(&console);
    let diagnostics: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
    assert_eq!(diagnostics.len(), 1, "one diagnostic for the path");
    assert_eq!(diagnostics[0]["code"], "N0002");
    let message = diagnostics[0]["message"].as_str().expect("a message");
    assert!(message.contains(SOURCE_PATH), "{message}");
    assert!(message.contains(&std::io::Error::from_raw_os_error(5).to_string()), "{message}");
}

#[test]
fn check_dumps_one_event_per_token() {
    let (platform, console) = platform_simulated();
    assert_eq!(
        cli::run(&arguments(&["check", SOURCE_PATH, "-compiler_dump", "tokens", "-format", "json"]), &platform),
        0
    );
    let dumps: Vec<serde_json::Value> =
        json_events(&console).into_iter().filter(|event| event["event"] == "dump").collect();
    let tokens = frontend::syntax::lex(SOURCE);
    assert_eq!(dumps.len(), tokens.count() as usize, "one dump event per token, eof included");
    assert!(dumps.iter().all(|dump| dump["stage"] == "tokens"));
    assert_eq!(dumps[0]["kind"], "keyword_scope");
    let (platform, _) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["version", "-compiler_dump", "tokens"]), &platform), EXIT_USAGE);
}

#[test]
fn compiler_trace_writes_chrome_json_through_the_platform() {
    let (platform, _) = platform_simulated();
    let trace_path = "/project/out/trace.json";
    let line = ["check", SOURCE_PATH, "-compiler_trace", trace_path, "-compiler_log", "debug"];
    assert_eq!(cli::run(&arguments(&line), &platform), 0);
    let trace: serde_json::Value =
        serde_json::from_slice(&platform.files.read(Path::new(trace_path)).expect("the trace is written"))
            .expect("JSON");
    let events = trace["traceEvents"].as_array().expect("traceEvents");
    for name in ["check", "lex", "lex.file", "lex.tokens"] {
        assert!(events.iter().any(|event| event["name"] == name), "the trace holds {name}");
    }
    let (platform, _) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["check", SOURCE_PATH, "-compiler_trace", trace_path]), &platform), 0);
    let trace = platform.files.read(Path::new(trace_path)).expect("the trace is written");
    assert!(!String::from_utf8_lossy(&trace).contains("lex.file"), "info leaves out the lexer's debug event");
}

#[test]
fn help_prints_to_stdout_and_exits_0() {
    for line in [&["-help"][..], &["check", "-help"][..]] {
        let (platform, console) = platform_simulated();
        assert_eq!(cli::run(&arguments(line), &platform), 0);
        assert!(String::from_utf8_lossy(&console.output()).contains("nya check [path]"));
    }
    let (platform, console) = platform_simulated();
    assert_eq!(cli::run(&[], &platform), EXIT_USAGE);
    assert!(String::from_utf8_lossy(&console.error()).contains("no command given"));
}

#[test]
fn not_supported_text_goes_to_stderr_naming_the_command() {
    let (platform, console) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["watch", SOURCE_PATH]), &platform), EXIT_USAGE);
    assert_eq!(String::from_utf8_lossy(&console.error()), "nya watch: not supported yet: P4\n");
    assert!(console.output().is_empty(), "short output prints no line for an empty summary");
}

#[test]
fn compiler_seed_names_the_crash_report_seed() {
    let (platform, _) = platform_simulated();
    let line = ["check", SOURCE_PATH, "-compiler_fault", "lex", "-compiler_seed", "77"];
    assert_eq!(cli::run(&arguments(&line), &platform), EXIT_INTERNAL);
    let reports = platform.files.read_dir(Path::new(CRASH_DIRECTORY)).expect("the crash directory is written");
    let report: serde_json::Value =
        serde_json::from_slice(&platform.files.read(&reports[0]).expect("the report reads")).expect("JSON");
    assert_eq!(report["seed"], 77);
}

// ------------------------------------------------------------------------------------------------------ P1a's gate

const EXIT_SUCCESS: u8 = 0;
const EXIT_PROGRAM: u8 = 1;
const EXIT_ENVIRONMENT: u8 = 3;
const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
const EXECUTABLE_SIMULATED_PATH: &str = "/project/out/bin/main";
/// The modes `nya run` builds ahead of time at P1a, R-002: `release` exists from P3.
const MODES_P1A: &[&str] = &["debug", "dev"];
/// A program in P1a's core forms writing one line through `@c_import` `write`, formatted as `nya format` writes it.
const WRITE_SOURCE: &[u8] = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn() {\n    let written := write(1, \"one executable\\n\", 15);\n};\n";
const WRITE_OUTPUT: &str = "one executable\n";
/// A use of a name nothing declares, one error at `missing` on line 4.
const UNKNOWN_NAME_SOURCE: &[u8] = b"scope main;\n\nconst main := fn() {\n    let value: u32 = missing();\n};\n";
const UNKNOWN_NAME: &str = "missing";
/// A program without its scope line, whose error carries the certain edit inserting `scope main;`, R-238, R-141.
const SCOPE_LINE_MISSING_SOURCE: &[u8] = b"const main := fn() {\n    let value: u32 = 1;\n};\n";
/// A body indented by two spaces, which `nya format` writes with four, R-004.
const UNFORMATTED_SOURCE: &[u8] = b"scope main;\n\nconst main := fn() {\n  let value: u32 = 1;\n};\n";
const FORMATTED_SOURCE: &[u8] = b"scope main;\n\nconst main := fn() {\n    let value: u32 = 1;\n};\n";

/// A console that is a terminal, capturing what it is given.
#[derive(Default)]
struct TerminalConsole {
    output: Mutex<Vec<u8>>,
    error: Mutex<Vec<u8>>,
}

impl Console for TerminalConsole {
    fn output_write(&self, bytes: &[u8]) {
        self.output.lock().unwrap().extend_from_slice(bytes);
    }

    fn error_write(&self, bytes: &[u8]) {
        self.error.lock().unwrap().extend_from_slice(bytes);
    }

    fn output_is_terminal(&self) -> bool {
        true
    }
}

/// Processes that refuse every spawn, recording each program asked for: a machine without the system `cc`.
#[derive(Default)]
struct RefusingProcesses {
    programs: Mutex<Vec<PathBuf>>,
}

impl Processes for RefusingProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        self.programs.lock().unwrap().push(command.program.clone());
        Err(io::Error::new(io::ErrorKind::NotFound, format!("{}: not found", command.program.display())))
    }
}

/// A simulated platform over `console` holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names.
fn platform_simulated_with_std(console: Arc<dyn Console>) -> Platform {
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform =
        Platform { console, environment: Arc::new(environment), ..Platform::simulated(Seed(1), Faults::NONE) };
    directory_copy(
        &RealFileSystem::new(),
        Path::new(STD_SOURCE_DIRECTORY),
        platform.files.as_ref(),
        Path::new(STD_PATH),
    )
    .expect("std/ copies onto the simulated file system");
    platform
}

/// The real platform with its console captured.
fn platform_real_captured() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    (platform, console)
}

/// Writes `source` as `main.nl` of a project under `target/p1a_gate/<name>`, a single file's project root being its
/// directory, and removes the executable an earlier run left; returns the source's and the executable's paths.
fn project_real(name: &str, source: &[u8]) -> (String, String) {
    let files = RealFileSystem::new();
    let directory = format!("target/p1a_gate/{name}");
    let source_path = format!("{directory}/main.nl");
    let executable_path = format!("{directory}/out/bin/main");
    files.write(Path::new(&source_path), source).expect("the project writes");
    if files.exists(Path::new(&executable_path)) {
        files.remove_file(Path::new(&executable_path)).expect("the last executable is removed");
    }
    (source_path, executable_path)
}

/// Runs a built executable with no arguments.
fn executable_run(platform: &Platform, path: &str) -> ProcessOutput {
    platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from(path),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
        })
        .expect("the executable starts")
}

/// The `output` events' texts of one stream, joined in their order.
fn output_text(events: &[serde_json::Value], stream: &str) -> String {
    events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == stream)
        .map(|event| event["text"].as_str().expect("an output event carries its text"))
        .collect()
}

/// The 1-based line and byte column of the first `needle` in `source`, R-140.
fn position(source: &[u8], needle: &str) -> (u64, u64) {
    let offset = source.windows(needle.len()).position(|window| window == needle.as_bytes()).expect("the needle is in");
    let line_start = source[..offset].iter().rposition(|byte| *byte == b'\n').map_or(0, |newline| newline + 1);
    let line = source[..offset].iter().filter(|byte| **byte == b'\n').count() + 1;
    (line as u64, (offset - line_start + 1) as u64)
}

/// Checks one `-format json` run: every line one event under the envelope, exactly one `summary`, last, naming the
/// command and the exit code, with its counts and time, R-336.
fn json_run_check(line: &[&str], code: u8, console: &SimulatedConsole) -> Vec<serde_json::Value> {
    let events = json_events(console);
    let shown = line.join(" ");
    assert!(events.iter().all(|event| event["nya"] == 1 && event["event"].is_string()), "nya {shown}: {events:?}");
    let summaries = events.iter().filter(|event| event["event"] == "summary").count();
    assert_eq!(summaries, 1, "nya {shown}: one summary");
    let summary = events.last().expect("a summary closes the output");
    assert_eq!(summary["event"], "summary", "nya {shown}: the summary is last");
    assert_eq!(summary["command"], line[0], "nya {shown}");
    assert_eq!(summary["exit_code"], code, "nya {shown}");
    assert!(summary["counts"].is_object() && summary["time_ms"].is_u64(), "nya {shown}: {summary}");
    events
}

/// The `nya` executable `./ci` builds and exports as `NYA_BIN`, run in `directory`.
fn nya_bin_run(platform: &Platform, directory: &str, words: &[&str]) -> ProcessOutput {
    let program = platform.environment.variable("NYA_BIN").expect("NYA_BIN names the nya executable ./ci builds");
    platform
        .processes
        .run(&ProcessCommand {
            program: PathBuf::from(program),
            arguments: arguments(words),
            directory: Some(PathBuf::from(directory)),
            environment: Vec::new(),
        })
        .expect("nya starts")
}

#[test]
fn r001_one_executable_carries_the_p1a_commands() {
    let platform = Platform::real();
    let (_, executable_path) = project_real("r001", WRITE_SOURCE);
    let directory = "target/p1a_gate/r001";
    let built = nya_bin_run(&platform, directory, &["build", "main.nl"]);
    assert_eq!(built.code, Some(0), "nya build: {}", String::from_utf8_lossy(&built.stderr));
    let output = executable_run(&platform, &executable_path);
    assert_eq!((output.code, String::from_utf8_lossy(&output.stdout).into_owned()), (Some(0), WRITE_OUTPUT.into()));
    let ran = nya_bin_run(&platform, directory, &["run", "main.nl", "-format", "json"]);
    assert_eq!(ran.code, Some(0), "nya run: {}", String::from_utf8_lossy(&ran.stderr));
    let events: Vec<serde_json::Value> = String::from_utf8(ran.stdout)
        .expect("json lines are UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON event"))
        .collect();
    assert_eq!(output_text(&events, "stdout"), WRITE_OUTPUT, "nya run prints the program's line");
    for words in [&["check", "main.nl"][..], &["format", "+check", "main.nl"][..]] {
        let result = nya_bin_run(&platform, directory, words);
        assert_eq!(result.code, Some(0), "nya {}: {}", words.join(" "), String::from_utf8_lossy(&result.stderr));
    }
    let version = nya_bin_run(&platform, directory, &["version"]);
    assert_eq!(version.code, Some(0));
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("nya commit "), "nya version prints its own");
    let help = nya_bin_run(&platform, directory, &["-help"]);
    assert_eq!(help.code, Some(0));
    let help = String::from_utf8(help.stdout).expect("help is UTF-8");
    for command in cli::commands::COMMANDS {
        let usage = format!("nya {}", command.name);
        assert_eq!(help.contains(&usage), !command.hidden, "-help lists `{usage}` only when it is not hidden: {help}");
    }
}

#[test]
fn r002_run_builds_ahead_of_time_and_runs_the_executable() {
    for mode in MODES_P1A {
        let (source_path, executable_path) = project_real(&format!("r002_{mode}"), WRITE_SOURCE);
        let (platform, console) = platform_real_captured();
        let line = ["run", source_path.as_str(), "-mode", mode, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        assert_eq!(code, EXIT_SUCCESS, "nya run -mode {mode}");
        assert_eq!(output_text(&events, "stdout"), WRITE_OUTPUT, "nya run -mode {mode} runs the program");
        let ran = platform.files.read(Path::new(&executable_path)).expect("nya run wrote the executable ahead of time");
        let output = executable_run(&platform, &executable_path);
        assert_eq!(output.code, Some(0), "-mode {mode}: the executable runs alone");
        assert_eq!(String::from_utf8_lossy(&output.stdout), WRITE_OUTPUT, "-mode {mode}: it prints the same line");
        platform.files.remove_file(Path::new(&executable_path)).expect("the executable is removed");
        let (platform, _) = platform_real_captured();
        assert_eq!(cli::run(&arguments(&["build", &source_path, "-mode", mode]), &platform), EXIT_SUCCESS);
        let built = platform.files.read(Path::new(&executable_path)).expect("nya build writes the executable");
        assert!(built == ran, "-mode {mode}: nya run ran the executable nya build writes");
    }
}

#[test]
fn r336_every_command_writes_json_lines_ending_in_one_summary() {
    let (source_path, _) = project_real("r336_every_command", WRITE_SOURCE);
    let landed: &[(&[&str], u8)] = &[
        (&["build", &source_path], EXIT_SUCCESS),
        (&["run", &source_path], EXIT_SUCCESS),
        (&["check", &source_path], EXIT_SUCCESS),
        (&["format", "+check", &source_path], EXIT_SUCCESS),
        (&["version"], EXIT_SUCCESS),
    ];
    let landed_simulated: &[&[&str]] = &[&["develop", "corpus", "-lines", "10", "-seed", "1"]];
    let checked: Vec<&str> = landed
        .iter()
        .map(|(words, _)| words[0])
        .chain(landed_simulated.iter().chain(COMMANDS_LATER).map(|words| words[0]))
        .collect();
    for command in cli::commands::COMMANDS {
        assert!(checked.contains(&command.name), "nya {} is one of the commands checked", command.name);
    }
    for (words, expected) in landed {
        let (platform, console) = platform_real_captured();
        let line: Vec<&str> = words.iter().copied().chain(["-format", "json"]).collect();
        let code = cli::run(&arguments(&line), &platform);
        json_run_check(&line, code, &console);
        assert_eq!(code, *expected, "nya {}", line.join(" "));
    }
    for words in landed_simulated {
        let (platform, console) = platform_simulated();
        let line: Vec<&str> = words.iter().copied().chain(["-format", "json"]).collect();
        let code = cli::run(&arguments(&line), &platform);
        json_run_check(&line, code, &console);
        assert_eq!(code, EXIT_SUCCESS, "nya {}", line.join(" "));
    }
    for words in COMMANDS_LATER {
        let (platform, console) = platform_simulated();
        let line: Vec<&str> = words.iter().copied().chain(["-format", "json"]).collect();
        let code = cli::run(&arguments(&line), &platform);
        json_run_check(&line, code, &console);
        assert_eq!(code, EXIT_USAGE, "nya {} has not landed", line.join(" "));
    }
}

#[test]
fn r336_run_writes_program_output_as_output_events() {
    let source = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn() {\n    let first := write(1, \"first\\n\", 6);\n    let second := write(2, \"second\\n\", 7);\n    let third := write(1, \"third\\n\", 6);\n};\n";
    let (source_path, _) = project_real("r336_output", source);
    let (platform, console) = platform_real_captured();
    let line = ["run", source_path.as_str(), "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    assert_eq!(code, EXIT_SUCCESS);
    assert_eq!(output_text(&events, "stdout"), "first\nthird\n", "the program's standard output, as events");
    assert_eq!(output_text(&events, "stderr"), "second\n", "the program's standard error, as events");
    for event in events.iter().filter(|event| event["event"] == "output") {
        assert!(event["stream"] == "stdout" || event["stream"] == "stderr", "an output event names its stream");
    }
    assert!(console.error().is_empty(), "nothing of the program is written raw: {:?}", console.error());
}

#[test]
fn r336_human_on_a_terminal_short_otherwise() {
    let build = |console: Arc<dyn Console>, format: Option<&str>| {
        let platform = platform_simulated_with_std(console);
        platform.files.write(Path::new(SOURCE_PATH), UNKNOWN_NAME_SOURCE).expect("the simulated file system writes");
        let mut line = vec!["build", SOURCE_PATH];
        line.extend(format.map(|format| ["-format", format]).into_iter().flatten());
        cli::run(&arguments(&line), &platform)
    };
    let terminal_output = |format: Option<&str>| {
        let console = Arc::new(TerminalConsole::default());
        let code = build(console.clone(), format);
        let output = console.output.lock().unwrap().clone();
        (code, String::from_utf8(output).expect("the output is UTF-8"))
    };
    let piped_output = |format: Option<&str>| {
        let console = Arc::new(SimulatedConsole::new());
        let code = build(console.clone(), format);
        (code, String::from_utf8(console.output()).expect("the output is UTF-8"))
    };
    let (terminal_code, terminal) = terminal_output(None);
    let (human_code, human) = terminal_output(Some("human"));
    let (piped_code, piped) = piped_output(None);
    let (short_code, short) = piped_output(Some("short"));
    assert_eq!((terminal_code, human_code, piped_code, short_code), (1, 1, 1, 1), "an error diagnostic exits 1");
    assert_eq!(terminal, human, "a terminal gets human");
    assert_eq!(piped, short, "a pipe gets short");
    assert_ne!(human, short, "human and short are two forms");
    let (line, column) = position(UNKNOWN_NAME_SOURCE, UNKNOWN_NAME);
    let prefix = format!("{SOURCE_PATH}:{line}:{column}: error[N");
    assert!(short.starts_with(&prefix), "short is file:line:column: severity[code]: message: {short}");
    assert!(short.ends_with("build: errors 1\n"), "short ends in the summary's line: {short}");
}

#[test]
fn r336_diagnostic_event_carries_every_field() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_simulated_with_std(console.clone());
    platform.files.write(Path::new(SOURCE_PATH), UNKNOWN_NAME_SOURCE).expect("the simulated file system writes");
    let line = ["build", SOURCE_PATH, "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    assert_eq!(code, EXIT_PROGRAM);
    let diagnostics: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
    assert_eq!(diagnostics.len(), 1, "one error: {diagnostics:?}");
    let diagnostic = diagnostics[0];
    assert_eq!(diagnostic["severity"], "error");
    let code_text = diagnostic["code"].as_str().expect("a code");
    assert!(
        code_text.len() == 5 && code_text.starts_with('N') && code_text[1..].bytes().all(|byte| byte.is_ascii_digit())
    );
    assert!(diagnostic["message"].as_str().is_some_and(|message| !message.is_empty()));
    assert!(diagnostic["notes"].is_array() && diagnostic["edits"].is_array(), "{diagnostic}");
    for edit in diagnostic["edits"].as_array().into_iter().flatten() {
        assert!(edit["applicability"] == "certain" || edit["applicability"] == "suggested", "{edit}");
        assert!(edit["span"].is_object() && edit["text"].is_string(), "{edit}");
    }
    assert_eq!(diagnostic["source"], "compiler", "the compiler wrote the message, R-140");
    let primary: Vec<&serde_json::Value> =
        diagnostic["spans"].as_array().expect("spans").iter().filter(|span| span["primary"] == true).collect();
    assert_eq!(primary.len(), 1, "one primary span: {diagnostic}");
    let span = primary[0];
    let (line_number, column) = position(UNKNOWN_NAME_SOURCE, UNKNOWN_NAME);
    let byte_start = UNKNOWN_NAME_SOURCE
        .windows(UNKNOWN_NAME.len())
        .position(|window| window == UNKNOWN_NAME.as_bytes())
        .expect("the name is in the source") as u64;
    assert_eq!(span["file"], SOURCE_PATH);
    assert_eq!(
        (span["byte_start"].as_u64(), span["byte_end"].as_u64()),
        (Some(byte_start), Some(byte_start + UNKNOWN_NAME.len() as u64))
    );
    assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(line_number), Some(column)));
    assert_eq!(
        (span["end_line"].as_u64(), span["end_column"].as_u64()),
        (Some(line_number), Some(column + UNKNOWN_NAME.len() as u64))
    );
    assert_eq!(span["text"], UNKNOWN_NAME);
    assert!(span["label"].is_string(), "the primary span carries its label: {span}");
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_simulated_with_std(console.clone());
    platform.files.write(Path::new(SOURCE_PATH), SCOPE_LINE_MISSING_SOURCE).expect("the simulated file system writes");
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    assert_eq!(code, EXIT_PROGRAM);
    let diagnostics: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
    assert_eq!(diagnostics.len(), 1, "one error: {diagnostics:?}");
    let edits = diagnostics[0]["edits"].as_array().expect("edits");
    assert!(!edits.is_empty(), "the scope line's fix: {diagnostics:?}");
    let edit = &edits[0];
    assert_eq!(edit["applicability"], "certain", "{edit}");
    assert!(edit["span"].is_object(), "{edit}");
    assert_eq!((edit["span"]["line"].as_u64(), edit["span"]["column"].as_u64()), (Some(1), Some(1)), "{edit}");
    assert!(edit["text"].as_str().is_some_and(|text| text.contains("scope main;")), "{edit}");
}

#[test]
fn r336_short_writes_secondary_spans_as_note_lines() {
    let shapes =
        b"scope shapes;\n\npub const area := fn(width: u32, height: u32) -> u32 {\n    return width * height;\n};\n";
    let forms = b"scope shapes;\n\npub const perimeter := fn(width: u32, height: u32) -> u32 {\n    return 2 * (width + height);\n};\n";
    let main = b"scope main;\n\nconst geometry := scope \"geometry\";\n\nconst main := fn() {\n    let area := geometry.shapes.area(2, 3);\n};\n";
    let check = |format: &str| {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        for (path, bytes) in [
            ("/project/geometry/shapes.nl", &shapes[..]),
            ("/project/geometry/forms.nl", &forms[..]),
            (SOURCE_PATH, &main[..]),
        ] {
            platform.files.write(Path::new(path), bytes).expect("the simulated file system writes");
        }
        let line = ["check", SOURCE_PATH, "-format", format];
        let code = cli::run(&arguments(&line), &platform);
        (code, console)
    };
    let (json_code, json_console) = check("json");
    let events = json_run_check(&["check", SOURCE_PATH, "-format", "json"], json_code, &json_console);
    let diagnostics: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
    assert_eq!((json_code, diagnostics.len()), (EXIT_PROGRAM, 1), "two files stating one name: {diagnostics:?}");
    let diagnostic = diagnostics[0];
    let spans = diagnostic["spans"].as_array().expect("spans");
    let primary = spans.iter().find(|span| span["primary"] == true).expect("a primary span");
    let secondary: Vec<&serde_json::Value> = spans.iter().filter(|span| span["primary"] == false).collect();
    assert_eq!(secondary.len(), 1, "the other file's stated name is a secondary span: {diagnostic}");
    let at = |span: &serde_json::Value| {
        format!("{}:{}:{}", span["file"].as_str().expect("a file"), span["line"], span["column"])
    };
    let code = diagnostic["code"].as_str().expect("a code");
    let message = diagnostic["message"].as_str().expect("a message");
    let label = secondary[0]["label"].as_str().expect("a secondary span carries its label");
    let expected = format!("{}: error[{code}]: {message}\n    {}: note: {label}\n", at(primary), at(secondary[0]));
    let (short_code, short_console) = check("short");
    let short = String::from_utf8(short_console.output()).expect("the output is UTF-8");
    assert_eq!(short_code, EXIT_PROGRAM);
    assert_eq!(short, format!("{expected}check: errors 1\n"), "the diagnostic's line, its note line, the summary");
}

#[test]
fn r337_program_errors_and_format_differences_exit_1() {
    let outcome = |source: &[u8], words: &[&str]| {
        let platform = platform_simulated_with_std(Arc::new(SimulatedConsole::new()));
        platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
        let code = cli::run(&arguments(words), &platform);
        (code, platform.files.exists(Path::new(EXECUTABLE_SIMULATED_PATH)))
    };
    for command in ["check", "build", "run"] {
        let (code, executable) = outcome(UNKNOWN_NAME_SOURCE, &[command, SOURCE_PATH]);
        assert_eq!(code, EXIT_PROGRAM, "nya {command} of a program with an error diagnostic");
        assert!(!executable, "nya {command} writes no executable for a program with an error");
    }
    let (code, _) = outcome(UNFORMATTED_SOURCE, &["format", "+check", SOURCE_PATH]);
    assert_eq!(code, EXIT_PROGRAM, "a format difference exits 1");
    let (code, _) = outcome(FORMATTED_SOURCE, &["format", "+check", SOURCE_PATH]);
    assert_eq!(code, EXIT_SUCCESS, "a formatted file exits 0");
}

#[test]
fn r337_build_and_run_usage_errors_exit_2() {
    let usage_errors: &[&[&str]] = &[
        &["build", "/project/missing.nl"],
        &["run", "/project/missing.nl"],
        &["format", "/project/missing.nl"],
        &["build", SOURCE_PATH, "-target", "x86_64-nowhere"],
        &["run", SOURCE_PATH, "-target", "x86_64-nowhere"],
        &["build", SOURCE_PATH, "-mode", "fastest"],
        &["run", SOURCE_PATH, "-frobnicate", "1"],
    ];
    for words in usage_errors {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        platform.files.write(Path::new(SOURCE_PATH), WRITE_SOURCE).expect("the simulated file system writes");
        assert_eq!(cli::run(&arguments(words), &platform), EXIT_USAGE, "nya {} is a usage error", words.join(" "));
        let error = String::from_utf8_lossy(&console.error()).into_owned();
        assert!(!error.is_empty() && !error.contains("not supported yet"), "nya {}: {error}", words.join(" "));
    }
}

#[test]
fn r337_failed_linker_spawn_exits_3() {
    for command in ["build", "run"] {
        let console = Arc::new(SimulatedConsole::new());
        let processes = Arc::new(RefusingProcesses::default());
        let platform = Platform { processes: processes.clone(), ..platform_simulated_with_std(console.clone()) };
        platform.files.write(Path::new(SOURCE_PATH), WRITE_SOURCE).expect("the simulated file system writes");
        let line = [command, SOURCE_PATH, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        assert_eq!(code, EXIT_ENVIRONMENT, "nya {command} without a linker is the environment failing");
        let programs = processes.programs.lock().unwrap().clone();
        assert!(!programs.is_empty(), "nya {command} asked for a process");
        let tool = programs[0].display().to_string();
        let diagnostics: Vec<&serde_json::Value> =
            events.iter().filter(|event| event["event"] == "diagnostic").collect();
        assert_eq!(diagnostics.len(), 1, "one diagnostic naming the tool: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().expect("a message");
        assert!(message.contains(&tool), "the diagnostic names `{tool}`: {message}");
        assert!(!platform.files.exists(Path::new(EXECUTABLE_SIMULATED_PATH)), "no executable is written");
    }
}

#[test]
fn r337_run_exits_with_the_programs_own_code() {
    let source = b"scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n@c_import const exit: fn(status: s32);\n\nconst main := fn() {\n    let written := write(1, \"leaving\\n\", 8);\n    exit(7);\n};\n";
    let (source_path, _) = project_real("r337_own_code", source);
    let (platform, console) = platform_real_captured();
    let line = ["run", source_path.as_str(), "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    assert_eq!(code, 7, "nya run exits with the program's code");
    assert_eq!(output_text(&events, "stdout"), "leaving\n");
}

const CORPUS_DIRECTORY: &str = "out/corpus";
const CORPUS_LINES: u64 = 2000;
const CORPUS_SEEDS: [u64; 2] = [7, 8];
/// The words of P1a's core each corpus holds: structs and unions, `switch`, `loop`, functions returning, `@c_import`
/// calls and `meta.element`, PROJECT_SPEC, P1a.
const CORPUS_CORE_WORDS: &[&str] = &["struct", "union", "switch", "loop", "return", "c_import", "element"];

/// Every file under `directory` with its bytes, sorted by path.
fn files_under(files: &dyn FileSystem, directory: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
    for path in files.read_dir(directory).unwrap_or_else(|error| panic!("{} lists: {error}", directory.display())) {
        match files.read(&path) {
            Ok(bytes) => found.push((path, bytes)),
            Err(_) => files_under(files, &path, found),
        }
    }
}

/// `nya develop corpus -lines CORPUS_LINES -seed <seed>` on a fresh platform: the platform and the corpus's files.
fn corpus_develop(seed: u64) -> (Platform, Vec<(PathBuf, Vec<u8>)>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_simulated_with_std(console.clone());
    let seed_text = seed.to_string();
    let lines_text = CORPUS_LINES.to_string();
    let code = cli::run(&arguments(&["develop", "corpus", "-lines", &lines_text, "-seed", &seed_text]), &platform);
    let error = String::from_utf8_lossy(&console.error()).into_owned();
    assert_eq!(code, 0, "nya develop corpus -seed {seed} exits 0: {error}");
    let mut files = Vec::new();
    files_under(platform.files.as_ref(), &Path::new(SIMULATED_CURRENT_DIRECTORY).join(CORPUS_DIRECTORY), &mut files);
    (platform, files)
}

#[test]
fn r001_develop_corpus_writes_the_line_count_in_core_programs_that_check() {
    let mut corpora = Vec::new();
    for seed in CORPUS_SEEDS {
        let (platform, files) = corpus_develop(seed);
        assert!(!files.is_empty(), "the corpus of seed {seed} holds no file");
        let lines: usize = files.iter().map(|(_, bytes)| bytes.iter().filter(|&&byte| byte == b'\n').count()).sum();
        assert_eq!(lines as u64, CORPUS_LINES, "the corpus of seed {seed} holds -lines lines");
        let mut words = Vec::new();
        for (path, bytes) in &files {
            assert_eq!(path.extension().and_then(|extension| extension.to_str()), Some("nl"), "{}", path.display());
            let tokens = frontend::syntax::lex(bytes);
            words.extend(
                tokens.items(bytes).map(|item| String::from_utf8_lossy(item.text).trim_start_matches('@').to_owned()),
            );
            let console = Arc::new(SimulatedConsole::new());
            let platform = Platform { console: console.clone(), ..platform.clone() };
            let path_text = path.to_string_lossy().into_owned();
            let code = cli::run(&arguments(&["check", &path_text, "-format", "json"]), &platform);
            let diagnostics: Vec<serde_json::Value> =
                json_events(&console).into_iter().filter(|event| event["event"] == "diagnostic").collect();
            assert_eq!((code, diagnostics.len()), (0, 0), "{path_text} checks: {diagnostics:?}");
        }
        for word in CORPUS_CORE_WORDS {
            assert!(words.iter().any(|text| text == word), "the corpus of seed {seed} holds no `{word}`");
        }
        let (_, again) = corpus_develop(seed);
        assert!(again == files, "seed {seed} wrote another corpus the second time");
        corpora.push(files);
    }
    assert!(corpora[0] != corpora[1], "seeds {CORPUS_SEEDS:?} wrote one corpus");
}

/// The exit status of a program that trapped, R-121.
const EXIT_TRAP: u8 = 101;

/// The head of every run program below: `report` writes `line` when `holds` and `wrong` otherwise.
const REPORT_HEAD: &str = r#"scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const report := fn(holds: b8, line: String) {
    if holds {
        write(1, line.start, line.count);
    } else {
        write(1, "wrong\n", 6);
    }
};
"#;

/// The program `REPORT_HEAD` followed by `rest`.
fn reporting(rest: &str) -> String {
    format!("{REPORT_HEAD}\n{rest}")
}

/// What `nya run -format json` of one program did: its exit code and its standard output and error.
struct RunResult {
    code: u8,
    stdout: String,
    stderr: String,
}

/// Writes `source` to `target/cli/<name>/main.nl` on the real platform and runs it; returns that path and the result.
fn run_program(name: &str, source: &str) -> (String, RunResult) {
    let path = format!("target/cli/{name}/main.nl");
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    platform.files.write(Path::new(&path), source.as_bytes()).expect("the program writes");
    let code = cli::run(&arguments(&["run", &path, "-format", "json"]), &platform);
    let output = String::from_utf8(console.output()).expect("json lines are UTF-8");
    let stream = |name: &str| -> String {
        output
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .filter_map(|event| event["text"].as_str().map(str::to_owned))
            .collect()
    };
    let result = RunResult { code, stdout: stream("stdout"), stderr: stream("stderr") };
    (path, result)
}

/// The 1-based line of `source` holding `needle` and the 1-based columns its first occurrence spans there.
fn needle_place(source: &str, needle: &str) -> (u64, std::ops::RangeInclusive<u64>) {
    let (index, line) =
        source.lines().enumerate().find(|(_, line)| line.contains(needle)).expect("the needle is there");
    let start = line.find(needle).expect("the needle is on its line") + 1;
    let number = |value: usize| u64::try_from(value).expect("fits u64");
    (number(index + 1), number(start)..=number(start + needle.len() - 1))
}

/// Asserts `name`'s program `source` traps with `kind`: exit status 101 and the first line on standard error
/// `trap: <kind> at <place>`, R-121; returns the program's path and that place.
fn assert_trap_kind(name: &str, source: &str, kind: &str) -> (String, String) {
    let (path, result) = run_program(name, source);
    assert_eq!(result.code, EXIT_TRAP, "{name} traps: {}", result.stderr);
    let first = result.stderr.lines().next().unwrap_or_default();
    let (said, place) = first.split_once(" at ").unwrap_or_default();
    assert_eq!(said, format!("trap: {kind}"), "{name} traps with kind `{kind}`: {first}");
    (path, place.to_owned())
}

/// Asserts `name`'s program `source` traps with `kind` in the expression `needle`, written in the program: the place
/// of `assert_trap_kind` is `path:line:column`, the column inside `needle`.
fn assert_traps(name: &str, source: &str, kind: &str, needle: &str) {
    let (path, place) = assert_trap_kind(name, source, kind);
    let first = format!("trap: {kind} at {place}");
    let mut parts = place.rsplitn(3, ':');
    let column: u64 = parts.next().and_then(|text| text.parse().ok()).unwrap_or_default();
    let line: u64 = parts.next().and_then(|text| text.parse().ok()).unwrap_or_default();
    let file = parts.next().unwrap_or_default();
    let (expected_line, columns) = needle_place(source, needle);
    assert!(file.ends_with(&path), "{name} names its file: {first}");
    assert_eq!(line, expected_line, "{name} traps on the line of `{needle}`: {first}");
    assert!(columns.contains(&column), "{name} traps inside `{needle}`, columns {columns:?}: {first}");
}

const OPERATORS: &str = r#"const main := fn() {
    let small: u8 = 250;
    let zero: u8 = 0;
    let big: u32 = 4000000000;
    report(small +% 10 == 4, "add wraps\n");
    report(zero -% 1 == 255, "sub wraps\n");
    report(big *% 2 == 3705032704, "mul wraps\n");
    report(big / 3 == 1333333333, "unsigned divide\n");
    report(big % 7 == 3, "unsigned remainder\n");
};
"#;
const OPERATORS_OUTPUT: &str = "add wraps\nsub wraps\nmul wraps\nunsigned divide\nunsigned remainder\n";

#[test]
fn r116_wrapping_operators_and_unsigned_division_compute_at_run_time() {
    let (_, result) = run_program("r116_operators", &reporting(OPERATORS));
    assert_eq!((result.code, result.stdout.as_str()), (0, OPERATORS_OUTPUT), "wrapping and unsigned division");
}

#[test]
fn r116_division_by_zero_and_a_negated_minimum_trap() {
    let cases = [
        (
            "r116_trap_division",
            "const apply := fn(left: u32, right: u32) -> u32 {\n    return left / right;\n};\n\nconst main := fn() {\n    let result := apply(10, 0);\n};\n",
            "division",
            "left / right",
        ),
        (
            "r116_trap_remainder",
            "const apply := fn(left: u32, right: u32) -> u32 {\n    return left % right;\n};\n\nconst main := fn() {\n    let result := apply(10, 0);\n};\n",
            "division",
            "left % right",
        ),
        (
            "r116_trap_negate",
            "const apply := fn(value: s32) -> s32 {\n    return -value;\n};\n\nconst main := fn() {\n    let result := apply(s32.minimum);\n};\n",
            "overflow",
            "-value",
        ),
    ];
    for (name, body, kind, needle) in cases {
        let source = format!("scope main;\n\n{body}");
        assert_traps(name, &source, kind, needle);
    }
}

const COMPOUND: &str = r#"const Log := struct {
    steps: u32;
};

const Cells := struct {
    first: u32;
};

const place := fn(log: *mut Log, cells: *mut Cells) -> *mut u32 {
    log.steps = log.steps * 10 + 1;
    return &mut cells.first;
};

const amount := fn(log: *mut Log) -> u32 {
    log.steps = log.steps * 10 + 2;
    return 5;
};

const main := fn() {
    let mut log: Log = .{ steps = 0 };
    let mut cells: Cells = .{ first = 1 };
    *place(&mut log, &mut cells) += amount(&mut log);
    report(log.steps == 12, "place once, before the value\n");
    report(cells.first == 6, "added\n");
};
"#;

#[test]
fn r116_compound_assignment_evaluates_its_place_once_before_its_value() {
    let (_, result) = run_program("r116_compound", &reporting(COMPOUND));
    assert_eq!(
        (result.code, result.stdout.as_str()),
        (0, "place once, before the value\nadded\n"),
        "`a op= b` evaluates `a` once, then `b`"
    );
}

const MATH: &str = r#"const math := scope "std/math";

const main := fn() {
    let offset: s32 = -7;
    let two: s32 = 2;
    let seven: s32 = 7;
    let eight: s32 = 8;
    let minimum: s64 = s64.minimum;
    let minus_one: s64 = -1;
    report(math.div_truncate(offset, two) == -3, "div_truncate\n");
    report(math.div_floor(offset, two) == -4, "div_floor\n");
    report(math.div_euclid(offset, two) == -4, "div_euclid\n");
    report(math.rem_truncate(offset, two) == -1, "rem_truncate\n");
    report(math.rem_floor(offset, two) == 1, "rem_floor\n");
    report(math.rem_euclid(offset, two) == 1, "rem_euclid\n");
    report(math.div_ceil(seven, two) == 4, "div_ceil\n");
    report(math.div_exact(eight, two) == 4, "div_exact\n");
    report(math.rem_truncate(minimum, minus_one) == 0, "rem_truncate of the minimum\n");
    report(math.rem_floor(minimum, minus_one) == 0, "rem_floor of the minimum\n");
    report(math.rem_euclid(minimum, minus_one) == 0, "rem_euclid of the minimum\n");
    report(math.bits(offset) == 4294967289, "bits\n");
};
"#;
const MATH_OUTPUT: &str = "div_truncate\ndiv_floor\ndiv_euclid\nrem_truncate\nrem_floor\nrem_euclid\ndiv_ceil\ndiv_exact\n\
rem_truncate of the minimum\nrem_floor of the minimum\nrem_euclid of the minimum\nbits\n";

#[test]
fn r116_math_names_every_rounding_and_its_edges() {
    let (_, result) = run_program("r116_math", &reporting(MATH));
    assert_eq!((result.code, result.stdout.as_str()), (0, MATH_OUTPUT), "the `math` divisions, remainders and bits");
    for function in ["div_truncate", "div_floor", "div_ceil", "div_exact", "div_euclid"] {
        let source = format!(
            "scope main;\n\nconst math := scope \"std/math\";\n\nconst apply := fn(left: s64, right: s64) -> s64 {{\n    return math.{function}(left, right);\n}};\n\nconst main := fn() {{\n    let result := apply(s64.minimum, -1);\n}};\n"
        );
        assert_trap_kind(&format!("r116_trap_{function}"), &source, "overflow");
    }
}

const SHIFTS: &str = r#"const math := scope "std/math";

const main := fn() {
    let high: u8 = 129;
    let width: u64 = 31;
    let unit: u32 = 1;
    let three: u32 = 3;
    let offset: s32 = -7;
    report(high << 1 == 2, "shift discards\n");
    report(unit << width == 2147483648, "shift by u64\n");
    report(math.shl_exact(unit, three) == 8, "shl_exact\n");
    report(math.shift_right_arithmetic(offset, unit) == -4, "shift_right_arithmetic\n");
};
"#;

#[test]
fn r116_shifts_discard_and_trap_past_the_width() {
    let (_, result) = run_program("r116_shifts", &reporting(SHIFTS));
    assert_eq!(
        (result.code, result.stdout.as_str()),
        (0, "shift discards\nshift by u64\nshl_exact\nshift_right_arithmetic\n"),
        "discarding shifts, a `u64` amount on a `u32` and the `math` shifts"
    );
    let past = "scope main;\n\nconst apply := fn(value: u32, amount: u64) -> u32 {\n    return value << amount;\n};\n\nconst main := fn() {\n    let result := apply(1, 32);\n};\n";
    assert_traps("r116_trap_shift", past, "shift", "value << amount");
    let exact = "scope main;\n\nconst math := scope \"std/math\";\n\nconst apply := fn(value: u32, amount: u32) -> u32 {\n    return math.shl_exact(value, amount);\n};\n\nconst main := fn() {\n    let result := apply(2147483648, 1);\n};\n";
    assert_trap_kind("r116_trap_shl_exact", exact, "overflow");
}

const FLOATS: &str = r#"const apply := fn(zero: f64, one: f64) {
    report(one / zero == f64.infinity, "infinity\n");
    let nan := zero / zero;
    report(nan != nan, "nan\n");
    let negative := -zero;
    report(negative == 0.0 and one / negative == -f64.infinity, "negative zero\n");
    report(one > zero and zero < one and one >= one and zero <= zero, "compare\n");
};

const main := fn() {
    apply(0.0, 1.0);
};
"#;

#[test]
fn r116_float_division_and_negation_follow_ieee_754() {
    let (_, result) = run_program("r116_floats", &reporting(FLOATS));
    assert_eq!(
        (result.code, result.stdout.as_str()),
        (0, "infinity\nnan\nnegative zero\ncompare\n"),
        "an infinity, a NaN and `-0.0`"
    );
}

const FAMILY: &str = r#"const Row := struct {
    base: u64;
};

const Grid := struct {
    base: u64;
};

const Grid.(_[_]) := fn(grid: *Grid, row: u64) -> Row {
    return .{ base = grid.base + row };
};

const Row.(_[_]) := fn(row: *Row, column: u64) -> u64 {
    return row.base + column;
};

const Grid.(_[_][_]) := fn(grid: *Grid, row: u64, column: u64) -> u64 {
    return grid.base + row + column + 100;
};

const Board := struct {
    base: u64;
};

const Board.(_[_]) := fn(board: *Board, row: u64) -> Row {
    return .{ base = board.base + row };
};

const Board.(_[_][_]) := fn(board: *Board, row: u64, column: u8) -> u64 {
    return board.base + row + 100;
};

const main := fn() {
    let grid: Grid = .{ base = 1 };
    report(grid[1][2] == 104, "one composite call\n");
    let board: Board = .{ base = 1 };
    let column: u64 = 2;
    report(board[1][column] == 4, "a composite whose signature does not fit leaves the parts\n");
    report((grid[1])[2] == 4, "parentheses break the shape\n");
    let table: u64[3][2] = .{ .{ 1, 2 }, .{ 3, 4 }, .{ 5, 6 } };
    report(table[2][1] == 6, "an array of arrays\n");
    let row := table[1..][0];
    report(row[1] == 4, "a slice, then an index\n");
};
"#;

#[test]
fn r270_family_longest_fitting_name_wins_and_otherwise_the_parts_apply() {
    let (_, result) = run_program("r270_family", &reporting(FAMILY));
    assert_eq!(
        (result.code, result.stdout.as_str()),
        (
            0,
            "one composite call\na composite whose signature does not fit leaves the parts\nparentheses break the shape\n\
             an array of arrays\na slice, then an index\n"
        ),
        "the composite answers `grid[1][2]`, its parts the rest"
    );
}
