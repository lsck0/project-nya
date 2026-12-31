//! The command table, its flags and exit codes, and what `nya run` and `nya build` give, through `cli::run`.

use std::collections::BTreeSet;
use std::io;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fuzz::checkout::std_write;
use harness::jobs::{Executor, SIMULATED_JOB_NS, THREAD_COUNT_MAX, ThreadExecutor};
use harness::sim::{
    Clock, Console, DirectoryEntry, EntryKind, Environment, FaultKind, FaultPoints, Faults, FileLock, FileSystem,
    LocalSocket, LocalStream, Platform, ProcessCommand, ProcessOutput, ProcessStream, Processes, Random, RealClock,
    RealEnvironment, RealFileSystem, RealLocalSocket, SIMULATED_CURRENT_DIRECTORY, Seed, SeededTest, SimulatedConsole,
    SimulatedEnvironment, SimulatedProcesses, StreamedRun, directory_copy, files_remove, seeds_pick,
};

const SOURCE_PATH: &str = "/project/main.nl";
const SOURCE: &[u8] = b"scope main;\n";
const HEADER_PATH: &str = "/project/limits.h";
const HEADER: &[u8] = b"#define LIMIT 4\n";
const CRASH_DIRECTORY: &str = "/project/out/crash/compiler";
const EXIT_USAGE: u8 = 2;
const EXIT_INTERNAL: u8 = 4;
const COMMIT_HEX_LENGTH: usize = 40;
/// The declared commands that land after P1a, each with a line that parses and a phase still ahead, `fix` without a
/// path and a query of P5 among them; each exits 2 naming its phase, R-337.
const COMMANDS_LATER: &[&[&str]] = &[
    &["watch", SOURCE_PATH],
    &["doc"],
    &["test", SOURCE_PATH, "affected"],
    &["fuzz", SOURCE_PATH],
    &["bench", SOURCE_PATH],
    &["explain", "N0001"],
    &["fix"],
    &["query", "callers", "main"],
    &["eval", "1", "-in", SOURCE_PATH],
    &["mcp"],
    &["update", "github.com/lsck0/sdl"],
    &["debug", SOURCE_PATH],
    &["crash", "/project/report.json"],
    &["version", "+skill"],
];

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The real platform with its console captured, for the lines that build and run hello.
fn platform_real() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    (Platform { console: console.clone(), ..crate::process::platform_limited() }, console)
}

/// Where the schema test builds a copy of hello, so no other test's build of `examples/hello` races its `out/`.
const HELLO_PATH: &str = "target/cli_events/main.nl";
const HELLO_SOURCE: &[u8] = include_bytes!("../../examples/hello/main.nl");
/// The schema test's program with a test, in a directory of its own, since its marks go beside it.
const TESTED_PATH: &str = "target/cli_events/tested/main.nl";
const TESTED_SOURCE: &[u8] = b"scope main;\n\n#test\nconst passes := fn() { };\n\nconst main := fn() { };\n";

/// Where the job crash test writes its projects, one per command and thread count.
const CRASH_PROJECT_PATH: &str = "target/cli_crash";

/// A simulated platform holding the one source file and the one C header, with its console.
fn platform_simulated() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::simulated(Seed(1), Faults::NONE) };
    platform.files.write(Path::new(SOURCE_PATH), SOURCE).expect("the simulated file system writes");
    platform.files.write(Path::new(HEADER_PATH), HEADER).expect("the simulated file system writes");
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
    let version = nya_bin_run(&Platform::real(), ".", &["version"]);
    assert_eq!(version.code, Some(0));
    let output = String::from_utf8(version.stdout).expect("version prints UTF-8");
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
        &["check", "-help", "-format", "json"],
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
        &["-help", "-format", "json"],
        &["check", SOURCE_PATH, "-compiler_dump", "tokens", "-format", "json"],
        &["check", "/project/other.nl", "-format", "json"],
        &["format", "+check", "/project/unformatted.nl", "-format", "json"],
        &["query", "symbols", "main", "-format", "json"],
        &["frobnicate", "-format", "json"],
        &["run", HELLO_PATH, "-format", "json"],
        &["test", TESTED_PATH, "-format", "json"],
    ];
    let mut seen = Vec::new();
    for line in lines {
        let runs_program = ["run", "test"].contains(&line[0]);
        let (platform, console) = if runs_program { platform_real() } else { platform_simulated() };
        if runs_program {
            platform.files.write(Path::new(HELLO_PATH), HELLO_SOURCE).expect("the copy of hello writes");
            platform.files.write(Path::new(TESTED_PATH), TESTED_SOURCE).expect("the tested program writes");
        } else {
            for (path, text) in
                [("other.nl", "const x := 1;\n"), ("unformatted.nl", "scope unformatted;\nconst x:=1;\n")]
            {
                let path = Path::new("/project").join(path);
                platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
            }
        }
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

/// The day count from 1970-01-01 of a civil date, Howard Hinnant's `days_from_civil`, the inverse of what
/// `crates/nya/build.rs` formats with.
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
    let version = nya_bin_run(&platform, ".", &["version", "-format", "json"]);
    let version = String::from_utf8(version.stdout).expect("json lines are UTF-8");
    let event = version.lines().next().expect("the version event");
    let event: serde_json::Value = serde_json::from_str(event).expect("one JSON event");
    let built = event["built"].as_str().expect("the build's time");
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
    let faults = Faults::NONE.with(FaultKind::ReadError, 1000);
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
    for (command, expected) in [
        ("version", "nya version: runs no stage `tokens` to dump, it dumps none\n"),
        ("format", "nya format: runs no stage `load` to dump, it dumps tokens, syntax, format\n"),
    ] {
        let (platform, console) = platform_simulated();
        let stage = if command == "version" { "tokens" } else { "load" };
        assert_eq!(cli::run(&arguments(&[command, "-compiler_dump", stage]), &platform), EXIT_USAGE);
        assert_eq!(String::from_utf8(console.error()).expect("the error is UTF-8"), expected);
    }
}

/// The `dump` events of one `nya check` of `source` at `/project/main.nl` dumping `stage`, and its exit code.
fn check_dumps(source: &[u8], stage: &str) -> (u8, Vec<serde_json::Value>) {
    let (platform, console) = platform_simulated();
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let code = cli::run(&arguments(&["check", SOURCE_PATH, "-compiler_dump", stage, "-format", "json"]), &platform);
    (code, json_events(&console).into_iter().filter(|event| event["event"] == "dump").collect())
}

/// A directory that stands as a scope has a row beside the files', with the scopes it holds, R-021.
#[test]
fn load_dump_names_each_directory_s_scopes() {
    let (platform, console) = platform_simulated();
    let files = [
        (SOURCE_PATH, "scope main;\nconst parts := scope \"parts\";\n"),
        ("/project/parts/wheel.nl", "scope wheel;\n"),
        ("/project/parts/axle.nl", "scope axle;\n"),
        ("/project/parts/small/bolt.nl", "scope bolt;\n"),
    ];
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let line = ["check", SOURCE_PATH, "-compiler_dump", "load", "-format", "json"];
    assert_eq!(cli::run(&arguments(&line), &platform), 0);
    let directories: Vec<(String, serde_json::Value)> = json_events(&console)
        .into_iter()
        .filter(|event| event["event"] == "dump" && event["status"] == "directory")
        .map(|event| (event["path"].as_str().unwrap_or_default().to_owned(), event["scopes"].clone()))
        .collect();
    let wanted = [
        ("/project/parts".to_owned(), serde_json::json!(["axle", "small", "wheel"])),
        ("/project/parts/small".to_owned(), serde_json::json!(["bolt"])),
    ];
    assert_eq!(directories, wanted);
}

#[test]
fn check_lowers_a_program_that_checks_and_dumps_its_ir() {
    let source = b"scope main;\nconst twice := fn(value: u32) -> u32 {\n    return value;\n};\n";
    let (code, dumps) = check_dumps(source, "codegen");
    assert_eq!(code, 0);
    assert!(!dumps.is_empty(), "a program that checks lowers");
    assert!(dumps.iter().all(|dump| dump["stage"] == "codegen"), "{dumps:?}");
    assert!(dumps.iter().all(|dump| dump["function"].as_str().is_some_and(|name| name.contains("twice"))), "{dumps:?}");
    let opcodes: Vec<&str> = dumps.iter().filter_map(|dump| dump["opcode"].as_str()).collect();
    assert_eq!(opcodes.last(), Some(&"return"), "the body ends in its return: {opcodes:?}");
    let itself = b"scope main;\nconst twice := fn(value: u32) -> u32 {\n    return twice(value);\n};\n";
    let (code, dumps) = check_dumps(itself, "codegen");
    let opcodes: Vec<&str> = dumps.iter().filter_map(|dump| dump["opcode"].as_str()).collect();
    assert_eq!((code, opcodes.last()), (0, Some(&"tail_call")), "a call of itself takes its frame: {opcodes:?}");
    let wrong = b"scope main;\nconst low := fn(count: u64) -> u8 {\n    return count;\n};\n";
    let (code, dumps) = check_dumps(wrong, "codegen");
    assert_eq!((code, dumps.len()), (1, 0), "a program with an error lowers nothing");
}

/// The driver gives each trap site its place in the file, R-121: the functions of two files, one of `std/` that the
/// program calls, behind a mark, and a function after others, each at the token whose check fails.
#[test]
fn codegen_dump_places_each_trap_site_in_its_file() {
    const JOINED: &str = "\n@precedence(.add)\npub const String.(_ + _) := fn(left: String, right: String) -> String {\n    \
                          let count := left.count + right.count;\n    return left;\n};\n";
    let (platform, console) = platform_with_std_console();
    let core_path = "/toolchain/language/core.nl";
    let mut core = platform.files.read(Path::new(core_path)).expect("the copied core reads");
    core.extend_from_slice(JOINED.as_bytes());
    platform.files.write(Path::new(core_path), &core).expect("the simulated file system writes");
    let source = "scope main;\n\nconst first := fn(value: u8) -> u8 {\n    return value + 1;\n};\n\n\
                  // A comment before it is part of no declaration.\nconst second := fn(value: u8) -> u8 {\n    \
                  let twice := value * 2;\n    return twice - value;\n};\n\n\
                  const both := fn(left: String, right: String) -> String {\n    return left + right;\n};\n";
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let line = ["check", SOURCE_PATH, "-compiler_dump", "codegen", "-format", "json"];
    assert_eq!(cli::run(&arguments(&line), &platform), 0);
    let sites: BTreeSet<(String, String, u64, u64)> = json_events(&console)
        .iter()
        .filter(|event| event["event"] == "dump" && event["line"].is_u64())
        .map(|event| {
            let text = |name: &str| event[name].as_str().unwrap_or_default().to_owned();
            let number = |name: &str| event[name].as_u64().unwrap_or_default();
            (text("opcode"), text("path"), number("line"), number("column"))
        })
        .collect();
    let place = |opcode: &str, path: &str, text: &[u8], needle: &str| {
        let text = std::str::from_utf8(text).expect("the file is UTF-8");
        let before = &text[..text.rfind(needle).expect("the needle stands in the file") + needle.len() - 1];
        let column = before.len() - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
        (opcode.to_owned(), path.to_owned(), before.matches('\n').count() as u64 + 1, column as u64)
    };
    let expected = BTreeSet::from([
        place("add", core_path, &core, "left.count +"),
        place("add", SOURCE_PATH, source.as_bytes(), "return value +"),
        place("multiply", SOURCE_PATH, source.as_bytes(), "value *"),
        place("subtract", SOURCE_PATH, source.as_bytes(), "twice -"),
    ]);
    assert_eq!(sites, expected);
    let line = ["check", SOURCE_PATH, "-compiler_dump", "codegen", "-format", "short"];
    let before = console.output().len();
    assert_eq!(cli::run(&arguments(&line), &platform), 0);
    let text = String::from_utf8_lossy(&console.output()[before..]).into_owned();
    assert!(
        text.lines().any(|line| line.contains(" = add u8 ") && line.ends_with(" at /project/main.nl:4:18")),
        "{text}"
    );
}

#[test]
fn check_dumps_one_event_per_syntax_node() {
    let source = b"scope main;\nconst f := fn(a: u32, b: u32) -> u32 {\n    return f(a, 1);\n};\n";
    let (code, dumps) = check_dumps(source, "syntax");
    assert_eq!(code, 0);
    let tree = frontend::syntax::parse(source, frontend::diagnostic::FileId(0), "main");
    assert_eq!(dumps.len() as u32, tree.count() - 1, "one dump event per node but the root");
    assert!(dumps.iter().all(|dump| dump["stage"] == "syntax"));
    assert_eq!((dumps[0]["kind"].as_str(), dumps[0]["depth"].as_u64()), (Some("scope_line"), Some(0)));
    assert!(dumps.iter().any(|dump| dump["kind"] == "call" && dump["text"] == "f"));
}

#[test]
fn check_dumps_the_formatted_lines_with_an_erroneous_statement_as_written() {
    let (code, dumps) = check_dumps(b"scope main;\nconst x:=2;\n", "format");
    assert_eq!(code, 0);
    let texts: Vec<&str> = dumps.iter().filter_map(|dump| dump["text"].as_str()).collect();
    assert_eq!(texts, ["scope main;", "const x := 2;"]);
    assert!(dumps.iter().all(|dump| dump["stage"] == "format" && dump["level"] == 0));
    let (code, dumps) = check_dumps(b"scope main;\nconst y:=1;\nconst x :=  (;\n", "format");
    let texts: Vec<&str> = dumps.iter().filter_map(|dump| dump["text"].as_str()).collect();
    assert_eq!(code, 1);
    assert_eq!(texts, ["scope main;", "const y := 1;", "const x :=  (;"], "the statement with the error is as written");
}

#[test]
fn check_reports_the_parser_diagnostics() {
    let (platform, console) = platform_simulated();
    platform.files.write(Path::new(SOURCE_PATH), b"scope main;\nlet a := 1 b\nlet c := (;\n").expect("writes");
    assert_eq!(cli::run(&arguments(&["check", SOURCE_PATH, "-format", "json"]), &platform), 1);
    let codes: Vec<serde_json::Value> = json_events(&console)
        .into_iter()
        .filter(|event| event["event"] == "diagnostic")
        .map(|event| event["code"].clone())
        .collect();
    assert_eq!(codes, ["N0003", "N0003"]);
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
    let run = serde_json::json!({ "build": cli::BuildMetadata::UNSTAMPED.line(), "seed": platform.seed.0 });
    assert_eq!(trace["otherData"], run, "the trace names the build and the seed it comes from");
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

/// A job's panic at a probe, in the loader's jobs, codegen's and the formatter's, is one crash at any thread count:
/// exit 4, one report holding the panic's location, the faulted probe open under its command's and each source read,
/// and the replay line.
#[test]
fn compiler_fault_in_a_job_writes_its_report_at_any_thread_count() {
    let cases = [
        ("check", "check", "load.read", false),
        ("build", "build", "codegen", true),
        ("format", "format.command", "format.file", false),
    ];
    for (command, command_probe, probe, sources_read) in cases {
        for threads in ["1", "4"] {
            let (platform, console) = platform_real();
            let directory = Path::new(CRASH_PROJECT_PATH).join(format!("{command}_{threads}"));
            files_remove(platform.files.as_ref(), &directory).expect("the last run's project is removed");
            let source = directory.join("main.nl");
            platform.files.write(&source, HELLO_SOURCE).expect("the program writes");
            let source = source.to_string_lossy().into_owned();
            let line = [command, &source, "-compiler_fault", probe, "-compiler_threads", threads];
            assert_eq!(cli::run(&arguments(&line), &platform), EXIT_INTERNAL, "{line:?}");
            let error = String::from_utf8(console.error()).expect("the error is UTF-8");
            assert!(error.contains(&format!("fault injected at probe {probe}")), "{error}");
            assert!(error.contains("\nreplay: nya ") && error.contains("the crash report: "), "{error}");
            assert!(error.ends_with("\nsend both to https://github.com/lsck0/project-nya/issues\n"), "{error}");

            let reports = platform.files.read_dir(&directory.join("out/crash/compiler")).expect("a report is written");
            assert_eq!(reports.len(), 1, "{line:?} writes one report");
            let report: serde_json::Value =
                serde_json::from_slice(&platform.files.read(&reports[0]).expect("the report reads")).expect("JSON");
            assert!(report["location"].as_str().is_some_and(|location| location.contains("trace.rs")), "{report:#}");
            let stacks: Vec<Vec<&str>> = report["stacks"]
                .as_array()
                .expect("the report holds its stacks")
                .iter()
                .map(|stack| {
                    stack["probes"].as_array().into_iter().flatten().filter_map(|probe| probe.as_str()).collect()
                })
                .collect();
            assert!(stacks.iter().any(|stack| stack.first() == Some(&command_probe)), "{line:?}: {stacks:?}");
            assert!(stacks.iter().any(|stack| stack.last() == Some(&probe)), "{line:?}: {stacks:?}");
            for stack in &stacks {
                assert!(
                    stack.iter().filter(|open| **open == probe).count() <= 1,
                    "{line:?} nests siblings: {stacks:?}"
                );
            }
            let inputs = report["inputs"].as_array().expect("the report names its inputs");
            let main_read =
                inputs.iter().any(|input| input["path"].as_str().is_some_and(|path| path.ends_with("main.nl")));
            assert_eq!(main_read, sources_read, "{line:?}: {inputs:?}");
        }
    }
}

#[test]
fn compiler_threads_past_the_executors_most_is_a_usage_error() {
    for threads in ["256", "18446744073709551615"] {
        let (platform, console) = platform_real();
        let line = ["check", SOURCE_PATH, "-compiler_threads", threads];
        assert_eq!(cli::run(&arguments(&line), &platform), EXIT_USAGE);
        let error = String::from_utf8(console.error()).expect("the error is UTF-8");
        assert!(error.contains("-compiler_threads is at most 255"), "{error}");
    }
}

/// A host with more threads than an executor runs gets the most it runs, not the executor's refusal.
#[test]
fn host_of_more_threads_than_an_executor_runs_still_checks() {
    let (simulated, console) = platform_simulated();
    let environment = Arc::new(SimulatedEnvironment::new(Vec::new(), Vec::new(), THREAD_COUNT_MAX + 1));
    let platform = Platform { simulated: false, environment, ..simulated };
    let code = cli::run(&arguments(&["check", SOURCE_PATH]), &platform);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&console.error()));
}

/// A simulated run schedules its jobs on the platform's own clock, which nothing else moves without faults.
#[test]
fn simulated_run_moves_the_platforms_clock() {
    let (platform, _) = platform_simulated();
    assert_eq!(platform.clock.now_ns(), 0);
    assert_eq!(cli::run(&arguments(&["check", SOURCE_PATH]), &platform), 0);
    assert!(platform.clock.now_ns() >= SIMULATED_JOB_NS, "the clock stands at {} ns", platform.clock.now_ns());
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
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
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

    fn output_error(&self) -> Option<String> {
        None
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

/// A simulated platform over `console` holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`.
fn platform_simulated_with_std(console: Arc<dyn Console>) -> Platform {
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform =
        Platform { console, environment: Arc::new(environment), ..Platform::simulated(Seed(1), Faults::NONE) };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform
}

/// The real platform with its console captured.
fn platform_real_captured() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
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
        .run(&crate::process::core_limited(&ProcessCommand {
            program: PathBuf::from(path),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
        }))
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

/// The `nya` executable `cargo xtask ci` builds and exports as `NYA_BIN`, run in `directory`.
fn nya_bin_run(platform: &Platform, directory: &str, words: &[&str]) -> ProcessOutput {
    let program = platform
        .environment
        .variable("NYA_BIN")
        .expect("NYA_BIN is unset: `cargo xtask test cli` builds nya and sets it");
    platform
        .processes
        .run(&crate::process::core_limited(&ProcessCommand {
            program: PathBuf::from(program),
            arguments: arguments(words),
            directory: Some(PathBuf::from(directory)),
            environment: Vec::new(),
        }))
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
        let line = ["run", source_path.as_str(), mode, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        assert_eq!(code, EXIT_SUCCESS, "nya run {mode}");
        assert_eq!(output_text(&events, "stdout"), WRITE_OUTPUT, "nya run {mode} runs the program");
        let ran = platform.files.read(Path::new(&executable_path)).expect("nya run wrote the executable ahead of time");
        let output = executable_run(&platform, &executable_path);
        assert_eq!(output.code, Some(0), "{mode}: the executable runs alone");
        assert_eq!(String::from_utf8_lossy(&output.stdout), WRITE_OUTPUT, "{mode}: it prints the same line");
        platform.files.remove_file(Path::new(&executable_path)).expect("the executable is removed");
        let (platform, _) = platform_real_captured();
        assert_eq!(cli::run(&arguments(&["build", &source_path, mode]), &platform), EXIT_SUCCESS);
        let built = platform.files.read(Path::new(&executable_path)).expect("nya build writes the executable");
        assert!(built == ran, "{mode}: nya run ran the executable nya build writes");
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
    let landed_simulated: &[&[&str]] =
        &[&["lsp"], &["develop", "corpus", "-lines", "10", "-seed", "1"], &["bind", HEADER_PATH]];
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
        &["build", SOURCE_PATH, "fastest"],
        &["build", "release", SOURCE_PATH],
        &["build", SOURCE_PATH, "debug", "release"],
        &["check", SOURCE_PATH, "+strict"],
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

/// What `cli::commands::parse` makes of a line, `nya` and its program name left out.
fn line_parsed(line: &str) -> Result<cli::commands::Invocation, cli::commands::Usage> {
    let environment = SimulatedEnvironment::new(Vec::new(), Vec::new(), 1);
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    match cli::commands::parse(&words, &environment)? {
        cli::commands::Parsed::Run(invocation) => Ok(invocation),
        cli::commands::Parsed::Help(_) => panic!("nya {line} asks for help"),
    }
}

/// What the default build program says to a line it refuses.
fn line_refused(line: &str) -> String {
    let invocation =
        line_parsed(line).unwrap_or_else(|usage| panic!("nya {line} is no usage error of nya's: {}", usage.0));
    invocation.words_check().err().unwrap_or_else(|| panic!("nya {line} is refused")).0
}

#[test]
fn r001_a_path_is_written_as_one_and_the_build_program_gets_the_other_words() {
    for path in ["main.nl", "examples/hello", "game/", "./game", ".", "..", "nl.fold.ni"] {
        let invocation = line_parsed(&format!("build {path} release -target wasm64-web")).expect("parses");
        assert_eq!(invocation.positionals, [path]);
        assert_eq!(invocation.build_arguments, ["release"]);
        assert_eq!(invocation.text("target"), Some("wasm64-web"));
    }
    let invocation = line_parsed("build release").expect("parses");
    assert!(invocation.positionals.is_empty(), "a word is no path");
    assert_eq!(invocation.kind_named(), Some("release"));
    let own = line_parsed("build game/ nightly -jobs 4 main.nl +fast").expect("a project's own words parse");
    assert_eq!(own.positionals, ["game/"]);
    assert_eq!(own.build_arguments, ["nightly", "-jobs", "4", "main.nl", "+fast"]);
    assert_eq!(line_parsed("build x/").expect("parses").kind_named(), None);
}

#[test]
fn r440_the_default_build_program_refuses_a_word_it_does_not_know_and_names_those_it_does() {
    let unknown = line_refused("build releasee");
    assert!(unknown.contains("knows no word `releasee`; did you mean `release`?"), "{unknown}");
    assert!(unknown.contains("it knows debug, dev, release, profile;"), "{unknown}");
    assert!(unknown.ends_with("usage: nya build [path] [debug|dev|release|profile] [-target <target>]"), "{unknown}");
    assert!(line_refused("test main.nl nightly").contains("coverage, affected, reference, mutants"));
    assert!(line_refused("run release main.nl").contains("a path stands first, before `release`"));
    assert!(line_refused("check a.nl b.nl").contains("`b.nl` stands beside `a.nl`"));
    assert!(line_refused("build debug release").contains("takes one kind of build, and `debug` and `release` are two"));
    assert!(line_parsed("test main.nl release affected mutants").expect("parses").words_check().is_ok());
}

/// A flag that `nya` took before the build program read the line, a line that gives it, and what the refusal says.
struct RetiredFlag {
    line: &'static str,
    place: &'static str,
}

#[test]
fn r001_a_retired_flag_names_what_took_its_place() {
    let retired = [
        RetiredFlag { line: "build -mode release", place: "nya build release\n" },
        RetiredFlag { line: "build main.nl -mode release", place: "nya build main.nl release\n" },
        RetiredFlag { line: "run -mode dev main.nl", place: "nya run main.nl dev\n" },
        RetiredFlag { line: "run main.nl -mode fastest", place: "nya run main.nl release\n" },
        RetiredFlag { line: "check +all_targets", place: "`build.check` in build.nl states the targets to check" },
        RetiredFlag { line: "check +context", place: "nya query context lists the context fields" },
        RetiredFlag { line: "run -record out/run", place: "nya debug -record <file> records a run" },
        RetiredFlag { line: "watch +test", place: "nya watch test\n" },
        RetiredFlag { line: "test +affected", place: "nya test affected\n" },
        RetiredFlag { line: "test -seeds 4", place: "`build.test` in build.nl states it" },
        RetiredFlag { line: "fuzz -runs 4", place: "`build.fuzz` in build.nl states it" },
        RetiredFlag { line: "test -timeout 4", place: "`build.test` in build.nl states it" },
    ];
    for RetiredFlag { line, place } in retired {
        let refusal = line_refused(line);
        assert!(refusal.contains(": unknown flag `"), "{refusal}");
        assert!(refusal.contains(place), "nya {line}: {refusal}");
    }
}

#[test]
fn r144_a_warning_fails_the_word_release_in_place_of_the_flag_strict() {
    let refusal = line_refused("check main.nl +strict");
    assert!(refusal.contains(": unknown flag `strict`"), "{refusal}");
    assert!(refusal.contains("nya check main.nl release\n"), "{refusal}");
    assert!(line_parsed("check main.nl release").expect("parses").words_check().is_ok());
}

/// The names between the braces of `const <name> := enum u8 {` in `source`, one variant to a line.
fn variants_of(source: &str, name: &str) -> Vec<String> {
    let head = format!("const {name} := enum u8 {{");
    let body = source.split(&head).nth(1).unwrap_or_else(|| panic!("default.nl declares {name}"));
    let body = body.split("};").next().expect("the enum ends");
    let variants = body.lines().filter_map(|line| line.trim().strip_suffix(';'));
    variants
        .filter(|variant| variant.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_'))
        .map(str::to_owned)
        .collect()
}

/// Until P5 runs the default build program, `cli::commands` states its words itself, R-440.
#[test]
fn r440_the_words_of_the_command_table_are_those_of_the_default_build_program() {
    let bytes = RealFileSystem::new().read(Path::new("lib/std/build/default.nl")).expect("the default program reads");
    let source = String::from_utf8(bytes).expect("it is UTF-8");
    for command in cli::commands::COMMANDS.iter().filter(|command| !command.words.is_empty()) {
        let enum_name = match command.name {
            "watch" => "WatchWord",
            "test" => "TestWord",
            _ => "Kind",
        };
        let table: Vec<&str> = command.words.iter().map(|word| word.name).collect();
        assert_eq!(
            table,
            variants_of(&source, enum_name),
            "nya {}: the table and `{enum_name}` of default.nl",
            command.name
        );
    }
}

#[test]
fn r440_a_word_goes_to_the_project_s_build_program_or_the_default_one() {
    let refusal = |words: &[&str], files: &[&str]| {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        for path in files {
            platform.files.write(Path::new(path), WRITE_SOURCE).expect("the simulated file system writes");
        }
        let code = cli::run(&arguments(words), &platform);
        assert_eq!(code, EXIT_USAGE, "nya {}", words.join(" "));
        String::from_utf8_lossy(&console.error()).into_owned()
    };
    let own: &[&str] = &["/project/game/build.nl", "/project/game/src/main.nl"];
    let without: &[&str] = &["/project/game/src/main.nl"];
    for command in ["build", "run", "watch", "check", "test", "fuzz", "bench", "debug"] {
        let words = [command, "/project/game", "nightly"];
        assert!(refusal(&words, own).contains("not supported yet: P"), "{command}: its own build.nl reads the word");
        if ["build", "run", "check"].contains(&command) {
            for word in ["dev", "release", "profile"] {
                let read = refusal(&[command, "/project/game", word], own);
                assert!(read.contains("not supported yet: P5"), "{command} {word}: no default word's phase: {read}");
            }
        }
        let refused = refusal(&words, without);
        assert!(refused.contains("the default build program knows no word `nightly`"), "{refused}");
        assert!(refused.contains("it knows debug, dev, release, profile"), "{refused}");
    }
    let retired = refusal(&["build", SOURCE_PATH, "-mode", "release"], &[SOURCE_PATH]);
    assert!(retired.contains(&format!("a word says it: nya build {SOURCE_PATH} release\n")), "{retired}");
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

/// A `main` whose body is forgotten is no missing `main`: the error stands at it and asks for the body.
#[test]
fn run_of_a_main_without_a_body_points_at_it() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_simulated_with_std(console.clone());
    let source = b"scope main;\n\nconst main := fn();\n";
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let line = ["run", SOURCE_PATH, "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    let diagnostic = events.iter().find(|event| event["event"] == "diagnostic").expect("a diagnostic");
    assert_eq!((code, diagnostic["code"].as_str()), (EXIT_PROGRAM, Some("N0021")));
    assert_eq!(diagnostic["spans"][0]["line"], 3, "{diagnostic}");
    assert!(diagnostic["message"].as_str().is_some_and(|message| message.contains("no body")), "{diagnostic}");
}

/// The exit code and the diagnostics of `nya <command>` over a root file of `body` below its scope line.
fn root_diagnostics(command: &str, body: &str) -> (u8, Vec<serde_json::Value>, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_simulated_with_std(console.clone());
    let source = format!("scope main;\n\n{body}\n");
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let line = [command, SOURCE_PATH, "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    let diagnostics = events.into_iter().filter(|event| event["event"] == "diagnostic").collect();
    (code, diagnostics, String::from_utf8_lossy(&console.error()).into_owned())
}

/// A `main` that no program starts with, R-242, is an error at its name, of `nya check` too, which an editor shows.
#[test]
fn a_main_of_another_type_is_an_error_at_its_name() {
    let mains = [
        ("const main := fn(count: u32) {};", "fn(u32) -> void"),
        ("const main := fn() -> u32 { return 0; };", "fn() -> u32"),
        ("const main := fn(count: u32) -> u32 { return count; };", "fn(u32) -> u32"),
    ];
    for (body, shown) in mains {
        for command in ["check", "build", "run"] {
            let (code, diagnostics, _) = root_diagnostics(command, body);
            assert_eq!((code, diagnostics.len()), (EXIT_PROGRAM, 1), "nya {command} of {body}: {diagnostics:?}");
            let diagnostic = &diagnostics[0];
            assert_eq!(diagnostic["code"], "N0021", "{diagnostic}");
            let span = &diagnostic["spans"][0];
            assert_eq!((span["line"].as_u64(), span["column"].as_u64()), (Some(3), Some(7)), "{diagnostic}");
            assert_eq!(span["text"], "main", "{diagnostic}");
            let message = diagnostic["message"].as_str().unwrap_or_default();
            assert!(message.contains(&format!("`{shown}`")), "{message}");
        }
    }
}

/// `nya check` asks no file for a `main`, R-008, and a run names the declaration that was meant to be one.
#[test]
fn a_run_without_main_points_at_what_was_meant_to_be_it() {
    let mains = [("const Main := fn() {};", "Main", "rename"), ("const main := 3;", "main", "no function")];
    for (body, name, said) in mains {
        let (code, diagnostics, _) = root_diagnostics("check", body);
        assert_eq!((code, diagnostics.len()), (0, 0), "nya check of {body}: {diagnostics:?}");
        let (code, diagnostics, _) = root_diagnostics("run", body);
        assert_eq!((code, diagnostics.len()), (EXIT_PROGRAM, 1), "nya run of {body}: {diagnostics:?}");
        let diagnostic = &diagnostics[0];
        assert_eq!((&diagnostic["code"], &diagnostic["spans"][0]["text"]), (&"N0021".into(), &name.into()));
        assert!(diagnostic.to_string().contains(said), "{diagnostic}");
    }
}

/// The forms of R-242 that a later phase starts check, and a run says which phase that is.
#[test]
fn a_main_that_gives_a_result_waits_for_its_phase() {
    let result = "const Failed := union { bad; };\n\nconst main := fn() -> Result(void, Failed) {\n    \
                  return .error(.bad);\n};";
    let endless = "const main := fn() -> noreturn {\n    loop {}\n};";
    for (body, place) in [(result, "main.nl:5:7"), (endless, "main.nl:3:7")] {
        let (code, diagnostics, error) = root_diagnostics("check", body);
        assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?} {error}");
        let (code, diagnostics, error) = root_diagnostics("run", body);
        assert_eq!((code, diagnostics.len()), (EXIT_USAGE, 0), "{diagnostics:?} {error}");
        assert!(error.contains("not supported yet: P6, `main` whose return type is not `void` at "), "{error}");
        assert!(error.contains(place), "{error}");
    }
}

/// A root without `main` is one coded error at the root file, counted in the summary, R-337, R-380, also beside a value
/// a later phase brings.
#[test]
fn build_and_run_of_a_root_without_main_report_one_counted_error() {
    let lowers = b"scope main;\n\nconst twice := fn(value: u32) -> u32 {\n    return value + value;\n};\n".as_slice();
    let waits = b"scope main;\n\nconst f := fn() {\n    let x := 1 + 2;\n};\n".as_slice();
    for (command, source) in [("build", lowers), ("run", lowers), ("build", waits), ("run", waits)] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
        let line = [command, SOURCE_PATH, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        assert_eq!(code, EXIT_PROGRAM, "nya {command} of a root without `main`");
        let diagnostics: Vec<&serde_json::Value> =
            events.iter().filter(|event| event["event"] == "diagnostic").collect();
        assert_eq!(diagnostics.len(), 1, "one diagnostic: {diagnostics:?}");
        assert_eq!(
            (diagnostics[0]["severity"].as_str(), diagnostics[0]["code"].as_str()),
            (Some("error"), Some("N0021"))
        );
        let spans = diagnostics[0]["spans"].as_array().expect("spans");
        assert!(spans.iter().any(|span| span["primary"] == true && span["file"] == SOURCE_PATH), "{spans:?}");
        let summary = events.last().expect("a summary");
        assert_eq!(summary["counts"]["errors"], 1, "the summary counts the error: {summary}");
        assert!(
            console.error().is_empty(),
            "nothing beside the diagnostic: {}",
            String::from_utf8_lossy(&console.error())
        );
        assert!(!platform.files.exists(Path::new(EXECUTABLE_SIMULATED_PATH)), "no executable is written");
    }
}

/// Two signatures of one C function that C would pass differently are the program's mistake on every target, whether it
/// calls both, one or none, R-197: one coded error at the later declaration that names the earlier, in one file and
/// across two, R-057, R-140, R-337.
#[test]
fn two_signatures_of_one_c_function_are_one_error_on_every_target() {
    const HELPER_PATH: &str = "/project/helper.nl";
    let import = |name: &str, count: &str| {
        format!(
            "@c_import(.{{ symbol = \"write\" }}) const {name}: fn(descriptor: s32, bytes: *u8, count: {count}) -> s64;\n"
        )
    };
    let (long, short) = (import("write", "u64"), import("write_short", "u32"));
    let calls = "    let first := write(1, \"a\", 1);\n    let second := write_short(1, \"b\", 1);\n";
    let one_file = format!("scope main;\n\n{long}{short}\nconst main := fn() {{\n{calls}}};\n");
    let in_body = format!("scope main;\n\n{long}\nconst main := fn() {{\n    {short}{calls}}};\n");
    let one_called =
        format!("scope main;\n\n{long}{short}\nconst main := fn() {{\n    let first := write(1, \"a\", 1);\n}};\n");
    let uncalled = format!("scope main;\n\n{long}{short}\nconst main := fn() {{}};\n");
    let uncalled_in_body =
        format!("scope main;\n\n{long}\nconst say := fn() {{\n    {short}}};\n\nconst main := fn() {{}};\n");
    let later_called_first = format!(
        "scope main;\n\n{long}{short}\nconst main := fn() {{\n    let second := write_short(1, \"b\", 1);\n    let \
         first := write(1, \"a\", 1);\n}};\n"
    );
    let alike = format!("scope main;\n\n{long}{}\nconst main := fn() {{}};\n", import("write_again", "s64"));
    let two_files = format!(
        "scope main;\n\nconst helper := scope \"helper\";\n{long}\nconst main := fn() {{\n    let first := \
         write(1, \"a\", 1);\n    helper.say();\n}};\n"
    );
    let helper = format!(
        "scope helper;\n\n{short}\npub const say := fn() {{\n    let second := write_short(1, \"b\", 1);\n}};\n"
    );
    let labelled = |path: &str, line: u64, primary: bool| (path.to_owned(), line, primary);
    let cases = [
        ("wasm64-web", &one_file, Some([labelled(SOURCE_PATH, 4, true), labelled(SOURCE_PATH, 3, false)])),
        ("wasm64-web", &two_files, Some([labelled(SOURCE_PATH, 4, true), labelled(HELPER_PATH, 3, false)])),
        ("wasm64-web", &in_body, Some([labelled(SOURCE_PATH, 6, true), labelled(SOURCE_PATH, 3, false)])),
        ("wasm64-web", &one_called, Some([labelled(SOURCE_PATH, 4, true), labelled(SOURCE_PATH, 3, false)])),
        ("wasm64-web", &alike, None),
        ("riscv64-linux", &one_file, Some([labelled(SOURCE_PATH, 4, true), labelled(SOURCE_PATH, 3, false)])),
        ("x86_64-windows", &two_files, Some([labelled(SOURCE_PATH, 4, true), labelled(HELPER_PATH, 3, false)])),
        ("riscv64-linux", &one_called, Some([labelled(SOURCE_PATH, 4, true), labelled(SOURCE_PATH, 3, false)])),
        ("x86_64-linux", &uncalled, Some([labelled(SOURCE_PATH, 4, true), labelled(SOURCE_PATH, 3, false)])),
        ("x86_64-linux", &uncalled_in_body, Some([labelled(SOURCE_PATH, 6, true), labelled(SOURCE_PATH, 3, false)])),
        ("x86_64-linux", &later_called_first, Some([labelled(SOURCE_PATH, 4, true), labelled(SOURCE_PATH, 3, false)])),
        ("riscv64-linux", &alike, None),
    ];
    for (target, source, expected) in cases {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        for (path, text) in [(SOURCE_PATH, source), (HELPER_PATH, &helper)] {
            platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
        }
        let line = ["build", SOURCE_PATH, "-target", target, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        let diagnostics: Vec<&serde_json::Value> =
            events.iter().filter(|event| event["event"] == "diagnostic").collect();
        let object = Path::new("/project/out/cache").join(target).join("main.o");
        let Some(expected) = expected else {
            assert!(diagnostics.is_empty(), "{target}: {diagnostics:?}");
            assert!(platform.files.exists(&object), "{target}: the program generates its objects");
            continue;
        };
        assert_eq!(code, EXIT_PROGRAM, "a wrong program, not a failing environment");
        assert_eq!(diagnostics.len(), 1, "one diagnostic: {diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], "N0045");
        assert!(diagnostics[0]["message"].as_str().is_some_and(|message| message.contains("`write`")));
        let spans: Vec<_> = diagnostics[0]["spans"]
            .as_array()
            .expect("spans")
            .iter()
            .map(|span| {
                let file = span["file"].as_str().expect("a file").to_owned();
                (file, span["line"].as_u64().expect("a line"), span["primary"] == true)
            })
            .collect();
        assert_eq!(spans, expected, "both declarations are labelled");
        assert_eq!(events.last().expect("a summary")["counts"]["errors"], 1);
        assert!(!platform.files.exists(&object), "no object is written");
    }
}

/// A target with 32-bit pointers is checked as any other, with its own sizes, and has no code before P8, R-012.
#[test]
fn a_target_with_32_bit_pointers_is_checked_and_not_built() {
    const SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

const Link := struct { next: ?*Link; text: String; };

pub const POINTER_SHARE: u64 = 8 / (8 - meta.size_of(*u8));
pub const LINK_SHARE: u64 = 24 / (24 - meta.size_of(Link));

const main := fn() {
    let text := \"four\";
    let narrow: u32 = text.count;
    let wide: u64 = text.count;
    let same := wide == narrow;
};
";
    let run = |command: &str, target: &str| {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        platform.files.write(Path::new(SOURCE_PATH), SOURCE.as_bytes()).expect("the simulated file system writes");
        let code = cli::run(&arguments(&[command, SOURCE_PATH, "-target", target]), &platform);
        let has_output = platform.files.exists(Path::new("/project/out"));
        let printed = [console.output(), console.error()].concat();
        (code, String::from_utf8_lossy(&printed).into_owned(), has_output)
    };
    let (code, errors, _) = run("check", "riscv32-none");
    assert_eq!(code, cli::EXIT_SUCCESS, "its sizes are its own: {errors}");
    let (code, errors, _) = run("check", "riscv64-linux");
    assert!(
        errors.contains("traps with `division` in `POINTER_SHARE`"),
        "nothing is left to divide by there: {errors}"
    );
    assert_eq!(code, cli::EXIT_PROGRAM, "{errors}");
    assert!(errors.contains("expected `u32`, found `u64`"), "a count is a `u64` there: {errors}");
    let (code, errors, has_output) = run("build", "riscv32-none");
    assert_eq!((code, has_output), (EXIT_USAGE, false), "nothing is written: {errors}");
    assert!(errors.contains("nya build: not supported yet: P8"), "{errors}");
}

/// On a target with 32-bit pointers a slicing takes its count as a `u32`, which holds the count of every array: one of
/// more values is no type, R-330, though its values have no bytes.
#[test]
fn a_count_on_a_target_with_32_bit_pointers_holds_that_of_every_array() {
    let check = |body: &str, target: &str| {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        let source = format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst Nothing := struct {{}};\n{body}\
             \nconst main := fn() {{}};\n"
        );
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        let code = cli::run(&arguments(&["check", SOURCE_PATH, "-target", target]), &platform);
        (code, String::from_utf8_lossy(&[console.output(), console.error()].concat()).into_owned())
    };
    let counted = |element: &str, count: u64| {
        format!(
            "const MANY: Array({element}, {count}) = meta.zero(Array({element}, {count}));\n\
             const counted := fn() -> u64 {{ let many := MANY; let all := many[1..]; return all.count; }};\n\
             pub const COUNTED: u64 = 1 / (counted() - {});\n",
            count - 1
        )
    };
    let (code, errors) = check(&counted("u8", 5), "riscv32-none");
    assert!(errors.contains("traps with `division` in `COUNTED`"), "a slicing counts what it takes: {errors}");
    assert_eq!(code, cli::EXIT_PROGRAM, "{errors}");
    let (_, errors) = check(&counted("Nothing", u64::from(u32::MAX)), "riscv32-none");
    assert!(errors.contains("traps with `division` in `COUNTED`"), "the most values an array has there: {errors}");
    let past = counted("Nothing", u64::from(u32::MAX) + 2);
    let (code, errors) = check(&past, "riscv32-none");
    assert!(errors.contains("error[N0025]"), "its count is no `u32`: {errors}");
    assert!(errors.contains("more than 4294967295 values"), "{errors}");
    assert_eq!(code, cli::EXIT_PROGRAM, "{errors}");
    let (_, errors) = check(&past, "riscv64-linux");
    assert!(errors.contains("traps with `division` in `COUNTED`"), "a count is a `u64` there: {errors}");

    let named = |count: u64| {
        format!(
            "const counted := fn(value: u64) -> u64 {{ return meta.count_of(value); }};\n\
             pub const COUNTED: u64 = counted({count});\n"
        )
    };
    let (code, errors) = check(&named(u64::from(u32::MAX)), "riscv32-none");
    assert_eq!(code, cli::EXIT_SUCCESS, "the largest count: {errors}");
    let (code, errors) = check(&named(u64::from(u32::MAX) + 2), "riscv32-none");
    assert!(errors.contains("traps with `overflow`"), "`meta.count_of` cuts no value: {errors}");
    assert_eq!(code, cli::EXIT_PROGRAM, "{errors}");
    let (code, errors) = check(&named(u64::from(u32::MAX) + 2), "riscv64-linux");
    assert_eq!(code, cli::EXIT_SUCCESS, "a count is a `u64` there: {errors}");

    let indexed = "const FOUR: Array(u8, 4) = meta.zero(Array(u8, 4));\n\
                   const at := fn(index: u64) -> u8 { let four := FOUR; let all := four[..]; return all[index]; };\n\
                   pub const FIRST: u8 = at(0);\npub const PAST: u8 = at(4294967296);\n";
    let (code, errors) = check(indexed, "riscv32-none");
    assert!(errors.contains("traps with `bounds`"), "no bit of the index is cut: {errors}");
    assert!(errors.contains("called by `PAST`"), "{errors}");
    assert!(!errors.contains("`FIRST`"), "{errors}");
    assert_eq!(code, cli::EXIT_PROGRAM, "{errors}");
}

/// Two imports of one C function agree where C sees one signature, R-057: a pointer that may be absent is a pointer,
/// R-254, and an enum its integer, R-037.
#[test]
fn an_optional_pointer_and_an_enum_are_what_c_sees_among_the_signatures_of_one_c_function() {
    let cases = [
        (" -> *u8", " -> ?*u8", false),
        (" -> ?*u8", "", true),
        ("", " -> ?*u8", true),
        (" -> Level", " -> u32", false),
        (" -> Level", " -> u8", true),
        (" -> u64", " -> Level", true),
    ];
    for (first, second, is_clashing) in cases {
        let import = |name: &str, result: &str| {
            format!("@c_import(.{{ symbol = \"find\" }}) const {name}: fn(key: s32){result};\n")
        };
        let call = |name: &str, result: &str| {
            let binding = if result.is_empty() { String::new() } else { format!("let {name}_result := ") };
            format!("    {binding}{name}(1);\n")
        };
        let source = format!(
            "scope main;\n\nconst Level := enum open u32 {{ low; }};\n{}{}\nconst main := fn() {{\n{}{}}};\n",
            import("find", first),
            import("find_again", second),
            call("find", first),
            call("find_again", second),
        );
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        let line = ["build", SOURCE_PATH, "-target", "wasm64-web", "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        let codes: Vec<&serde_json::Value> =
            events.iter().filter(|event| event["event"] == "diagnostic").map(|event| &event["code"]).collect();
        let expected: &[&str] = if is_clashing { &["N0045"] } else { &[] };
        assert_eq!(codes, expected, "{source}");
    }
}

/// What C passes alike is clang's to say on each target, R-057, R-303: a struct by its bytes and its registers, an
/// integer by its width and its extension. A pointer and an integer of its width are apart only where an object types
/// its imports.
#[test]
fn two_imports_of_one_c_function_agree_where_c_passes_them_alike() {
    const TARGETS: [&str; 5] = ["x86_64-linux", "aarch64-linux", "riscv64-linux", "x86_64-windows", "wasm64-web"];
    const TYPES: &str = "\
@c_layout const Two := struct { first: f32; second: f32; };
@c_layout const Point := struct { column: f32; row: f32; };
@c_layout const Five := struct { first: Two; second: Two; third: f32; };
@c_layout const Six := struct { first: Five; second: f32; };
@c_layout const Flagged := struct { flag: b8; count: s16; };
";
    let program_check = |target: &str, imports: &str, calls: &str| {
        let source = format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n{TYPES}{imports}\nconst main := fn() {{\n{calls}}};\n"
        );
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        let line = ["build", SOURCE_PATH, "-target", target, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        let diagnostics = events.iter().filter(|event| event["event"] == "diagnostic");
        let codes = diagnostics.map(|event| event["code"].as_str().unwrap_or("none").to_owned());
        // Nothing defines the function, which the link says of a program without another error.
        codes.filter(|code| code != "N0028").collect::<Vec<String>>()
    };
    let import = |symbol: &str, name: &str, function: &str| {
        format!("@c_import(.{{ symbol = \"{symbol}\" }}) const {name}: fn{function};\n")
    };

    let alike = |target: &str, first: &str, second: &str| match (first, second) {
        ("Two", "Point") | ("s32", "c_int") | ("*u8", "*Five") | ("*u8", "?*Two") => true,
        ("u64", "*u8") => target != "wasm64-web",
        // Windows passes a struct of eight bytes as an integer.
        ("Two", "*Two") => target == "x86_64-windows",
        // The bits above a narrow integer are nobody's there; elsewhere its caller extends it.
        ("s8", "u8") => matches!(target, "aarch64-linux" | "x86_64-windows"),
        _ => false,
    };
    for (first, second) in [
        ("Two", "Point"),
        ("s32", "c_int"),
        ("*u8", "*Five"),
        ("*u8", "?*Two"),
        ("u64", "*u8"),
        ("Two", "Five"),
        ("Five", "Six"),
        ("Two", "f64"),
        ("Two", "*Two"),
        ("Flagged", "f32"),
        ("s8", "u8"),
        ("u32", "u64"),
        ("f32", "f64"),
    ] {
        for target in TARGETS {
            let expected: &[&str] = if alike(target, first, second) { &[] } else { &["N0045"] };
            let given = [("take", first), ("take_again", second)]
                .map(|(name, written)| import("take", name, &format!("(value: {written})")))
                .concat();
            let call = |name: &str, written: &str| match written.strip_prefix('*') {
                Some("u8") => format!("    {name}(\"text\");\n"),
                Some(held) => format!("    let {name}_held := meta.zero({held});\n    {name}(&{name}_held);\n"),
                None => format!("    {name}(meta.zero({written}));\n"),
            };
            let calls = call("take", first) + &call("take_again", second);
            assert_eq!(program_check(target, &given, &calls), expected, "{first} and {second} given on {target}");

            let returned = [("make", first), ("make_again", second)]
                .map(|(name, written)| import("make", name, &format!("() -> {written}")))
                .concat();
            let calls = "    let one := make();\n    let other := make_again();\n";
            assert_eq!(program_check(target, &returned, calls), expected, "{first} and {second} returned on {target}");
        }
    }

    let variadic = "@c_import(.{ symbol = \"print\", variadic = true }) const print: fn(format: *u8);\n".to_owned();
    let fixed = import("print", "print_text", "(format: *u8)");
    let calls = "    print(\"one\");\n    print_text(\"two\");\n";
    assert_eq!(program_check("x86_64-linux", &(variadic + &fixed), calls), ["N0045"], "a variadic one is another");
}

/// Of a shipped binding, which is read by the names a program looks up, the imports named are compared, R-057, the
/// earlier in the binding first, and one that nothing names is not read.
#[test]
fn the_imports_a_program_names_of_a_binding_are_compared() {
    let binding = "scope callee;\n\n@c_import(.{ symbol = \"take\" }) pub const take_whole: fn(value: u32);\n\
                   @c_import(.{ symbol = \"take\" }) pub const take_real: fn(value: f64);\n";
    let binding_path = Path::new(LIBRARY_PATH).join("bindings/callee.ni");
    for (body, is_clashing) in
        [("", false), ("c.take_whole(1);", false), ("c.take_real(1);\n    let named := c.take_whole;", true)]
    {
        let source = format!("scope main;\n\nconst c := scope \"callee\";\n\nconst main := fn() {{\n    {body}\n}};\n");
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        for (path, text) in [(Path::new(SOURCE_PATH), source.as_str()), (&binding_path, binding)] {
            platform.files.write(path, text.as_bytes()).expect("the simulated file system writes");
        }
        let line = ["check", SOURCE_PATH, "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        let diagnostics = events.iter().filter(|event| event["event"] == "diagnostic");
        let found: Vec<_> = diagnostics
            .map(|event| {
                let lines = [0, 1].map(|span| event["spans"][span]["line"].as_u64());
                (event["code"].as_str().expect("a code"), lines)
            })
            .collect();
        let expected: &[_] = if is_clashing { &[("N0045", [Some(4), Some(3)])] } else { &[] };
        assert_eq!(found, expected, "{body}");
    }
}

/// An import that clang refuses, here over an array of more elements than it counts, is an error of its own, and hides
/// no two imports of another C function, or of its own, that C passes differently, R-057, R-303.
#[test]
fn an_import_clang_refuses_hides_no_two_imports_that_disagree() {
    let import = |symbol: &str, name: &str, written: &str| {
        format!("@c_import(.{{ symbol = \"{symbol}\" }}) const {name}: fn(value: {written});\n")
    };
    let imports = [
        import("halve", "halve", "Vast"),
        import("halve", "halve_single", "f32"),
        import("halve", "halve_double", "f64"),
        import("take", "take", "u32"),
        import("take", "take_double", "f64"),
    ];
    let source = format!(
        "scope main;\n@c_layout const Vast := struct {{ bytes: u8[4294967296]; }};\n{}\nconst main := fn() {{}};\n",
        imports.concat()
    );
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_simulated_with_std(console.clone());
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let line = ["check", SOURCE_PATH, "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    let diagnostics = events.iter().filter(|event| event["event"] == "diagnostic");
    let found: Vec<(&str, u64)> = diagnostics
        .map(|event| {
            let line = event["spans"][0]["line"].as_u64().expect("a line");
            (event["code"].as_str().expect("a code"), line)
        })
        .collect();
    assert_eq!(code, EXIT_PROGRAM, "{found:?}");
    assert_eq!(found, [("N0013", 3), ("N0045", 5), ("N0045", 7)]);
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

// ----------------------------------------------------------------------------------- the output and exit of every line

/// What a scripted process does when it is run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scripted {
    Refused,
    /// A linker that refuses the program's objects: it exits 1 unless it links its control.
    ObjectsRefused,
    /// The same, its words those of `SCRIPTED_KILL`, as a symbol of the program can make them.
    ObjectsRefusedAsKill,
    /// A linker whose `ld` a signal ends the first time it runs, `cc` exiting 1 for it.
    KilledOnce,
    Exit(i32),
    Signal,
}

const SCRIPTED_STDOUT: &[u8] = b"half a lin\xc3\xa9\xff";
const SCRIPTED_STDERR: &[u8] = b"ld: main.o: in `main`:\n  undefined reference to `gone`\n";
const SCRIPTED_KILL: &[u8] = b"collect2: fatal error: ld terminated with signal 9 [Killed]\ncompilation terminated.\n";

/// A machine whose linker gives `linker`, writing an executable when it succeeds, and whose every other program gives
/// `program`; each that runs writes `SCRIPTED_STDOUT` and `SCRIPTED_STDERR`, one byte at a time where it is streamed.
struct ScriptedProcesses {
    linker: Scripted,
    program: Scripted,
    files: Arc<dyn FileSystem>,
    ran: AtomicBool,
}

impl Processes for ScriptedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let links = command.program == Path::new(backend::link::LINKER);
        let control = command.arguments.iter().any(|argument| argument == backend::link::CONTROL_MAIN);
        let scripted = if links { self.linker } else { self.program };
        let code = match scripted {
            Scripted::ObjectsRefused | Scripted::ObjectsRefusedAsKill => Some(i32::from(!control)),
            Scripted::KilledOnce => Some(i32::from(!self.ran.swap(true, Ordering::Relaxed))),
            Scripted::Refused => {
                return Err(io::Error::new(ErrorKind::NotFound, format!("{}: not found", command.program.display())));
            }
            Scripted::Exit(code) => Some(code),
            Scripted::Signal => None,
        };
        if links && code == Some(0) {
            let output = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1);
            self.files.write(Path::new(output.expect("the linker is given its `-o` path")), b"")?;
        }
        let stderr = match scripted {
            Scripted::ObjectsRefusedAsKill | Scripted::KilledOnce => SCRIPTED_KILL,
            _ => SCRIPTED_STDERR,
        };
        Ok(ProcessOutput { code, stdout: SCRIPTED_STDOUT.to_vec(), stderr: stderr.to_vec() })
    }

    fn run_streamed(&self, command: &ProcessCommand, run: StreamedRun<'_>) -> io::Result<Option<i32>> {
        let ran = self.run(command)?;
        (run.started)();
        for (stream, bytes) in [(ProcessStream::Output, &ran.stdout), (ProcessStream::Error, &ran.stderr)] {
            for byte in bytes.chunks(1) {
                (run.receive)(stream, byte);
            }
        }
        Ok(ran.code)
    }
}

/// Whether the lock of the files that count it is held.
type LockHeld = Arc<AtomicBool>;

/// Files whose lock says in `is_held` that it is held.
struct LockedFiles {
    files: Arc<dyn FileSystem>,
    is_held: LockHeld,
}

struct CountedLock {
    is_held: LockHeld,
}

impl FileLock for CountedLock {}

impl Drop for CountedLock {
    fn drop(&mut self) {
        self.is_held.store(false, Ordering::Relaxed);
    }
}

impl FileSystem for LockedFiles {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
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

    /// The executable takes its place under the lock alone.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let is_executable = to.parent().is_some_and(|directory| directory.ends_with("out/bin"));
        assert!(!is_executable || self.is_held.load(Ordering::Relaxed), "{} moves without the lock", to.display());
        self.files.rename(from, to)
    }

    fn lock(&self, _path: &Path) -> io::Result<Box<dyn FileLock + '_>> {
        assert!(!self.is_held.swap(true, Ordering::Relaxed), "one build takes the lock twice");
        Ok(Box::new(CountedLock { is_held: Arc::clone(&self.is_held) }))
    }
}

/// Processes that note whether the lock is held before the program has started, and after.
struct StartedProcesses {
    linker: ScriptedProcesses,
    is_held: LockHeld,
    held_seen: Mutex<Vec<bool>>,
}

impl Processes for StartedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        self.linker.run(command)
    }

    fn run_streamed(&self, _command: &ProcessCommand, run: StreamedRun<'_>) -> io::Result<Option<i32>> {
        let before = self.is_held.load(Ordering::Relaxed);
        (run.started)();
        let after = self.is_held.load(Ordering::Relaxed);
        self.held_seen.lock().unwrap().extend([before, after]);
        Ok(Some(0))
    }
}

/// `nya run` starts the file its own link made: no other build changes `out/bin/main` from the rename until the program
/// has started, and one may while it runs.
#[test]
fn a_run_holds_the_executable_it_linked_until_the_program_has_started() {
    let platform = platform_simulated_with_std(Arc::new(SimulatedConsole::new()));
    platform.files.write(Path::new(SOURCE_PATH), HELLO_SOURCE).expect("the program writes");
    let is_held = LockHeld::default();
    let files = Arc::new(LockedFiles { files: platform.files.clone(), is_held: is_held.clone() });
    let linker = ScriptedProcesses {
        linker: Scripted::Exit(0),
        program: Scripted::Exit(0),
        files: platform.files.clone(),
        ran: AtomicBool::new(false),
    };
    let processes = Arc::new(StartedProcesses { linker, is_held: is_held.clone(), held_seen: Mutex::default() });
    let platform = Platform { files, processes: processes.clone(), ..platform };
    assert_eq!(cli::run(&arguments(&["run", SOURCE_PATH]), &platform), 0);
    assert_eq!(*processes.held_seen.lock().unwrap(), [true, false]);
    assert!(!is_held.load(Ordering::Relaxed), "the lock outlives the command");
}

/// `platform` with its processes scripted.
fn platform_scripted(platform: Platform, linker: Scripted, program: Scripted) -> Platform {
    let processes =
        Arc::new(ScriptedProcesses { linker, program, files: platform.files.clone(), ran: AtomicBool::new(false) });
    Platform { processes, ..platform }
}

/// The error diagnostics among `events`.
fn errors_of(events: &[serde_json::Value]) -> Vec<&serde_json::Value> {
    events.iter().filter(|event| event["event"] == "diagnostic" && event["severity"] == "error").collect()
}

/// Whose fault a build that fails past the check is, R-337: the environment's, exit 3, for a tool that does not start
/// or dies, `cc` exiting 1 for its `ld` among them, the program's, exit 1, for objects the linker refuses and for a
/// program a signal ended, each one coded error at the root file counted in the summary and one line under `short`; any
/// other program that runs, its own code. Under `short` what it writes stays on the stream it wrote it to.
#[test]
fn a_failed_link_or_start_is_one_error_and_exits_by_whose_fault_it_is() {
    let started = Scripted::Exit(0);
    let cases: &[(Scripted, Scripted, u8, Option<&str>)] = &[
        (Scripted::Refused, started, EXIT_ENVIRONMENT, Some("N0028")),
        (Scripted::Signal, started, EXIT_ENVIRONMENT, Some("N0028")),
        (Scripted::Exit(1), started, EXIT_ENVIRONMENT, Some("N0028")),
        (Scripted::KilledOnce, started, EXIT_ENVIRONMENT, Some("N0028")),
        (Scripted::ObjectsRefused, started, EXIT_PROGRAM, Some("N0029")),
        (Scripted::ObjectsRefusedAsKill, started, EXIT_PROGRAM, Some("N0029")),
        (started, Scripted::Refused, EXIT_ENVIRONMENT, Some("N0028")),
        (started, Scripted::Signal, EXIT_PROGRAM, Some("N0027")),
        (started, Scripted::Exit(64), 64, None),
        (started, started, EXIT_SUCCESS, None),
    ];
    for &(linker, program, expected, expected_error) in cases {
        let run = |format: &str| {
            let console = Arc::new(SimulatedConsole::new());
            let platform = platform_scripted(platform_simulated_with_std(console.clone()), linker, program);
            platform.files.write(Path::new(SOURCE_PATH), WRITE_SOURCE).expect("the simulated file system writes");
            (cli::run(&arguments(&["run", SOURCE_PATH, "-format", format]), &platform), console)
        };
        let (code, console) = run("json");
        let events = json_run_check(&["run"], code, &console);
        let errors = errors_of(&events);
        let codes: Vec<&str> = errors.iter().filter_map(|error| error["code"].as_str()).collect();
        assert_eq!((code, codes), (expected, expected_error.into_iter().collect()), "{linker:?} {program:?}");
        assert_eq!(events.last().expect("a summary")["counts"]["errors"], errors.len(), "{linker:?} {program:?}");
        for error in errors {
            assert_eq!(error["spans"][0]["file"], SOURCE_PATH, "{error}");
        }
        let ran = linker == started && program != Scripted::Refused;
        let text = if ran { String::from_utf8_lossy(SCRIPTED_STDOUT) } else { "".into() };
        assert_eq!(output_text(&events, "stdout"), text, "a character that comes in parts is one in the events");
        let (code, console) = run("short");
        assert_eq!(code, expected);
        let (stdout, stderr) = if ran { (SCRIPTED_STDOUT, SCRIPTED_STDERR) } else { (&b""[..], &b""[..]) };
        assert_eq!(console.error(), stderr, "the program's standard error is nya's");
        let output = console.output();
        let own = output.strip_prefix(stdout).expect("the program's bytes are written as they are");
        let mut own = std::str::from_utf8(own).expect("nya's own lines are UTF-8");
        if ran && expected_error.is_some() {
            own = own.strip_prefix('\n').expect("nya's first line starts after the line the program left open");
        }
        assert_eq!(own.lines().count(), if expected_error.is_some() { 2 } else { 0 }, "the error, the summary: {own}");
        assert!(own.is_empty() || own.starts_with(SOURCE_PATH), "the error's line opens with its file: {own}");
    }
}

/// The program's fault whatever words the program puts into what the linker prints, by a symbol or by its directory.
#[test]
fn an_imported_symbol_no_library_defines_exits_1_naming_it() {
    for (directory, symbol) in [
        ("undefined_symbol", "nya_no_such_symbol"),
        ("terminated with signal", "nya_no_such_symbol"),
        ("collect2: fatal error: ld terminated with signal 9 [Killed]", "nya_no_such_symbol"),
        ("clang: error: unable to execute command: Killed", "nya_no_such_symbol"),
    ] {
        let source = format!(
            "scope main;\n\n@c_import(.{{ symbol = \"{symbol}\" }}) const gone: fn(status: s32);\n\n\
             const main := fn() {{\n    gone(7);\n}};\n"
        );
        let (source_path, executable_path) = project_real(directory, source.as_bytes());
        let (platform, console) = platform_real_captured();
        let line = ["build", source_path.as_str(), "-format", "json"];
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        let errors = errors_of(&events);
        assert_eq!((code, errors.len()), (EXIT_PROGRAM, 1), "`{symbol}` in {directory}: {events:?}");
        assert_eq!(errors[0]["code"], "N0029", "`{symbol}` in {directory}");
        assert!(errors[0]["message"].as_str().is_some_and(|message| message.contains(symbol)), "{errors:?}");
        assert!(!platform.files.exists(Path::new(&executable_path)), "no executable is left");
    }
}

/// Builds of one project at once share no file that a linker reads, whether they differ in the mode, in the root file,
/// whose program reaches other instances of a module, or in an edit that came between them. Each leaves its objects
/// under the names of their modules and nothing else.
#[test]
fn builds_of_one_project_give_the_linker_no_file_in_common() {
    let simulated = platform_simulated_with_std(Arc::new(SimulatedConsole::new()));
    let edited = String::from_utf8(WRITE_SOURCE.to_vec()).expect("UTF-8").replace("15", "14");
    for (path, source) in
        [("/project/a.nl", WRITE_SOURCE), ("/project/b.nl", WRITE_SOURCE), ("/project/edited/a.nl", edited.as_bytes())]
    {
        simulated.files.write(Path::new(path), source).expect("the simulated file system writes");
    }
    let linked = Arc::new(Mutex::new(Vec::new()));
    let (files, seen) = (simulated.files.clone(), linked.clone());
    let script = move |command: &ProcessCommand| {
        let output = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1).expect("an output");
        files.write(Path::new(output), b"linked")?;
        let objects = command.arguments.iter().filter(|argument| argument.ends_with(".o"));
        seen.lock().unwrap().extend(objects.cloned());
        Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() })
    };
    let processes = Arc::new(SimulatedProcesses::scripted(simulated.faults.clone(), Box::new(script)));
    let platform = Platform { processes, ..simulated };
    let build = |root: &str, mode: &str| {
        assert_eq!(cli::run(&arguments(&["build", root, mode]), &platform), 0, "{root} builds as {mode}");
    };
    build("/project/a.nl", "debug");
    build("/project/a.nl", "release");
    build("/project/b.nl", "debug");
    let text = platform.files.read(Path::new("/project/edited/a.nl")).expect("the edit reads");
    platform.files.write(Path::new("/project/a.nl"), &text).expect("the edit writes");
    build("/project/a.nl", "debug");

    let linked = linked.lock().unwrap();
    let distinct: BTreeSet<&String> = linked.iter().collect();
    assert!(linked.len() >= 4, "each build links an object: {linked:?}");
    assert_eq!(distinct.len(), linked.len(), "two linkers read one file: {linked:?}");
    let left = platform.files.read_dir(Path::new("/project/out/cache")).expect("the objects' directory reads");
    let is_module = |path: &&PathBuf| path.file_name().is_some_and(|name| name == "a.o" || name == "b.o");
    assert_eq!(left.iter().filter(is_module).count(), 2, "{left:?}");
    assert!(left.iter().all(|path| !linked.iter().any(|drawn| Path::new(drawn) == path)), "{left:?}");
}

/// The control link of a refused program succeeds over two files whose objects' paths differ only in bytes the linker
/// writes alike, `a--b.o` and `a__b.o`.
#[test]
fn a_refused_link_of_files_the_linker_names_alike_exits_1() {
    let source = b"scope main;\n\nconst nested := scope \"a/b\";\nconst flat := scope \"a__b\";\n\n\
        @c_import const nya_gone: fn(status: s32);\n\nconst main := fn() {\n    \
        nya_gone(nested.status() + flat.status());\n};\n";
    let (source_path, _) = project_real("control_names", source);
    let (platform, console) = platform_real_captured();
    let directory = Path::new(&source_path).parent().expect("the project has a directory");
    for (path, scope) in [("a/b.nl", "b"), ("a__b.nl", "a__b")] {
        let source = format!("scope {scope};\n\npub const status := fn() -> s32 {{\n    return 3;\n}};\n");
        platform.files.write(&directory.join(path), source.as_bytes()).expect("the module writes");
    }
    let line = ["build", source_path.as_str(), "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    let codes: Vec<&str> = errors_of(&events).iter().filter_map(|error| error["code"].as_str()).collect();
    assert_eq!((code, codes), (EXIT_PROGRAM, vec!["N0029"]), "{events:?}");
}

/// A command keeps what it counted in its summary, R-336: the first file's error beside a later file's phase not
/// supported, which ends no run with an error, and nothing at a panic behind a check that found nothing.
#[test]
fn a_command_that_stops_keeps_its_counts() {
    let first = "scope a_first;\n\nconst last := scope \"z_last\";\n\nconst main := fn() {\n    zork();\n};\n";
    let last = "scope z_last;\n\nconst f := fn(flag: b1) {};\n";
    let hello = std::str::from_utf8(WRITE_SOURCE).expect("the source is UTF-8");
    for (words, files, expected, errors) in [
        (&["check", "/project/a_first.nl"][..], &[("a_first", first), ("z_last", last)][..], EXIT_PROGRAM, 1),
        (&["build", "/project/hello.nl", "-compiler_fault", "link"], &[("hello", hello)], EXIT_INTERNAL, 0),
    ] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = platform_simulated_with_std(console.clone());
        for (stem, source) in files {
            let path = format!("/project/{stem}.nl");
            platform.files.write(Path::new(&path), source.as_bytes()).expect("the simulated file system writes");
        }
        let line = [words, &["-format", "json"]].concat();
        let code = cli::run(&arguments(&line), &platform);
        let events = json_run_check(&line, code, &console);
        assert_eq!(code, expected, "nya {}: {events:?}", line.join(" "));
        assert_eq!(errors_of(&events).len() as u64, errors, "nya {}", line.join(" "));
        let counts = &events.last().expect("a summary")["counts"];
        assert_eq!(counts, &serde_json::json!({ "errors": errors, "warnings": 0 }), "nya {}", line.join(" "));
    }
}

/// A `@c_import` symbol the compiler cannot call as C's is the program's error where it stands, R-337, from every
/// command that checks, never a crash of the build behind the check.
#[test]
fn an_import_of_a_symbol_c_cannot_define_exits_1_from_check_build_and_run() {
    for symbol in ["main", "", "llvm.trap", ".LC0", ".text"] {
        let source = format!(
            "scope main;\n\n@c_import(.{{ symbol = \"{symbol}\" }}) const entry: fn() -> s32;\n\nconst main := fn() \
             {{\n    let status := entry();\n}};\n"
        );
        for command in ["check", "build", "run"] {
            let console = Arc::new(SimulatedConsole::new());
            let platform = platform_simulated_with_std(console.clone());
            platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
            let line = [command, SOURCE_PATH, "-format", "json"];
            let code = cli::run(&arguments(&line), &platform);
            let events = json_run_check(&line, code, &console);
            let errors = errors_of(&events);
            assert_eq!((code, errors.len()), (EXIT_PROGRAM, 1), "nya {command}, `{symbol}`: {events:?}");
            assert_eq!(errors[0]["code"], "N0013", "nya {command}, `{symbol}`");
            assert_eq!(errors[0]["spans"][0]["line"], 3, "nya {command}, `{symbol}`: at the symbol");
        }
    }
}

/// Runs `line` over `SOURCE_PATH` holding `source` on a console whose writes to standard output fail at
/// `per_mille`, drawn from `seed`.
fn run_with_output_faults(line: &[&str], source: &[u8], seed: u64, per_mille: u16) -> (u8, Arc<SimulatedConsole>) {
    let faults = Faults::NONE.with(FaultKind::OutputError, per_mille);
    let console = Arc::new(SimulatedConsole::with_fault_points(Arc::new(FaultPoints::new(Seed(seed), faults))));
    let platform = platform_simulated_with_std(console.clone());
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    (cli::run(&arguments(line), &platform), console)
}

/// `-/format` comments its value out, R-178, on `-help` and on a line that is refused as on any other.
#[test]
fn a_commented_out_format_is_no_request() {
    for (line, expected) in [("version -/format json -help", EXIT_SUCCESS), ("version -/format json -frob", EXIT_USAGE)]
    {
        let (platform, console) = platform_simulated();
        let words: Vec<&str> = line.split(' ').collect();
        assert_eq!(cli::run(&arguments(&words), &platform), expected, "nya {line}");
        assert!(!console.output().starts_with(b"{"), "nya {line} writes no JSON");
    }
}

/// A line whose output was lost never exits 0, R-337, and a failure keeps its own code.
#[test]
fn output_that_was_not_written_exits_3() {
    let lines: &[(&[&str], u8)] = &[
        (&["version", "-format", "json"], EXIT_ENVIRONMENT),
        (&["-help"], EXIT_ENVIRONMENT),
        (&["check", SOURCE_PATH, "-format", "json"], EXIT_ENVIRONMENT),
        (&["check", "/project/missing.nl", "-format", "json"], EXIT_USAGE),
    ];
    for (line, expected) in lines {
        let (code, console) = run_with_output_faults(line, SOURCE, 1, 1000);
        assert_eq!((code, console.output()), (*expected, Vec::new()), "nya {}", line.join(" "));
        let error = String::from_utf8(console.error()).expect("the error is UTF-8");
        assert_eq!(error.matches("nya: the output was not written: ").count(), 1, "said once: {error}");
    }
}

/// A standard output that loses an event and then writes again: the summary that reaches it names the exit code the
/// process gives, R-336.
#[test]
fn a_summary_after_a_lost_event_names_the_process_exit_code() {
    let line = ["check", SOURCE_PATH, "-compiler_dump", "tokens", "-format", "json"];
    let mut recovered = 0;
    for seed in 0..32 {
        let (code, console) = run_with_output_faults(&line, SOURCE, seed, 100);
        let events = json_events(&console);
        let summary = events.last().filter(|event| event["event"] == "summary");
        if let Some(summary) = summary {
            assert_eq!(summary["exit_code"], code, "seed {seed}");
            recovered += u32::from(console.output_error().is_some());
        }
        let expected = if console.output_error().is_some() { EXIT_ENVIRONMENT } else { EXIT_SUCCESS };
        assert_eq!(code, expected, "seed {seed}");
    }
    assert!(recovered > 0, "some seed loses an event and writes its summary");
}

/// Two files whose paths differ only in `/` and `-` are two modules of one program, R-025.
#[test]
fn files_named_alike_but_for_a_separator_build_together() {
    let (source_path, executable_path) = project_real("separators", SEPARATORS_SOURCE);
    let (platform, console) = platform_real_captured();
    let directory = Path::new(&source_path).parent().expect("the project has a directory");
    for (path, scope, result) in [("a/b.nl", "b", 3), ("a-b.nl", "a_b", 4)] {
        let source = format!("scope {scope};\n\npub const status := fn() -> s32 {{\n    return {result};\n}};\n");
        platform.files.write(&directory.join(path), source.as_bytes()).expect("the module writes");
    }
    let line = ["build", source_path.as_str(), "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    assert_eq!(code, EXIT_SUCCESS, "{events:?}: {}", String::from_utf8_lossy(&console.error()));
    assert_eq!(executable_run(&platform, &executable_path).code, Some(7), "both modules are linked");
}

/// Files whose escaped paths are longer than a file name may be, by a deep directory and by letters outside ASCII, each
/// beside one alike in its start, and one of so many functions that its module is split.
#[test]
fn files_of_paths_longer_than_a_file_name_build_together() {
    let deep = format!("{}deep", "directory_of_many_letters/".repeat(12));
    let accented = "\u{e9}".repeat(60);
    let split: String = (0..150).map(|index| format!("\nconst part{index} := fn() {{}};\n")).collect();
    let files = [
        (format!("{deep}/one"), 1, split.as_str()),
        (format!("{deep}/two"), 2, ""),
        (accented.clone(), 4, ""),
        (format!("{accented}e"), 8, ""),
    ];
    let mut main = "scope main;\n\n@c_import const exit: fn(status: s32);\n\n".to_owned();
    for (path, value, _) in &files {
        main.push_str(&format!("const file{value} := scope \"{path}\";\n"));
    }
    main.push_str(
        "\nconst main := fn() {\n    exit(file1.status() + file2.status() + file4.status() + file8.status());\n};\n",
    );
    let (source_path, executable_path) = project_real("long_paths", main.as_bytes());
    let (platform, console) = platform_real_captured();
    let directory = Path::new(&source_path).parent().expect("the project has a directory");
    for (path, value, more) in &files {
        let source =
            format!("scope file{value};\n\npub const status := fn() -> s32 {{\n    return {value};\n}};\n{more}");
        platform.files.write(&directory.join(format!("{path}.nl")), source.as_bytes()).expect("the module writes");
    }
    let line = ["build", source_path.as_str(), "-format", "json"];
    let code = cli::run(&arguments(&line), &platform);
    let events = json_run_check(&line, code, &console);
    assert_eq!(code, EXIT_SUCCESS, "{events:?}: {}", String::from_utf8_lossy(&console.error()));
    assert_eq!(executable_run(&platform, &executable_path).code, Some(15), "every module is linked");
}

/// A root file of the longest name a file may have builds and runs, though the linker writes beside its executable.
#[test]
fn a_root_file_of_the_longest_name_builds() {
    const SOURCE: &[u8] = b"scope main;\n\nconst main := fn() {};\n";
    let (source_path, executable_path) = project_real("long_root", SOURCE);
    let (platform, console) = platform_real_captured();
    let stem = "r".repeat(255 - ".nl".len());
    let root = Path::new(&source_path).with_file_name(format!("{stem}.nl"));
    platform.files.write(&root, SOURCE).expect("the root writes");
    let line = arguments(&["build", root.to_str().expect("an ASCII path")]);
    assert_eq!(cli::run(&line, &platform), EXIT_SUCCESS, "{}", String::from_utf8_lossy(&console.error()));
    let executable = Path::new(&executable_path).with_file_name(stem);
    assert!(platform.files.exists(&executable), "the executable stands at its own name");
}

const SEPARATORS_SOURCE: &[u8] = b"scope main;

const nested := scope \"a/b\";
const flat := scope \"a-b\";

@c_import const exit: fn(status: s32);

const main := fn() {
    exit(nested.status() + flat.status());
};
";

const LINE_SOURCES: &[&[u8]] =
    &[SOURCE, WRITE_SOURCE, UNKNOWN_NAME_SOURCE, SCOPE_LINE_MISSING_SOURCE, UNFORMATTED_SOURCE, b"scope \xff {{{ (\n"];
const LINE_SOURCES_BUILDING: &[&[u8]] = &[SOURCE, WRITE_SOURCE];
/// The words a line is drawn from beside the table's own names: values that fit some flag and values that fit none.
const LINE_WORDS: &[&str] = &[
    SOURCE_PATH,
    SOURCE_PATH,
    "/project/missing.nl",
    "/project",
    "/project/out/trace.json",
    "N0001",
    "main",
    "debug",
    "json",
    "short",
    "human",
    "trace",
    "true",
    "tokens",
    "codegen",
    "x86_64-linux",
    "lex",
    "check",
    "link",
    "1",
    "0x10",
    "0",
    "-1",
    "18446744073709551616",
    "",
    "-",
    "+",
    "-/",
    "--",
    "-help",
    "\u{e9}\n\"'\\",
];

/// The stream of a line's seed its console's faults draw from.
const LINE_CONSOLE_STREAM: u64 = 16;
/// The probes a line of the seed panics at, in one line of 16.
const LINE_PROBES: &[&str] = &["version", "lex", "check", "build", "link", "run"];

/// A line of the seed: a command, mostly one of the table's, `-format json`, then up to six words, each a flag of the
/// table in one of R-178's forms or a word of `LINE_WORDS`.
fn line_generate(random: &mut Random) -> Vec<String> {
    let commands = cli::commands::COMMANDS;
    let landed: Vec<&str> =
        commands.iter().filter(|command| command.phase.is_none()).map(|command| command.name).collect();
    // After `--` nothing is nya's, `-format json` neither, so it opens no line here.
    let command = match random.below(8) {
        0 => {
            Some(LINE_WORDS[random.below(LINE_WORDS.len() as u64) as usize]).filter(|word| *word != "--").unwrap_or("")
        }
        1 => commands[random.below(commands.len() as u64) as usize].name,
        _ => landed[random.below(landed.len() as u64) as usize],
    };
    let mut line = arguments(&[command, "-format", "json"]);
    if random.below(4) > 0 {
        line.push(SOURCE_PATH.to_owned());
    }
    if random.below(16) == 0 {
        let probe = LINE_PROBES[random.below(LINE_PROBES.len() as u64) as usize];
        line.extend(arguments(&["-compiler_fault", probe]));
    }
    let own = cli::commands::command_find(command).map_or(&[][..], |command| command.flags);
    let flags: Vec<&str> = own.iter().chain(cli::commands::COMMON_FLAGS).map(|flag| flag.name).collect();
    for _ in 0..random.below(6) {
        if random.below(2) == 0 {
            line.push(LINE_WORDS[random.below(LINE_WORDS.len() as u64) as usize].to_owned());
        } else {
            let sign = ["-", "+", "-/"][random.below(3) as usize];
            line.push(format!("{sign}{}", flags[random.below(flags.len() as u64) as usize]));
        }
    }
    line
}

/// Runs the line of `seed` on the simulated platform of that seed, its reads and its writes to standard output failing
/// at the standard rates and its linker and program scripted: the line, its exit code, what it wrote, and whether the
/// program ran to its own code. One line of 16 is a `nya run` of a program that builds and links, one of four of them
/// panicking at a probe and half of their programs exiting with a code of their own, since a drawn line seldom gets
/// as far, and the less so the more commands the table has.
fn line_run(seed: Seed) -> (Vec<String>, u8, Arc<SimulatedConsole>, Option<i32>) {
    let mut random = Random::from_seed(seed);
    let (drawn, reaches_program) = (line_generate(&mut random), random.below(16) == 0);
    let mut line = if reaches_program { arguments(&["run", "-format", "json", SOURCE_PATH]) } else { drawn };
    if reaches_program && random.below(4) == 0 {
        line.extend(arguments(&["-compiler_fault", LINE_PROBES[random.below(LINE_PROBES.len() as u64) as usize]]));
    }
    let sources = if reaches_program { LINE_SOURCES_BUILDING } else { LINE_SOURCES };
    let source = sources[random.below(sources.len() as u64) as usize];
    let mut scripted = |code| match random.below(7) {
        0 => Scripted::Refused,
        3 => Scripted::ObjectsRefused,
        4 => Scripted::KilledOnce,
        1 => Scripted::Signal,
        2 => Scripted::Exit(code),
        _ => Scripted::Exit(0),
    };
    let (linker, program) = (scripted(1), scripted(77));
    let (linker, program) = match reaches_program {
        true if random.below(2) == 0 => (Scripted::Exit(0), Scripted::Exit(77)),
        true => (Scripted::Exit(0), program),
        false => (linker, program),
    };
    let console = Arc::new(SimulatedConsole::with_fault_points(Arc::new(FaultPoints::new(
        seed.stream(LINE_CONSOLE_STREAM),
        Faults::STANDARD,
    ))));
    let with_std = platform_simulated_with_std(console.clone());
    let faulted = Platform {
        console: console.clone(),
        environment: with_std.environment.clone(),
        ..Platform::simulated(seed, Faults::STANDARD)
    };
    directory_copy(with_std.files.as_ref(), Path::new(LIBRARY_PATH), faulted.files.as_ref(), Path::new(LIBRARY_PATH))
        .expect("std/ copies onto the simulated file system");
    faulted.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    let platform = platform_scripted(faulted, linker, program);
    let code = cli::run(&line, &platform);
    let own = match program {
        Scripted::Exit(code) if linker == Scripted::Exit(0) => Some(code),
        Scripted::ObjectsRefused | Scripted::KilledOnce if linker == Scripted::Exit(0) => Some(1),
        _ => None,
    };
    (line, code, console, own)
}

/// Whatever the line, R-336 and R-337: every line of the output is one event of the schema, the last is the one summary
/// and carries the exit code, which is one of the five by the outcome the events and standard error tell, or the
/// program's own, and the seed replays it byte for byte.
#[test]
fn every_line_ends_in_one_summary_and_exits_by_its_outcome() {
    let mut met = BTreeSet::new();
    let test = SeededTest::new("cli", "commands::every_line_ends_in_one_summary_and_exits_by_its_outcome", 3000);
    let seeds = seeds_pick(&test, &RealEnvironment::new());
    let mut summaries_after_loss = 0;
    for &seed in &seeds {
        let (line, code, console, own) = line_run(seed);
        let replay = format!("nya {line:?}: NYA_SEED={} cargo test --test {} {}", seed.0, test.target, test.name);
        let events = json_events(&console);
        for event in &events {
            let kind = event["event"].as_str().and_then(frontend::diagnostic::event_kind);
            let fields = kind.unwrap_or_else(|| panic!("{replay}: no kind of the schema: {event}")).fields;
            assert!(event["nya"] == 1 && fields.iter().all(|field| event.get(*field).is_some()), "{replay}: {event}");
        }
        let error = String::from_utf8(console.error()).expect("standard error is UTF-8");
        if console.output_error().is_some() {
            // Events are lost, any of them, so only what no loss changes holds: the exit code, and a summary's of it.
            assert!(code != EXIT_SUCCESS && error.contains("nya: the output was not written: "), "{replay}: {error}");
            for summary in events.iter().filter(|event| event["event"] == "summary") {
                assert_eq!(summary["exit_code"], code, "{replay}");
                summaries_after_loss += 1;
            }
            continue;
        }
        let summaries = events.iter().filter(|event| event["event"] == "summary").count();
        let summary = events.last().unwrap_or_else(|| panic!("{replay}: no event"));
        assert!(summaries == 1 && summary["event"] == "summary", "{replay}: {events:?}");
        assert_eq!(summary["exit_code"], code, "{replay}");
        let errors = errors_of(&events).len() as u64;
        assert_eq!(summary["counts"]["errors"].as_u64().unwrap_or(0), errors, "{replay}: {summary}");
        // A trace that did not write is said on standard error after the outcome, which has no file to point at.
        let (untraced, error): (Vec<&str>, Vec<&str>) = error
            .split_inclusive('\n')
            .partition(|line| line.contains("the trace ") && line.contains(" was not written: "));
        let error = error.concat();
        let internal = error.contains("internal error: ");
        let ran = events.iter().any(|event| event["event"] == "output");
        assert_eq!(code == EXIT_INTERNAL, internal && error.contains("\nreplay: nya "), "{replay}: {error}");
        match code {
            _ if internal => {}
            EXIT_SUCCESS => assert_eq!((errors, untraced.len(), error.as_str()), (0, 0, ""), "{replay}"),
            _ if ran && errors == 0 => {
                assert_eq!(own, Some(i32::from(code)), "{replay}: {error}");
            }
            EXIT_PROGRAM => {
                // `nya format +check` tells a file that is not formatted by a `difference` event, no diagnostic.
                let differs = events.iter().any(|event| event["event"] == "difference");
                assert!((errors > 0 || differs) && error.is_empty(), "{replay}: {error}");
            }
            EXIT_USAGE => assert!(errors == 0 && !error.is_empty(), "{replay}: {events:?}"),
            EXIT_ENVIRONMENT => {
                assert!(error.is_empty() && errors + untraced.len() as u64 >= 1, "{replay}: {error}");
            }
            _ => panic!("{replay}: exit {code} is none of the five"),
        }
        met.insert(code);
        if seed.0.is_multiple_of(16) {
            let (_, again, console_again, _) = line_run(seed);
            assert!(again == code && console_again.error() == console.error(), "{replay}: another run differs");
            assert!(console_again.output() == console.output(), "{replay}: another run writes other events");
        }
    }
    if seeds.len() > 1 {
        assert_eq!(met, BTreeSet::from([0, 1, 2, 3, 4, 77]), "the seeds reach every outcome");
        assert!(summaries_after_loss > 0, "some seed loses an event and writes its summary");
    }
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

/// `nya develop corpus -lines <lines> -seed <seed>` on `platform`: the corpus's files, sorted by path.
fn corpus_written(platform: &Platform, lines: u64, seed: u64) -> Vec<(PathBuf, Vec<u8>)> {
    let (lines, seed) = (lines.to_string(), seed.to_string());
    let code = cli::run(&arguments(&["develop", "corpus", "-lines", &lines, "-seed", &seed]), platform);
    assert_eq!(code, EXIT_SUCCESS, "nya develop corpus -lines {lines} -seed {seed}");
    let mut files = Vec::new();
    files_under(platform.files.as_ref(), &Path::new(SIMULATED_CURRENT_DIRECTORY).join(CORPUS_DIRECTORY), &mut files);
    files
}

fn newlines_total(files: &[(PathBuf, Vec<u8>)]) -> u64 {
    files.iter().map(|(_, bytes)| bytes.iter().filter(|&&byte| byte == b'\n').count() as u64).sum()
}

#[test]
fn develop_corpus_writes_files_that_parse_and_load_from_the_root_in_exactly_the_lines() {
    let platform = platform_simulated_with_std(Arc::new(SimulatedConsole::new()));
    // Each run replaces the files of the one before it, so a smaller corpus leaves none of a larger one's.
    for lines in [20_000, CORPUS_LINES, 60, 12, 7, 4, 3, 2, 1] {
        let files = corpus_written(&platform, lines, 1);
        assert_eq!(newlines_total(&files), lines, "-lines {lines}");
        assert!(files.len() > 2 || lines < CORPUS_LINES, "-lines {lines} writes {} files", files.len());
        for (path, bytes) in &files {
            let stem = path.file_stem().and_then(|stem| stem.to_str()).expect("a UTF-8 stem");
            assert!(bytes.starts_with(format!("scope {stem};\n").as_bytes()), "{} opens its scope", path.display());
            let tree = frontend::syntax::parse(bytes, frontend::diagnostic::FileId(0), stem);
            assert!(tree.diagnostics.is_empty(), "{}: {:?}", path.display(), tree.diagnostics);
        }
        let project = Path::new(SIMULATED_CURRENT_DIRECTORY).join(CORPUS_DIRECTORY);
        let layout = frontend::loader::Layout {
            library: frontend::loader::Library::of_scopes(LIBRARY_PATH, &["engine", "std"]),
            project: project.clone(),
        };
        let executor = harness::jobs::SimulatedExecutor::new(Seed(1));
        let loaded = frontend::loader::load(
            &platform,
            &executor,
            layout,
            &project.join("main.nl"),
            backend::lower::spirv_compile,
        );
        let reached = |path: &Path| loaded.files.iter().any(|file| loaded.database.path(file.file) == path);
        for (path, _) in &files {
            assert!(reached(path), "-lines {lines}: main.nl reaches {}", path.display());
        }
        for file in &loaded.files {
            let diagnostics = loaded.diagnostics(file.file);
            assert!(diagnostics.is_empty(), "{}: {diagnostics:?}", loaded.database.path(file.file).display());
        }
    }
}

#[test]
fn develop_corpus_writes_the_same_bytes_for_one_seed_alone() {
    let platform = || platform_simulated().0;
    let first = corpus_written(&platform(), CORPUS_LINES, 7);
    assert!(first == corpus_written(&platform(), CORPUS_LINES, 7), "seed 7 wrote another corpus the second time");
    assert!(first != corpus_written(&platform(), CORPUS_LINES, 8), "seeds 7 and 8 wrote one corpus");
}

#[test]
fn develop_corpus_holds_every_form_of_the_core_at_any_seed() {
    let small = (0..200).map(|seed| (1000, seed));
    for (lines, seed) in small.chain((0..50).map(|seed| (CORPUS_LINES, seed))) {
        let files = corpus_written(&platform_simulated().0, lines, seed);
        for word in CORPUS_CORE_WORDS {
            let held = files.iter().any(|(_, bytes)| {
                let tokens = frontend::syntax::lex(bytes);
                tokens.items(bytes).any(|item| item.text.strip_prefix(b"@").unwrap_or(item.text) == word.as_bytes())
            });
            assert!(held, "the {lines} lines of seed {seed} hold no `{word}`");
        }
    }
}

#[test]
fn develop_takes_corpus_alone_with_both_flags() {
    // Each line beside the word its error names.
    let usage_errors: &[(&[&str], &str)] = &[
        (&["develop", "corpora", "-lines", "10", "-seed", "1"], "`corpora`"),
        (&["develop", "corpus", "-lines", "10"], "seed"),
        (&["develop", "corpus", "-seed", "1"], "lines"),
        (&["develop", "corpus", "-lines", "0", "-seed", "1"], "lines"),
    ];
    for (words, named) in usage_errors {
        let (platform, console) = platform_simulated();
        let shown = words.join(" ");
        assert_eq!(cli::run(&arguments(words), &platform), EXIT_USAGE, "nya {shown} is a usage error");
        let error = String::from_utf8_lossy(&console.error()).into_owned();
        assert!(error.contains(named), "nya {shown} names {named}: {error}");
        let directory = Path::new(SIMULATED_CURRENT_DIRECTORY).join(CORPUS_DIRECTORY);
        assert!(!platform.files.exists(&directory.join("main.nl")), "nya {shown} writes nothing");
    }
}

#[test]
fn develop_corpus_exits_3_naming_the_path_it_cannot_write() {
    let (platform, console) = platform_simulated();
    let directory = Path::new(SIMULATED_CURRENT_DIRECTORY).join(CORPUS_DIRECTORY);
    platform.files.write(&directory, b"a file").expect("the simulated file system writes");
    let code = cli::run(&arguments(&["develop", "corpus", "-lines", "10", "-seed", "1"]), &platform);
    assert_eq!(code, EXIT_ENVIRONMENT);
    let error = String::from_utf8_lossy(&console.error()).into_owned();
    assert!(error.contains(&directory.display().to_string()), "the error names the path: {error}");
}

#[test]
fn develop_corpus_records_its_span_log_event_and_counters() {
    let (platform, _) = platform_simulated();
    let trace_path = "/project/trace.json";
    let line = ["develop", "corpus", "-lines", "2000", "-seed", "1", "-compiler_trace", trace_path];
    assert_eq!(cli::run(&arguments(&line), &platform), EXIT_SUCCESS);
    let trace = platform.files.read(Path::new(trace_path)).expect("the trace is written");
    let trace = String::from_utf8(trace).expect("the trace is UTF-8");
    for name in ["develop.corpus", "develop.files", "develop.lines", "develop.bytes"] {
        assert!(trace.contains(&format!("\"{name}\"")), "{name} is in the trace");
    }
}

/// The `answer` function every text program prints its checks through, a `b8` as `true` or `false`.
const TEXT_ANSWER: &str = r#"
const answer := fn(holds: b8) -> String {
    if holds {
        return "true";
    }
    return "false";
};
"#;

/// What one `nya run` of a text program gave: its exit code and what it wrote to each stream.
struct TextRun {
    code: u8,
    stdout: String,
    stderr: String,
}

/// The path a text program named `name` is written to.
fn text_program_path(name: &str) -> String {
    format!("target/cli/{name}/main.nl")
}

/// `nya run` over `source` and `TEXT_ANSWER`, written to `text_program_path(name)`.
fn text_program_run(name: &str, source: &str) -> TextRun {
    let (platform, console) = platform_real_captured();
    let path = text_program_path(name);
    let program = format!("{source}{TEXT_ANSWER}");
    platform.files.write(Path::new(&path), program.as_bytes()).expect("the program writes");
    let code = cli::run(&arguments(&["run", path.as_str(), "-format", "json"]), &platform);
    let events = json_events(&console);
    let stream = |name: &str| -> String {
        events
            .iter()
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .filter_map(|event| event["text"].as_str())
            .collect()
    };
    TextRun { code, stdout: stream("stdout"), stderr: stream("stderr") }
}

#[test]
fn r059_for_walks_arrays_strings_character_ranges_and_iterators() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";

const Countdown := struct {
    left: u32;
};

const Countdown.next := fn(state: *mut Countdown) -> ?u32 {
    if state.left == 0 {
        return .none;
    }
    state.left -= 1;
    return .some(state.left);
};

const Countdown.walk := fn(countdown: Countdown) -> Countdown {
    return countdown;
};

const Tree := struct {
    values: u32[7];
};

const TreeWalk := struct {
    tree: Tree;
    pending: u64[3];
    depth: u64;
    at: u64;
};

const Tree.walk := fn(tree: Tree) -> TreeWalk {
    return .{ tree = tree, pending = .{ 0, 0, 0 }, depth = 0, at = 0 };
};

const TreeWalk.next := fn(state: *mut TreeWalk) -> ?u32 {
    while state.at < 7 limit iterations 3 {
        state.pending[state.depth] = state.at;
        state.depth += 1;
        state.at = state.at * 2 + 1;
    }
    if state.depth == 0 {
        return .none;
    }
    state.depth -= 1;
    let node: u64 = state.pending[state.depth];
    state.at = node * 2 + 2;
    return .some(state.tree.values[node]);
};

const main := fn() {
    let values: u32[4] = .{ 1, 2, 3, 4 };
    let mut sum: u32 = 0;
    for value in values {
        sum += value;
    }
    io.println(answer(sum == 10));
    let mut letters: u32 = 0;
    for letter in 'a'..='z' {
        letters += 1;
    }
    io.println(answer(letters == 26));
    let mut scalars: u32 = 0;
    for character in "a\u{E9}\u{20AC}" {
        scalars += 1;
    }
    io.println(answer(scalars == 3));
    let countdown: Countdown = .{ left = 4 };
    let mut counted: u32 = 0;
    for left in countdown {
        counted += left;
    }
    io.println(answer(counted == 6));
    let tree: Tree = .{ values = .{ 4, 2, 6, 1, 3, 5, 7 } };
    let mut previous: u32 = 0;
    let mut ascending: b8 = true;
    let mut nodes: u32 = 0;
    for value in tree {
        if value != previous + 1 {
            ascending = false;
        }
        previous = value;
        nodes += 1;
    }
    io.println(answer(ascending and nodes == 7));
    let mut pairs: u32 = 0;
    for row in 0..3 {
        for column in 0..3 {
            if column == 2 {
                break;
            }
            if column == row {
                continue;
            }
            pairs += 1;
        }
    }
    io.println(answer(pairs == 4));
    let mut pending: u32 = 3;
    let mut rounds: u32 = 0;
    while pending > 0 limit iterations 3 {
        pending -= 1;
        rounds += 1;
    }
    io.println(answer(rounds == 3));
    let mut halves: u32 = 64;
    let mut steps: u32 = 0;
    while halves > 1 {
        halves /= 2;
        steps += 1;
    }
    io.println(answer(steps == 6));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("walks", SOURCE);
    assert_eq!(code, 0, "the walks program runs");
    assert_eq!(
        stdout, "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n",
        "an array, `'a'..='z'`, a `String`, an iterator, a tree walked in order, nested loops, a `while` at its `limit` \
         and one without"
    );
}

#[test]
fn r100_character_literal_holds_its_scalar_value_at_run_time() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let byte: u8 = 'a';
    io.println(answer(byte == 97));
    let next: u32 = 'a' + 1;
    io.println(answer(next == 98));
    let span: u32 = 'z' - 'a';
    io.println(answer(span == 25));
    let emoji := '\u{1F600}';
    io.println(answer(emoji.value() == 0x1F600));
    let control: char = '\x7F';
    io.println(answer(control.value() == 127));
    let single_quote := '\'';
    io.println(answer(single_quote.value() == 39));
    let wide: u32 = '\u{E9}';
    io.println(answer(wide == 233));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("characters", SOURCE);
    assert_eq!(code, 0, "the characters program runs");
    assert_eq!(stdout, "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n", "each literal holds its scalar value");
}

#[test]
fn r106_string_bytes_start_passes_to_c_and_escapes_give_their_bytes() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const say := fn(line: String) {
    let written := write(1, line.bytes().start, line.bytes().count);
};

const main := fn() {
    let escaped := "\n\t\0\\\"\'\u{1F600}";
    let bytes := escaped.bytes();
    say("passed through bytes().start\n");
    io.println(answer(bytes.count == 10));
    io.println(answer(bytes[0] == 0x0A));
    io.println(answer(bytes[1] == 0x09));
    io.println(answer(bytes[2] == 0x00));
    io.println(answer(bytes[3] == 0x5C));
    io.println(answer(bytes[4] == 0x22));
    io.println(answer(bytes[5] == 0x27));
    io.println(answer(bytes[6] == 0xF0));
    io.println(answer(bytes[7] == 0x9F));
    io.println(answer(bytes[8] == 0x98));
    io.println(answer(bytes[9] == 0x80));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("escapes", SOURCE);
    assert_eq!(code, 0, "the escapes program runs");
    assert_eq!(
        stdout, "passed through bytes().start\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n",
        "a `String` value reaches C through `.bytes().start`, written before any buffered line, and each escape is its bytes"
    );
}

#[test]
fn r107_text_views_at_run_time() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";
const text := scope "std/text";

const found_at := fn(found: ?u64, expected: u64) -> String {
    let mut verdict: String = "none";
    switch found {
        case .some(at): {
            verdict = answer(at == expected);
        };
        case .none: {};
    }
    return verdict;
};

const shown := fn(found: ?String) -> String {
    let mut result: String = "none";
    switch found {
        case .some(view): {
            result = view;
        };
        case .none: {};
    }
    return result;
};

const main := fn() {
    let line: String = "h\u{E9}llo, w\u{F6}rld";
    io.println(answer(line.count == 14));
    io.println(answer(line.bytes().count == 14));
    io.println(answer(line.bytes()[1] == 0xC3));
    io.println(line[0..3]);
    let viewed: String = line.view();
    io.println(answer(viewed == line));
    for part in text.split("a.b.c", '.') {
        io.println(part);
    }
    for part in text.split("a--b", "--") {
        io.println(part);
    }
    for word in text.fields("  one   two ") {
        io.println(word);
    }
    for row in text.lines("first\nsecond") {
        io.println(row);
    }
    io.println(text.trim("  pad  "));
    io.println(found_at(text.find("haystack", "st"), 3));
    io.println(found_at(text.find("haystack".bytes(), "st".bytes()), 3));
    io.println(found_at(text.find("haystack", "needle"), 0));
    io.println(answer(text.contains("haystack", "ays")));
    io.println(answer(text.starts_with("haystack", "hay")));
    io.println(answer(text.ends_with("haystack", "stack")));
    io.println(answer(text.ends_with("haystack", "hay")));
    io.println(shown(text.strip_prefix("prefix-rest", "prefix-")));
    io.println(shown(text.strip_suffix("rest.nl", ".nl")));
    io.println(shown(text.strip_prefix("rest", "prefix-")));
    io.println(found_at(text.find_with("Hello hello", "HELLO", .{ ignore_ascii_case = true, from = 1 }), 6));
    let continuation: u8[1] = .{ 0xA9 };
    io.println(found_at(text.find("\u{E9}".bytes(), continuation[..]), 1));
    io.println(answer(text.contains("haystack".bytes(), "ays".bytes())));
    io.println(answer(text.starts_with("haystack".bytes(), "hay".bytes())));
    io.println(answer(text.ends_with("haystack".bytes(), "stack".bytes())));
    switch text.strip_prefix("prefix-rest".bytes(), "prefix-".bytes()) {
        case .some(rest): {
            io.println(answer(rest.count == 4));
        };
        case .none: {
            io.println("none");
        };
    }
    switch text.strip_suffix("rest.nl".bytes(), ".nl".bytes()) {
        case .some(rest): {
            io.println(answer(rest.count == 4));
        };
        case .none: {
            io.println("none");
        };
    }
    io.println(
        found_at(text.find_with("Hello hello".bytes(), "HELLO".bytes(), .{ ignore_ascii_case = true, from = 1 }), 6),
    );
};
"#;
    const OUTPUT: &str = "true\ntrue\ntrue\nh\u{e9}\ntrue\na\nb\nc\na\nb\none\ntwo\nfirst\nsecond\npad\n\
                          true\ntrue\nnone\ntrue\ntrue\ntrue\nfalse\nrest\nrest\nnone\ntrue\ntrue\ntrue\ntrue\ntrue\n\
                          true\ntrue\ntrue\n";
    let TextRun { code, stdout, .. } = text_program_run("views", SOURCE);
    assert_eq!(code, 0, "the views program runs");
    assert_eq!(
        stdout, OUTPUT,
        "every `std/text` view over `String` and `Slice(*u8)` and each separator type's overload"
    );
}

/// Held unlisted until TODO.md's question on `Result` at P3 is answered: `text.from_utf8` and `text.from_c` return one.
#[test]
fn r107_from_utf8_and_from_c_validate_at_run_time() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";
const text := scope "std/text";

const main := fn() {
    let valid: u8[3] = .{ 0x61, 0xC3, 0xA9 };
    switch text.from_utf8(valid[..]) {
        case .value(decoded): {
            io.println(decoded);
        };
        case .error(_): {
            io.println("invalid");
        };
    }
    let broken: u8[4] = .{ 0x61, 0x62, 0xFF, 0x63 };
    switch text.from_utf8(broken[..]) {
        case .value(_): {
            io.println("valid");
        };
        case .error(failure): {
            switch failure {
                case .invalid_utf8(offset): {
                    io.println(answer(offset == 2));
                };
            }
        };
    }
    switch text.from_c("zero") {
        case .value(view): {
            io.println(view);
        };
        case .error(_): {
            io.println("invalid");
        };
    }
    let broken_c: u8[4] = .{ 0x61, 0xFF, 0x62, 0x00 };
    switch text.from_c(broken_c[..].start) {
        case .value(_): {
            io.println("valid");
        };
        case .error(failure): {
            switch failure {
                case .invalid_utf8(offset): {
                    io.println(answer(offset == 1));
                };
            }
        };
    }
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("validation", SOURCE);
    assert_eq!(code, 0, "the validation program runs");
    assert_eq!(
        stdout, "a\u{e9}\ntrue\nzero\ntrue\n",
        "`text.from_utf8` and `text.from_c` give the view of valid bytes and the offset of the first invalid one"
    );
}

/// Held unlisted until TODO.md's question on `text.cut` at P3 is answered: it returns a tuple, R-213 at P6.
#[test]
fn r107_text_cut_splits_at_the_first_separator() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";
const text := scope "std/text";

const halves := fn(cut: ?(String, String)) {
    switch cut {
        case .some(pair): {
            io.println(pair.0);
            io.println(pair.1);
        };
        case .none: {
            io.println("none");
        };
    }
};

const main := fn() {
    halves(text.cut("key=value=more", '='));
    halves(text.cut("key", '='));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("cut", SOURCE);
    assert_eq!(code, 0, "the cut program runs");
    assert_eq!(stdout, "key\nvalue=more\nnone\n", "`text.cut` splits at the first separator, `.none` without one");
}

#[test]
fn r107_text_buffer_copy_lossy_and_c_string_write_into_an_arena() {
    const SOURCE: &str = r#"scope main;

const arena := scope "std/arena";
const io := scope "std/io";
const text := scope "std/text";

const written := fn(done: Result(void, arena.OutOfMemory)) {
    switch done {
        case .value(_): {};
        case .error(_): {
            io.println("out of memory");
        };
    }
};

const kept := fn(made: Result(String, arena.OutOfMemory)) -> String {
    let mut view: String = "out of memory";
    switch made {
        case .value(made_view): {
            view = made_view;
        };
        case .error(_): {};
    }
    return view;
};

const allocations := fn(memory: *mut arena.Arena) {
    let mut buffer := text.Buffer.create(memory);
    written(buffer.write("ab"));
    written(buffer.write('\u{E7}'));
    written(buffer.write("d"));
    io.println(buffer.view());
    let line: String = "h\u{E9}llo, w\u{F6}rld";
    io.println(kept(line[8..14].copy(memory)));
    let broken: u8[4] = .{ 0x61, 0x62, 0xFF, 0x63 };
    io.println(kept(text.from_utf8_lossy(memory, broken[..])));
    switch text.c_string(memory, "stop here"[0..4]) {
        case .value(terminated): {
            switch text.from_c(terminated) {
                case .value(view): {
                    io.println(view);
                };
                case .error(_): {
                    io.println("invalid");
                };
            }
        };
        case .error(_): {
            io.println("out of memory");
        };
    }
};

const main := fn() {
    switch arena.Arena.create(.{ capacity_bytes = 65536 }) {
        case .value(made): {
            let mut memory := made;
            allocations(&mut memory);
            memory.destroy();
        };
        case .error(_): {
            io.println("no arena");
        };
    }
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("allocations", SOURCE);
    assert_eq!(code, 0, "the allocations program runs");
    assert_eq!(
        stdout, "ab\u{e7}d\nw\u{f6}rld\nab\u{fffd}c\nstop\n",
        "a `text.Buffer` writes `String`s and a `char`, `copy` keeps a view, the lossy constructor writes U+FFFD and \
         `text.c_string` ends its copy with a zero byte `text.from_c` stops at"
    );
}

#[test]
fn r109_string_walk_yields_each_scalar_value() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let line: String = "h\u{E9}llo";
    let mut characters: u32 = 0;
    let mut accented: u32 = 0;
    for character in line {
        characters += 1;
        if character == '\u{E9}' {
            accented += 1;
        }
    }
    io.println(answer(characters == 5));
    io.println(answer(accented == 1));
    let mut bytes: u32 = 0;
    for byte in line.bytes() {
        bytes += 1;
    }
    io.println(answer(bytes == 6));
    io.println(answer(line.bytes()[1] == 0xC3));
    let mut last: u32 = 0;
    for character in "a\u{1F600}" {
        last = character.value();
    }
    io.println(answer(last == 0x1F600));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("string_walk", SOURCE);
    assert_eq!(code, 0, "the string walk program runs");
    assert_eq!(stdout, "true\ntrue\ntrue\ntrue\ntrue\n", "a `String` walks as `char`s, its bytes as `u8`s");
}

#[test]
fn r110_strings_compare_by_bytes_pointers_by_pointee_and_nan_unequal() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Meters := distinct u32;

const self_equal := fn(value: f64) -> b8 {
    return value == value;
};

const main := fn() {
    let apple: String = "apple";
    let banana: String = "banana";
    let built: String = "apple pie"[0..5];
    let accented: String = "\u{E9}";
    let last: String = "z";
    io.println(answer(apple == built));
    io.println(answer(apple != banana));
    io.println(answer(apple == banana));
    io.println(answer(apple.compare(&banana) == .less));
    io.println(answer(accented.compare(&last) == .greater));
    io.println(answer(apple.compare(&built) == .equal));
    let left: u32 = 7;
    let right: u32 = 7;
    io.println(answer(&left == &right));
    io.println(answer(meta.same(&left, &right)));
    io.println(answer(meta.same(&left, &left)));
    io.println(answer(Meters.(5) == Meters.(5)));
    let order: Order = .less;
    io.println(answer(order == .less));
    io.println(answer(order == Order.greater));
    io.println(answer(order != .greater));
    let near: f32x3 = .{ 1, 2, 3 };
    let far: f32x3 = .{ 1, 2, 4 };
    io.println(answer(near == far));
    io.println(answer(near == near));
    let zero: f64 = 0.0;
    io.println(answer(self_equal(zero / zero)));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("equality", SOURCE);
    assert_eq!(code, 0, "the equality program runs");
    assert_eq!(
        stdout, "true\ntrue\nfalse\ntrue\ntrue\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\ntrue\nfalse\ntrue\nfalse\n",
        "`String`s compare by bytes, pointers by pointee, `meta.same` by address, enums by value, NaN is unequal to itself"
    );
}

#[test]
fn r111_string_switch_matches_by_bytes() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";

const rank := fn(word: String) -> String {
    let mut found: String = "other";
    switch word {
        case "alpha": {
            found = "first";
        };
        case "beta": {
            found = "second";
        };
        case "\u{E9}": {
            found = "composed";
        };
        case _: {};
    }
    return found;
};

const main := fn() {
    io.println(rank("alpha"));
    io.println(rank("alphabet"[0..5]));
    io.println(rank("beta"));
    io.println(rank("alph"));
    io.println(rank("\u{E9}"));
    io.println(rank("e\u{301}"));
    io.println(rank(""));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("string_switch", SOURCE);
    assert_eq!(code, 0, "the string switch program runs");
    assert_eq!(
        stdout, "first\nfirst\nsecond\nother\ncomposed\nother\nother\n",
        "a `String` matches the literal case of its bytes, any other the `case _`"
    );
}

#[test]
fn r112_join_writes_the_parts_into_an_arena() {
    const SOURCE: &str = r#"scope main;

const arena := scope "std/arena";
const io := scope "std/io";
const text := scope "std/text";

const kept := fn(made: Result(String, arena.OutOfMemory)) -> String {
    let mut view: String = "out of memory";
    switch made {
        case .value(made_view): {
            view = made_view;
        };
        case .error(_): {};
    }
    return view;
};

const joined := fn(memory: *mut arena.Arena) {
    let parts: String[3] = .{ "ab", "\u{E7}", "d" };
    let line := kept(text.join(memory, parts[..]));
    io.println(line);
    io.println(answer(line.bytes().count == 5));
    let empty: String[0] = .{};
    let nothing := kept(text.join(memory, empty[..]));
    io.println(answer(nothing.count == 0));
};

const main := fn() {
    switch arena.Arena.create(.{ capacity_bytes = 4096 }) {
        case .value(made): {
            let mut memory := made;
            joined(&mut memory);
            memory.destroy();
        };
        case .error(_): {
            io.println("no arena");
        };
    }
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("join", SOURCE);
    assert_eq!(code, 0, "the join program runs");
    assert_eq!(stdout, "ab\u{e7}d\ntrue\ntrue\n", "`text.join` writes the parts in order into the arena");
}

#[test]
fn r107_string_slice_off_a_character_boundary_traps_with_bounds() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";

const cut := fn(line: String, end: u64) -> String {
    return line[0..end];
};

const main := fn() {
    io.println(cut("h\u{E9}llo", 3));
    io.println(cut("h\u{E9}llo", 2));
    io.println("unreached");
};
"#;
    const EXIT_TRAP: u8 = 101;
    let TextRun { code, stdout, stderr } = text_program_run("slice_trap", SOURCE);
    assert_eq!(code, EXIT_TRAP, "a trap ends the program with status 101, R-121: {stderr}");
    assert!(!stdout.contains("unreached"), "the slice inside `é` never returns: {stdout}");
    let slice_line = SOURCE.lines().position(|line| line.contains("return line[0..end];")).expect("the slice") + 1;
    let first = stderr.lines().next().unwrap_or_default();
    let site = format!("{}:{slice_line}:", text_program_path("slice_trap"));
    assert!(first.starts_with("trap: bounds at "), "the first line names the kind `bounds`: {stderr}");
    assert!(first.contains(&site), "the trap is at the slice, {site}: {stderr}");
}

#[test]
fn r108_char_walk_skips_surrogates_and_from_checks_the_scalar_range() {
    const SOURCE: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const capital := fn(checked: ?char) -> String {
    let mut verdict: String = "none";
    switch checked {
        case .some(found): {
            verdict = answer(found == 'A');
        };
        case .none: {};
    }
    return verdict;
};

const main := fn() {
    let mut scalars: u32 = 0;
    let mut first: u32 = 0;
    let mut last: u32 = 0;
    for character in '\u{D7FF}'..='\u{E000}' {
        if scalars == 0 {
            first = character.value();
        }
        last = character.value();
        scalars += 1;
    }
    io.println(answer(scalars == 2));
    io.println(answer(first == 0xD7FF));
    io.println(answer(last == 0xE000));
    io.println(capital(char.from(0xD800)));
    io.println(capital(char.from(0xDFFF)));
    io.println(capital(char.from(0x110000)));
    io.println(capital(char.from(0x10FFFF)));
    io.println(capital(char.from(0x41)));
    io.println(answer(meta.size_of(?char) == 4));
};
"#;
    let TextRun { code, stdout, .. } = text_program_run("char_values", SOURCE);
    assert_eq!(code, 0, "the char program runs");
    assert_eq!(
        stdout, "true\ntrue\ntrue\nnone\nnone\nnone\nfalse\ntrue\ntrue\n",
        "the walk steps over U+D800 to U+DFFF, `char.from` refuses surrogates and 0x110000, `?char` is four bytes"
    );
}

/// The `rank` function of R-111's lookup test over `cases` string literal cases, each setting its own number.
fn string_switch_source(cases: &[&str]) -> String {
    let arms: String = cases
        .iter()
        .enumerate()
        .map(|(index, case)| format!("        case \"{case}\": {{\n            found = {};\n        }};\n", index + 1))
        .collect();
    format!(
        "scope main;\n\nconst rank := fn(word: String) -> u32 {{\n    let mut found: u32 = 0;\n    switch word {{\n\
         {arms}        case _: {{}};\n    }}\n    return found;\n}};\n\nconst main := fn() {{\n    \
         let found := rank(\"beta\");\n}};\n"
    )
}

/// The opcodes of `rank` in the IR `-compiler_dump codegen` prints for `source`, built under `target/cli/<name>/`.
fn rank_opcodes(name: &str, source: &str) -> Vec<String> {
    let (platform, console) = platform_real_captured();
    let path = text_program_path(name);
    platform.files.write(Path::new(&path), source.as_bytes()).expect("the program writes");
    let code =
        cli::run(&arguments(&["build", path.as_str(), "-compiler_dump", "codegen", "-format", "json"]), &platform);
    assert_eq!(code, 0, "the string switch builds");
    let opcodes: Vec<String> = json_events(&console)
        .into_iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "codegen")
        .filter(|event| event["function"].as_str().is_some_and(|function| function.contains("rank(")))
        .filter_map(|event| event["opcode"].as_str().map(str::to_owned))
        .collect();
    assert!(!opcodes.is_empty(), "the dump holds `rank`'s instructions");
    opcodes
}

#[test]
fn r111_string_switch_is_one_lookup_built_at_compile_time() {
    const FEW: &[&str] = &["alpha", "beta"];
    const MANY: &[&str] = &["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"];
    let switches = |opcodes: &[String]| opcodes.iter().filter(|opcode| *opcode == "switch").count();
    let few = rank_opcodes("string_switch_few", &string_switch_source(FEW));
    let many = rank_opcodes("string_switch_many", &string_switch_source(MANY));
    assert_eq!(
        switches(&few),
        1,
        "two cases dispatch through one `switch` on what the compile time lookup finds, not a chain of tries: {few:?}"
    );
    assert_eq!(
        switches(&many),
        1,
        "eight cases dispatch through one `switch` on what the compile time lookup finds, not a chain of tries: {many:?}"
    );
}
// ------------------------------------------------------------------------------------- hot reload, R-019, R-353

/// Where the hot reload tests write their projects, under the build's own directory.
const HOT_DIRECTORY: &str = "target/cli_tests";
/// Each frame sleeps 5 ms, so a frame count is a time.
const FRAME_SLEEP: &str = "5000";
/// How long a probe waits for `nya watch` to publish its sockets, in nanoseconds.
const SOCKET_WAIT_NS: u64 = 30_000_000_000;
/// How long a refused connection may stay open, and an accepted one stays open at least, in nanoseconds.
const CLOSE_WAIT_NS: u64 = 2_000_000_000;
/// The longest a thread may go without a safe point before `nya watch` names it, R-019, in milliseconds.
const HELD_AFTER_MS: u64 = 1000;
/// The `arguments` of a `socket_refused` log event name its socket: the agent's 0, the warm database's 1.
const SOCKET_AGENT: u64 = 0;
const SOCKET_DATABASE: u64 = 1;
const MODE_TYPE_MASK: u32 = 0o170_000;
const MODE_SOCKET: u32 = 0o140_000;
const MODE_REGULAR: u32 = 0o100_000;
const MODE_PERMISSIONS_MASK: u32 = 0o777;
const MODE_OWNER_ONLY: u32 = 0o600;

/// A program's directory under `HOT_DIRECTORY`: its `main.nl` and the edited source a `rename` saves over it.
struct HotProject {
    main: PathBuf,
    edit: PathBuf,
}

impl HotProject {
    /// Clears what an earlier run left of the project, its `out/` sockets and tokens among it, then writes
    /// `source(main, edit)` as `main.nl` and `edited(main, edit)` beside the directory, both handed the absolute paths
    /// the program's `rename` saves through.
    fn write(name: &str, source: impl Fn(&str, &str) -> String, edited: impl Fn(&str, &str) -> String) -> Self {
        let files = RealFileSystem::new();
        let root = Platform::real().environment.current_directory().expect("the current directory reads");
        let main = Path::new(HOT_DIRECTORY).join(name).join("main.nl");
        let edit = Path::new(HOT_DIRECTORY).join(format!("{name}.edit.nl"));
        tree_clear(&files, &Path::new(HOT_DIRECTORY).join(name));
        if files.exists(&edit) {
            files.remove_file(&edit).expect("an earlier run's edit is removed");
        }
        let main_absolute = root.join(&main).display().to_string();
        let edit_absolute = root.join(&edit).display().to_string();
        files.write(&main, source(&main_absolute, &edit_absolute).as_bytes()).expect("the source is written");
        files.write(&edit, edited(&main_absolute, &edit_absolute).as_bytes()).expect("the edit is written");
        Self { main, edit }
    }

    fn main_text(&self) -> String {
        self.main.display().to_string()
    }

    /// The project's `out/<directory>`.
    fn out(&self, directory: &str) -> PathBuf {
        self.main.with_file_name("out").join(directory)
    }
}

/// Removes every file under `directory`, sockets among them, leaving only empty directories; nothing when it is absent.
fn tree_clear(files: &RealFileSystem, directory: &Path) {
    for entry in files.read_dir(directory).unwrap_or_default() {
        if files.read_dir(&entry).is_ok() {
            tree_clear(files, &entry);
        } else {
            files.remove_file(&entry).expect("an earlier run's file is removed");
        }
    }
}

/// The build modes run through ORC, R-019: every hot reload test runs in each.
const ORC_MODES: [&str; 2] = ["debug", "dev"];

/// `nya <words> -format json` on the real platform with its console captured: the exit code and every JSON event.
fn real_events(words: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let mut line = arguments(words);
    line.extend(arguments(&["-format", "json"]));
    let code = cli::run(&line, &platform);
    (code, json_events(&console))
}

/// The program's standard output, one entry per line, from its `output` events.
fn program_lines(events: &[serde_json::Value]) -> Vec<String> {
    let text: String = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    text.lines().map(str::to_owned).collect()
}

/// Whether a `watch` event is of `kind`, R-018's `pending`, `applied`, `rejected`, `rerun` or `held`, R-352.
fn watch_event_is(event: &serde_json::Value, kind: &str) -> bool {
    event["event"] == "watch" && event["kind"] == kind
}

/// The prelude of every hot reload program: `std/io`, `std/hot`, and C's `rename` to save an edit and `usleep` to
/// pace frames.
const HOT_PRELUDE: &str = "scope main;\n\nconst io := scope \"std/io\";\nconst hot := scope \"std/hot\";\n\n\
@c_import(.{ library = \"c\" })\nconst rename: fn(old: *u8, new: *u8) -> s32;\n\n\
@c_import(.{ library = \"c\" })\nconst usleep: fn(microseconds: u32) -> s32;\n";

/// 400 frames of 5 ms, each calling `first` directly, `second` through a function value in a constant and `third`
/// through one in a local struct, each printing its `version`; at frame 20 the edit is saved, and every frame ends at
/// `hot.safe_point()`.
fn frames_source(version: &str, main: &str, edit: &str) -> String {
    format!(
        "{HOT_PRELUDE}
const Hooks := struct {{ on_frame: fn() -> void; }};

const first := fn() {{
    io.println(\"first {version}\");
}};

const second := fn() {{
    io.println(\"second {version}\");
}};

const third := fn() {{
    io.println(\"third {version}\");
}};

const hooks := Hooks.{{ on_frame = second }};

const main := fn() {{
    let local := Hooks.{{ on_frame = third }};
    let mut frame: u32 = 0;
    while frame < 400 limit iterations 400 {{
        first();
        let from_constant := hooks.on_frame;
        from_constant();
        let from_local := local.on_frame;
        from_local();
        if frame == 20 {{
            rename(\"{edit}\", \"{main}\");
        }}
        hot.safe_point();
        usleep({FRAME_SLEEP});
        frame += 1;
    }}
}};
"
    )
}

#[test]
fn r019_watch_patches_calls_and_stored_function_values_at_once_at_a_safe_point() {
    for mode in ORC_MODES {
        let project = HotProject::write(
            &format!("r019_at_once_{mode}"),
            |main, edit| frames_source("old", main, edit),
            |main, edit| frames_source("new", main, edit),
        );
        let (code, events) = real_events(&["watch", &project.main_text(), mode]);
        assert_eq!(code, 0, "nya watch {mode} exits with the program's code: {events:?}");
        let lines = program_lines(&events);
        assert_eq!(lines.len(), 1200, "400 frames of three lines in {mode}: {lines:?}");
        let frames: Vec<&str> = lines
            .chunks(3)
            .map(|frame| {
                let version = frame[0].strip_prefix("first ").expect("a frame starts at `first`");
                let expected = [format!("first {version}"), format!("second {version}"), format!("third {version}")];
                assert_eq!(frame, expected, "a frame's direct call and both stored values run one revision in {mode}");
                version
            })
            .collect();
        assert!(
            frames[..=20].iter().all(|version| *version == "old"),
            "no frame before the save is patched in {mode}: {frames:?}"
        );
        let first_new = frames.iter().position(|version| *version == "new").expect("the save is patched in");
        assert!(
            frames[first_new..].iter().all(|version| *version == "new"),
            "a patch stays applied in {mode}: {frames:?}"
        );
    }
}

#[test]
fn r019_only_watch_patches_run_never_does() {
    for mode in ORC_MODES {
        let project = HotProject::write(
            &format!("r019_run_{mode}"),
            |main, edit| frames_source("old", main, edit),
            |main, edit| frames_source("new", main, edit),
        );
        let (code, events) = real_events(&["run", &project.main_text(), mode]);
        assert_eq!(code, 0, "nya run {mode} exits with the program's code: {events:?}");
        let lines = program_lines(&events);
        let unpatched: Vec<String> =
            (0..400).flat_map(|_| ["first old", "second old", "third old"]).map(str::to_owned).collect();
        assert_eq!(lines, unpatched, "only nya watch patches, in {mode} too");
        assert!(!events.iter().any(|event| event["event"] == "watch"), "nya run writes no watch event in {mode}");
        assert!(
            !RealFileSystem::new().exists(&project.edit),
            "the program saves its edit under nya run {mode} too, so the run is not vacuous"
        );
    }
}

/// 400 frames of 5 ms calling `first`, the edit saved at frame 20, and `hot.safe_point()` reached in frames 0 to 19
/// and 320 to 399 only, so for 1.5 s after the save the thread reaches none.
fn held_source(version: &str, main: &str, edit: &str) -> String {
    format!(
        "{HOT_PRELUDE}
const first := fn() {{
    io.println(\"first {version}\");
}};

const main := fn() {{
    let mut frame: u32 = 0;
    while frame < 400 limit iterations 400 {{
        first();
        if frame == 20 {{
            rename(\"{edit}\", \"{main}\");
        }}
        if frame < 20 {{
            hot.safe_point();
        }}
        if frame >= 320 {{
            hot.safe_point();
        }}
        usleep({FRAME_SLEEP});
        frame += 1;
    }}
}};
"
    )
}

#[test]
fn r019_patch_waits_for_the_next_safe_point_and_a_held_one_is_named() {
    let project = HotProject::write(
        "r019_held",
        |main, edit| held_source("old", main, edit),
        |main, edit| held_source("new", main, edit),
    );
    let (code, events) = real_events(&["watch", &project.main_text(), "debug"]);
    assert_eq!(code, 0, "nya watch exits with the program's code: {events:?}");
    let expected: Vec<String> =
        (0..400).map(|frame| if frame <= 320 { "first old" } else { "first new" }).map(str::to_owned).collect();
    assert_eq!(
        program_lines(&events),
        expected,
        "the patch applies at frame 320's safe point, the first after the save"
    );
    let held: Vec<usize> = (0..events.len()).filter(|index| watch_event_is(&events[*index], "held")).collect();
    assert_eq!(held.len(), 1, "one held event names the thread that reaches no safe point: {events:?}");
    let held_event = &events[held[0]];
    assert_eq!(held_event["threads"], serde_json::json!([0]), "the held thread is the main thread: {held_event}");
    let waited = held_event["time_ms"].as_f64().expect("a held event carries the milliseconds waited");
    assert!(waited >= HELD_AFTER_MS as f64, "the held event is written once the patch has waited one second: {waited}");
    let lines_before_held = program_lines(&events[..held[0]]).len();
    assert!(
        (21..=321).contains(&lines_before_held),
        "the held event comes after the save and before the patch applies: {lines_before_held} lines before it"
    );
}

/// Frames 0 to 19 reach `hot.safe_point()`, then `main` calls `step` twice. The old `step` saves the edit and waits at
/// safe points until `marker`, patched from 1 to 2, says the patch applied, then prints its end from its old code.
fn mapped_source(main: &str, edit: &str) -> String {
    format!(
        "{HOT_PRELUDE}
const marker := fn() -> u32 {{
    return 1;
}};

const step := fn() {{
    io.println(\"step old begin\");
    rename(\"{edit}\", \"{main}\");
    let mut waited: u32 = 0;
    while marker() == 1 and waited < 400 limit iterations 400 {{
        hot.safe_point();
        usleep({FRAME_SLEEP});
        waited += 1;
    }}
    io.println(\"step old end\");
}};

const main := fn() {{
    let mut frame: u32 = 0;
    while frame < 20 limit iterations 20 {{
        hot.safe_point();
        usleep({FRAME_SLEEP});
        frame += 1;
    }}
    step();
    step();
}};
"
    )
}

fn mapped_edited(_main: &str, _edit: &str) -> String {
    format!(
        "{HOT_PRELUDE}
const marker := fn() -> u32 {{
    return 2;
}};

const step := fn() {{
    io.println(\"step new begin\");
    io.println(\"step new end\");
}};

const main := fn() {{
    let mut frame: u32 = 0;
    while frame < 20 limit iterations 20 {{
        hot.safe_point();
        usleep({FRAME_SLEEP});
        frame += 1;
    }}
    step();
    step();
}};
"
    )
}

#[test]
fn r019_code_a_frame_still_runs_stays_mapped_until_it_returns() {
    for mode in ORC_MODES {
        let project = HotProject::write(&format!("r019_mapped_{mode}"), mapped_source, mapped_edited);
        let (code, events) = real_events(&["watch", &project.main_text(), mode]);
        assert_eq!(code, 0, "the old frame returns through its old code without a crash in {mode}: {events:?}");
        assert_eq!(
            program_lines(&events),
            ["step old begin", "step old end", "step new begin", "step new end"],
            "the patched step's old frame finishes in its old code, the next call runs the new, in {mode}"
        );
    }
}

/// 3000 frames of at least 5 ms at `hot.safe_point()`, then `done`: 15 s, past the probes' six waits of
/// `CLOSE_WAIT_NS`.
fn socket_source(_main: &str, _edit: &str) -> String {
    format!(
        "{HOT_PRELUDE}
const main := fn() {{
    let mut frame: u32 = 0;
    while frame < 3000 limit iterations 3000 {{
        hot.safe_point();
        usleep({FRAME_SLEEP});
        frame += 1;
    }}
    io.println(\"done\");
}};
"
    )
}

/// Whether `entries` are one socket and one non-empty regular file, both owner-only: the state R-353 publishes, which
/// a writer may reach through a temporary file, an empty one or a later `chmod`.
fn socket_directory_published(files: &RealFileSystem, entries: &[PathBuf]) -> bool {
    let modes: Vec<u32> = entries.iter().filter_map(|entry| files.mode(entry).ok()).collect();
    let of_type = |kind: u32| modes.iter().filter(|mode| *mode & MODE_TYPE_MASK == kind).count();
    let token_written = entries.iter().zip(&modes).any(|(entry, mode)| {
        *mode & MODE_TYPE_MASK == MODE_REGULAR && files.read(entry).is_ok_and(|token| !token.is_empty())
    });
    entries.len() == 2
        && modes.len() == 2
        && of_type(MODE_SOCKET) == 1
        && of_type(MODE_REGULAR) == 1
        && token_written
        && modes.iter().all(|mode| mode & MODE_PERMISSIONS_MASK == MODE_OWNER_ONLY)
}

/// Polls `directory` until it is published, `finished` is set or `SOCKET_WAIT_NS` passes, then returns its entries.
fn entries_wait(directory: &Path, finished: &AtomicBool) -> Vec<PathBuf> {
    let files = RealFileSystem::new();
    let clock = RealClock::new();
    let deadline = clock.now_ns() + SOCKET_WAIT_NS;
    loop {
        let entries = files.read_dir(directory).unwrap_or_default();
        if socket_directory_published(&files, &entries) || finished.load(Ordering::Acquire) || clock.now_ns() > deadline
        {
            return entries;
        }
        std::thread::yield_now();
    }
}

/// Whether the peer closes `stream` within `CLOSE_WAIT_NS`, whatever it sends before; `false` once the wait times out
/// with the connection still open.
fn closed_by_peer(stream: &mut dyn LocalStream) -> bool {
    let clock = RealClock::new();
    let deadline = clock.now_ns() + CLOSE_WAIT_NS;
    let mut buffer = [0u8; 256];
    loop {
        let Some(wait) = deadline.checked_sub(clock.now_ns()) else { return false };
        match stream.read(&mut buffer, wait) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::TimedOut => return false,
            Err(error) if matches!(error.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => return true,
            Err(error) => panic!("the connection reads, closed or open: {error}"),
        }
    }
}

/// Checks one owner-only socket directory: one socket and one token file, both mode 0600; a connection that presents
/// no token or a wrong one is closed, and one that presents the token stays open. Returns the token.
fn owner_only_socket_check(directory: &Path, finished: &AtomicBool) -> Vec<u8> {
    let files = RealFileSystem::new();
    let entries = entries_wait(directory, finished);
    assert_eq!(entries.len(), 2, "{} holds the socket and its token: {entries:?}", directory.display());
    let modes: Vec<u32> = entries.iter().map(|entry| files.mode(entry).expect("the entry's mode reads")).collect();
    for (entry, mode) in entries.iter().zip(&modes) {
        assert_eq!(mode & MODE_PERMISSIONS_MASK, MODE_OWNER_ONLY, "{} is owner-only", entry.display());
    }
    let socket = entries
        .iter()
        .zip(&modes)
        .find(|(_, mode)| *mode & MODE_TYPE_MASK == MODE_SOCKET)
        .map(|(entry, _)| entry.clone())
        .expect("one entry is the socket");
    let token_path = entries
        .iter()
        .zip(&modes)
        .find(|(_, mode)| *mode & MODE_TYPE_MASK == MODE_REGULAR)
        .map(|(entry, _)| entry.clone())
        .expect("the other is the token file");
    let token = files.read(&token_path).expect("the token reads");
    assert!(!token.is_empty(), "the token is not empty");
    let sockets = RealLocalSocket {};
    let mut silent = sockets.connect(&socket).expect("the socket accepts a connection");
    silent.write_close().expect("the writing side closes");
    assert!(closed_by_peer(silent.as_mut()), "a connection presenting no token is closed");
    let mut wrong = sockets.connect(&socket).expect("the socket accepts a connection");
    let wrong_token: Vec<u8> = token.iter().map(|byte| !byte).collect();
    wrong.write_all(&wrong_token).expect("the wrong token is sent");
    wrong.write_close().expect("the writing side closes");
    assert!(closed_by_peer(wrong.as_mut()), "a connection presenting a wrong token is closed");
    let mut accepted = sockets.connect(&socket).expect("the socket accepts a connection");
    accepted.write_all(&token).expect("the token is sent");
    assert!(!closed_by_peer(accepted.as_mut()), "a connection presenting the token stays open");
    token
}

/// The `arguments` of the trace's `socket_refused` log events at `warn`, R-353: the socket and the bytes presented,
/// sorted.
fn trace_refusals(path: &Path) -> Vec<[u64; 2]> {
    let trace = RealFileSystem::new().read(path).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let mut refusals: Vec<[u64; 2]> = trace["traceEvents"]
        .as_array()
        .expect("the trace has events")
        .iter()
        .filter(|event| event["ph"] == "i" && event["name"] == "socket_refused" && event["args"]["level"] == "warn")
        .map(|event| {
            let arguments = &event["args"]["arguments"];
            [0, 1].map(|index| arguments[index].as_u64().expect("a refusal's arguments are numbers"))
        })
        .collect();
    refusals.sort_unstable();
    refusals
}

#[test]
fn r353_agent_and_database_sockets_owner_only_and_tokenless_connections_closed_and_logged() {
    let mut tokens = Vec::new();
    for run in 0..2 {
        let project = HotProject::write(&format!("r353_run_{run}"), socket_source, socket_source);
        let trace_path = project.out("trace.json");
        let finished = Arc::new(AtomicBool::new(false));
        let outcome = Arc::new(Mutex::new(None));
        let probes = Arc::new(Mutex::new(None));
        let (watch_finished, watch_outcome, watch_main) = (finished.clone(), outcome.clone(), project.main_text());
        let watch_trace = trace_path.display().to_string();
        let (probe_finished, probe_result, hot, database) =
            (finished.clone(), probes.clone(), project.out("hot"), project.out("database"));
        ThreadExecutor::new(2).run(Box::new(move |spawner| {
            spawner.spawn(Box::new(move |_| {
                let result = real_events(&["watch", &watch_main, "debug", "-compiler_trace", &watch_trace]);
                *watch_outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
                watch_finished.store(true, Ordering::Release);
            }));
            let agent_token = owner_only_socket_check(&hot, &probe_finished);
            let database_token = owner_only_socket_check(&database, &probe_finished);
            *probe_result.lock().unwrap_or_else(PoisonError::into_inner) = Some((agent_token, database_token));
        }));
        let (code, events) =
            outcome.lock().unwrap_or_else(PoisonError::into_inner).take().expect("nya watch ran to its end");
        assert_eq!(code, 0, "the program runs on to its own exit: {events:?}");
        assert_eq!(program_lines(&events), ["done"], "the program runs on past the refused connections");
        let (agent_token, database_token) =
            probes.lock().unwrap_or_else(PoisonError::into_inner).take().expect("the probes ran");
        let presented = |token: &[u8]| token.len() as u64;
        let mut expected = vec![
            [SOCKET_AGENT, 0],
            [SOCKET_AGENT, presented(&agent_token)],
            [SOCKET_DATABASE, 0],
            [SOCKET_DATABASE, presented(&database_token)],
        ];
        expected.sort_unstable();
        assert_eq!(
            trace_refusals(&trace_path),
            expected,
            "each of the four refused connections is logged once, the two accepted ones never"
        );
        tokens.push((agent_token, database_token));
    }
    assert_ne!(tokens[0].0, tokens[1].0, "each session writes a random agent token");
    assert_ne!(tokens[0].1, tokens[1].1, "each session writes a random database token");
}

// ------------------------------------------------------------------------------------------------------------- P5

const EXAMPLES_PATH: &str = "/project/examples";
const PROJECT_DIRECTORY: &str = "/project";
/// The phase whose gate these tests are: a skill command of a later phase may still exit 2 naming it.
const PHASE_NUMBER: u32 = 5;

/// Copies the checkout's `directory`, its subdirectories included, onto `files` under `target`.
fn checkout_copy(directory: &str, files: &dyn FileSystem, target: &Path) {
    directory_copy(&RealFileSystem::new(), Path::new(directory), files, target)
        .unwrap_or_else(|error| panic!("{directory}/ copies: {error}"));
}

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, and `files`.
pub(crate) fn platform_with_std(files: &[(&str, &str)]) -> Platform {
    let platform = platform_simulated_with_std(Arc::new(SimulatedConsole::new()));
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

/// The real environment of a project in `directory`, its `lib/` the copy beside it.
struct ProjectEnvironment {
    directory: PathBuf,
}

impl Environment for ProjectEnvironment {
    fn arguments(&self) -> io::Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn variable(&self, name: &str) -> Option<String> {
        if name == "NYA_LIB" {
            Some(self.directory.join("lib").to_string_lossy().into_owned())
        } else {
            RealEnvironment::new().variable(name)
        }
    }

    fn thread_count(&self) -> usize {
        RealEnvironment::new().thread_count()
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        Ok(self.directory.clone())
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        RealEnvironment::new().executable_path()
    }

    fn temporary_directory(&self) -> PathBuf {
        RealEnvironment::new().temporary_directory()
    }
}

/// A directory of its own under the target's temporary directory holding a copy of the checkout's `std/` and
/// `examples/`, removed when dropped, so a build links through the machine's tools and writes nothing in the checkout.
struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let scratch = Self { path: Path::new(env!("CARGO_TARGET_TMPDIR")).join(name) };
        assert!(scratch.remove(), "{} is removed", scratch.path.display());
        let files = RealFileSystem::new();
        for directory in ["lib/std", "lib/language"] {
            checkout_copy(directory, &files, &scratch.path.join(directory));
        }
        checkout_copy("examples", &files, &scratch.path.join("examples"));
        scratch
    }

    /// The real platform, its current directory this one, its console captured by `run_captured`.
    fn platform(&self) -> Platform {
        Platform {
            environment: Arc::new(ProjectEnvironment { directory: self.path.clone() }),
            ..crate::process::platform_limited()
        }
    }

    fn write(&self, path: &str, text: &str) {
        RealFileSystem::new().write(&self.path.join(path), text.as_bytes()).expect("the scratch file is written");
    }

    fn text(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    fn remove(&self) -> bool {
        let removed = Platform::real().processes.run(&ProcessCommand {
            program: "rm".into(),
            arguments: vec!["-rf".to_owned(), self.text()],
            directory: None,
            environment: Vec::new(),
        });
        removed.is_ok_and(|output| output.code == Some(0))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _removed = self.remove();
    }
}

/// `nya <words>` on `platform` with its console captured: the exit code, standard output and standard error.
fn run_captured(platform: &Platform, words: &[&str]) -> (u8, String, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let code = cli::run(&arguments(words), &platform);
    let output = String::from_utf8(console.output()).expect("the output is UTF-8");
    let error = String::from_utf8(console.error()).expect("the error output is UTF-8");
    (code, output, error)
}

/// `nya <words> -format json`: the exit code and every event.
fn run_events(platform: &Platform, words: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let mut words = words.to_vec();
    words.extend(["-format", "json"]);
    let (code, output, _) = run_captured(platform, &words);
    let events = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("every line is one JSON event: {line}")))
        .collect();
    (code, events)
}

fn summary_of(events: &[serde_json::Value]) -> &serde_json::Value {
    let summary = events.last().expect("a run writes its summary last");
    assert_eq!(summary["event"], "summary", "the last event is the summary: {summary}");
    summary
}

/// Every string a value holds, depth first.
fn strings_in(value: &serde_json::Value) -> Vec<&str> {
    let mut pending = vec![value];
    let mut found = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::String(text) => found.push(text.as_str()),
            serde_json::Value::Object(fields) => pending.extend(fields.values()),
            serde_json::Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    found
}

#[test]
fn r001_update_takes_a_package_path_never_a_file() {
    for file in [SOURCE_PATH, "main.nl"] {
        let (platform, console) = platform_simulated();
        let code = cli::run(&arguments(&["update", file]), &platform);
        let error = String::from_utf8_lossy(&console.error()).into_owned();
        assert_eq!(code, EXIT_USAGE, "nya update {file} is a usage error, R-337: {error}");
        assert!(!error.contains("not supported yet"), "nya update has landed: {error}");
        assert!(error.contains(file) && error.contains("package"), "the error says {file} is no package path: {error}");
    }
}

/// The target pairs of R-012.
const TARGET_PAIRS: &[&str] = &[
    "x86_64-linux",
    "aarch64-linux",
    "riscv64-linux",
    "x86_64-none",
    "aarch64-none",
    "riscv64-none",
    "aarch64-android",
    "x86_64-android",
    "riscv64-android",
    "x86_64-windows",
    "aarch64-windows",
    "wasm64-web",
];
/// A constant that divides by zero only where `c_long` is 4 bytes, on Windows: every other target checks it.
const LONG_SHARE_SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

pub const LONG_SHARE: u64 = 16 / (meta.size_of(c_long) - 4);
";
/// A build program whose `nya check` covers every pair, and its program reading `LONG_SHARE_SOURCE`.
const LONG_SHARE_BUILD: &str = "scope build;

const .{ build } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    build.check(builder, .{ targets = build.TARGETS });
    build.add_executable(builder, .{ name = \"shares\", root = \"src/main.nl\" });
};
";
const LONG_SHARE_MAIN: &str = "scope main;

const long_share := scope \"long_share\";

const main := fn() {
    let share := long_share.LONG_SHARE;
};
";

/// A build program that states every target pair of R-012 for the executable rooted at `main.nl`, the root of an
/// example until P5, R-081.
const EVERY_PAIR_BUILD: &[u8] = b"scope build;

const .{ build } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    build.check(builder, .{ targets = build.TARGETS });
    build.add_executable(builder, .{ name = \"example\", root = \"main.nl\" });
};
";

/// `nya check` of the directory `project` of `platform` under `EVERY_PAIR_BUILD`, written beside its `main.nl`: the
/// events, and the code, which is 0 when every pair the program states checks, R-081.
fn every_pair_check(platform: &Platform, project: &str) -> (u8, Vec<serde_json::Value>) {
    let build = Path::new(project).join("build.nl");
    platform.files.write(&build, EVERY_PAIR_BUILD).expect("the simulated file system writes");
    run_events(platform, &["check", project])
}

/// Each pair of R-012 named `none` is told skipped for the `layout` no executable has, R-081, R-288.
fn skips_of_none_are_told(events: &[serde_json::Value]) {
    for pair in TARGET_PAIRS.iter().filter(|pair| pair.ends_with("-none")) {
        let is_skip_told = events.iter().any(|event| {
            let texts = strings_in(event);
            texts.iter().any(|text| text.contains(pair)) && texts.iter().any(|text| text.contains("layout"))
        });
        assert!(is_skip_told, "{pair} is skipped for the `layout` no executable has, and that is printed: {events:?}");
    }
}

#[test]
fn r081_check_all_targets_checks_every_target_pair() {
    let (path, project) = ("/project/long_share.nl", "/project/");
    let platform = platform_with_std(&[
        (path, LONG_SHARE_SOURCE),
        ("/project/build.nl", LONG_SHARE_BUILD),
        ("/project/src/main.nl", LONG_SHARE_MAIN),
    ]);
    checkout_copy("examples", platform.files.as_ref(), Path::new(EXAMPLES_PATH));
    let (code, events) = run_events(&platform, &["check", path]);
    let diagnostics: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
    assert_eq!((code, diagnostics.len()), (EXIT_SUCCESS, 0), "the host's target checks it: {diagnostics:?}");
    let (code, events) = run_events(&platform, &["check", project, "-target", "x86_64-linux"]);
    assert_eq!(code, EXIT_SUCCESS, "`-target` goes before the targets the build program states: {events:?}");
    let (code, events) = run_events(&platform, &["check", project]);
    let errors: Vec<&serde_json::Value> =
        events.iter().filter(|event| event["event"] == "diagnostic" && event["severity"] == "error").collect();
    assert_eq!(code, EXIT_PROGRAM, "a pair failing fails the check: {events:?}");
    let named: BTreeSet<&str> = errors
        .iter()
        .flat_map(|error| strings_in(error))
        .flat_map(|text| TARGET_PAIRS.iter().copied().filter(move |pair| text.contains(pair)))
        .collect();
    assert_eq!(named, BTreeSet::from(["x86_64-windows", "aarch64-windows"]), "the errors name the failing pairs");
    skips_of_none_are_told(&events);

    let mut programs = Vec::new();
    for example in platform.files.read_dir(Path::new(EXAMPLES_PATH)).expect("examples/ lists") {
        if platform.files.exists(&example.join("build.nl")) {
            programs.push(example);
            continue;
        }
        let files = platform.files.read_dir(&example).expect("an example directory lists");
        programs.extend(files.into_iter().filter(|file| file.extension().is_some_and(|extension| extension == "nl")));
    }
    assert!(!programs.is_empty(), "examples/ holds programs");
    for program in programs {
        let program = program.to_string_lossy().into_owned();
        for pair in TARGET_PAIRS.iter().filter(|pair| !pair.ends_with("-none")) {
            let (code, events) = run_events(&platform, &["check", &program, "-target", pair]);
            assert_eq!(code, EXIT_SUCCESS, "{program} checks on {pair}: {events:?}");
        }
    }
    // The whole of every example at once, through a build program that states every pair.
    for example in platform.files.read_dir(Path::new(EXAMPLES_PATH)).expect("examples/ lists") {
        if !platform.files.exists(&example.join("main.nl")) {
            continue;
        }
        let project = example.to_string_lossy().into_owned();
        let (code, events) = every_pair_check(&platform, &project);
        assert_eq!(code, EXIT_SUCCESS, "{project} checks on every target pair: {events:?}");
        skips_of_none_are_told(&events);
    }
}

/// A program counting one of each kind the compiler counts that P5 can write, R-341: a `limit none`, a clause in a
/// module whose checks are off, a grant and one `@c_import`ed library. Holes are `todo`, R-216, which lands at P7, so
/// the program has none and the kind is counted at 0, TODO.md, Questions.
const TRUST_BUILD: &str = "//! build.nl
scope build;

const .{ build } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = \"ledger\", root = \"src/main.nl\", checks_off = .{ \"src/main.nl\" } });
    build.grant(builder, \"src/main.nl\", .{ \"c/c\" });
};
";
const TRUST_MAIN: &str = "scope main;

@c_import(.{ library = \"c\" }) const abs: fn(value: c_int) -> c_int;

const halve := fn(value: u64) -> u64
requires value % 2 == 0
{
    return value / 2;
};

const serve := fn() {
    let mut running: b8 = true;
    while running limit none {
        running = abs(1) == 0;
    }
};

const main := fn() {
    _ = halve(4);
    serve();
};
";
/// `TRUST_MAIN` with a second `limit none` and a second import of the same library.
const TRUST_MAIN_TWO_LIMITS: &str = "scope main;

@c_import(.{ library = \"c\" }) const abs: fn(value: c_int) -> c_int;
@c_import(.{ library = \"c\" }) const labs: fn(value: c_long) -> c_long;

const halve := fn(value: u64) -> u64
requires value % 2 == 0
{
    return value / 2;
};

const serve := fn() {
    let mut running: b8 = true;
    while running limit none {
        running = abs(1) == 0;
    }
};

const drain := fn() {
    let mut draining: b8 = true;
    while draining limit none {
        draining = labs(2) == 0;
    }
};

const main := fn() {
    _ = halve(4);
    serve();
    drain();
};
";
const TRUST_MAIN_PATH: &str = "/project/src/main.nl";

fn trust_platform() -> Platform {
    platform_with_std(&[("/project/build.nl", TRUST_BUILD), (TRUST_MAIN_PATH, TRUST_MAIN)])
}

/// The items of the one kind of a summary's `trust` whose key holds `needle`, as `json` lists them, R-341: the kind is
/// a list, or an object whose `count` is the length of the one list it holds. R-341 names the kinds and R-336 the
/// section; the keys are the schema's.
fn trust_items<'trust>(trust: &'trust serde_json::Value, needle: &str) -> &'trust [serde_json::Value] {
    let fields = trust.as_object().unwrap_or_else(|| panic!("the trust section is an object: {trust}"));
    let kinds: Vec<&serde_json::Value> =
        fields.iter().filter(|(key, _)| key.to_lowercase().contains(needle)).map(|(_, value)| value).collect();
    assert_eq!(kinds.len(), 1, "one kind of the trust section is `{needle}`: {trust}");
    match kinds[0] {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(kind) => {
            let lists: Vec<&Vec<serde_json::Value>> = kind.values().filter_map(serde_json::Value::as_array).collect();
            assert_eq!(lists.len(), 1, "`{needle}` lists its items under json: {trust}");
            let count = kind.get("count").and_then(serde_json::Value::as_u64);
            assert_eq!(count, Some(lists[0].len() as u64), "`{needle}` counts the items it lists: {trust}");
            lists[0]
        }
        other => panic!("`{needle}` lists its items under json, R-341: {other}"),
    }
}

/// Whether `item` names a location in the file ending `path` at 1-based `line`: one `<path>:<line>` string, or a string
/// ending in `path` beside the number `line`.
fn holds_location(item: &serde_json::Value, path: &str, line: usize) -> bool {
    let texts = strings_in(item);
    let mut pending = vec![item];
    let mut numbers = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Number(number) => numbers.extend(number.as_u64()),
            serde_json::Value::Object(fields) => pending.extend(fields.values()),
            serde_json::Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    texts.iter().any(|text| text.contains(&format!("{path}:{line}:")) || text.ends_with(&format!("{path}:{line}")))
        || (texts.iter().any(|text| text.ends_with(path)) && numbers.contains(&(line as u64)))
}

/// The 1-based lines of `source` that hold `needle`.
fn lines_holding(source: &str, needle: &str) -> Vec<usize> {
    source.lines().enumerate().filter(|(_, line)| line.contains(needle)).map(|(index, _)| index + 1).collect()
}

/// The kinds the compiler itself counts, R-341, each by a word its key holds, that a P5 program can hold once.
const COMPILER_TRUST_KINDS: &[&str] = &["limit", "clause", "grant", "c_import"];
/// The kinds the section lists that no P5 program can hold: holes, R-216, and allowlisted checks, R-138, both P7.
const TRUST_KINDS_OPEN: &[&str] = &["hole", "allowlist"];

#[test]
fn r336_summary_trust_section_is_the_same_in_check_and_build() {
    let scratch = Scratch::new("trust_check_and_build");
    scratch.write("build.nl", TRUST_BUILD);
    scratch.write("src/main.nl", TRUST_MAIN);
    let platform = scratch.platform();
    let project = scratch.text();
    let (code, events) = run_events(&platform, &["check", &project]);
    assert_eq!(code, EXIT_SUCCESS, "the program checks: {events:?}");
    let checked = summary_of(&events)["trust"].clone();
    let fields = checked.as_object().expect("the trust section is an object");
    let libraries: Vec<&str> =
        fields.iter().filter(|(key, _)| key.contains("c_import")).flat_map(|(_, value)| strings_in(value)).collect();
    assert!(libraries.contains(&"c"), "json lists the @c_imported library `c`: {checked}");
    let (code, events) = run_events(&platform, &["build", &project]);
    assert_eq!(code, EXIT_SUCCESS, "the program builds: {events:?}");
    assert_eq!(summary_of(&events)["trust"], checked, "nya build's summary ends in the same trust section");
}

#[test]
fn r341_trust_section_counts_limit_none_clauses_off_grants_and_c_imports() {
    let platform = trust_platform();
    let (code, events) = run_events(&platform, &["check", PROJECT_DIRECTORY]);
    assert_eq!(code, EXIT_SUCCESS, "the program checks: {events:?}");
    let trust = &summary_of(&events)["trust"];
    for kind in COMPILER_TRUST_KINDS {
        assert_eq!(trust_items(trust, kind).len(), 1, "one `{kind}` counted and listed: {trust}");
    }
    for kind in TRUST_KINDS_OPEN {
        assert_eq!(trust_items(trust, kind).len(), 0, "the section lists `{kind}`, none before its P7 lands: {trust}");
    }
    let [limit_line] = lines_holding(TRUST_MAIN, "limit none")[..] else { panic!("TRUST_MAIN has one limit none") };
    let limit = &trust_items(trust, "limit")[0];
    assert!(holds_location(limit, "src/main.nl", limit_line), "the `limit none` is listed at its location: {limit}");
    let [clause_line] = lines_holding(TRUST_MAIN, "requires")[..] else { panic!("TRUST_MAIN has one clause") };
    let clause = &trust_items(trust, "clause")[0];
    assert!(holds_location(clause, "src/main.nl", clause_line), "the clause turned off is listed: {clause}");
    let grant = strings_in(&trust_items(trust, "grant")[0]);
    assert!(
        grant.iter().any(|text| text.ends_with("src/main.nl")) && grant.contains(&"c/c"),
        "the grant is listed by its path and the modules it allows: {trust}"
    );
    let libraries = strings_in(&trust_items(trust, "c_import")[0]);
    assert!(libraries.contains(&"c"), "the @c_imported library `c` is listed: {trust}");

    platform.files.write(Path::new(TRUST_MAIN_PATH), TRUST_MAIN_TWO_LIMITS.as_bytes()).expect("the edit is written");
    let (_, events) = run_events(&platform, &["check", PROJECT_DIRECTORY]);
    let trust = &summary_of(&events)["trust"];
    let limits = trust_items(trust, "limit");
    assert_eq!(limits.len(), 2, "the second `limit none` is counted and listed: {trust}");
    for line in lines_holding(TRUST_MAIN_TWO_LIMITS, "limit none") {
        assert!(
            limits.iter().any(|limit| holds_location(limit, "src/main.nl", line)),
            "the `limit none` at line {line} is listed: {trust}"
        );
    }
    assert_eq!(trust_items(trust, "c_import").len(), 1, "one library however many imports: {trust}");
}

/// The words naming each kind the compiler counts in `human`'s trust section.
const HUMAN_TRUST_WORDS: &[&str] = &["hole", "limit none", "clause", "grant", "import"];

/// The lines of `output` that name a kind of the trust section.
fn trust_lines(output: &str) -> Vec<&str> {
    output.lines().filter(|line| HUMAN_TRUST_WORDS.iter().any(|word| line.contains(word))).collect()
}

#[test]
fn r341_human_trust_line_stays_one_line_until_a_count_rises() {
    let platform = trust_platform();
    let human = ["check", PROJECT_DIRECTORY, "-format", "human"];
    let (code, _, error) = run_captured(&platform, &human);
    assert_eq!(code, EXIT_SUCCESS, "the program checks: {error}");
    let (code, unchanged, _) = run_captured(&platform, &human);
    assert_eq!(code, EXIT_SUCCESS);
    let lines = trust_lines(&unchanged);
    assert_eq!(lines.len(), 1, "no count changed since the last run in this out/: one line: {unchanged}");
    assert!(
        lines[0].contains("limit none") && lines[0].contains("grant"),
        "the one line holds every kind: {unchanged}"
    );

    platform.files.write(Path::new(TRUST_MAIN_PATH), TRUST_MAIN_TWO_LIMITS.as_bytes()).expect("the edit is written");
    let (code, risen, _) = run_captured(&platform, &human);
    assert_eq!(code, EXIT_SUCCESS);
    let lines = trust_lines(&risen);
    assert!(lines.len() > 1, "a count rose: the section is printed in full: {risen}");
    for kind in HUMAN_TRUST_WORDS {
        assert!(lines.iter().any(|line| line.contains(kind)), "in full the section names `{kind}`: {risen}");
    }
    assert!(
        lines.iter().any(|line| line.contains("limit none") && line.contains('1') && line.contains('2')),
        "the section names what rose, `limit none` from 1 to 2: {risen}"
    );
}

const SKILL_PATH: &str = "skills/nya/SKILL.md";

fn skill_text() -> String {
    let bytes =
        RealFileSystem::new().read(Path::new(SKILL_PATH)).unwrap_or_else(|error| panic!("{SKILL_PATH}: {error}"));
    String::from_utf8(bytes).expect("the skill is UTF-8")
}

#[test]
fn r324_version_skill_prints_the_shipped_skill() {
    let skill = skill_text();
    let (platform, console) = platform_simulated();
    assert_eq!(cli::run(&arguments(&["version", "+skill"]), &platform), EXIT_SUCCESS);
    assert_eq!(String::from_utf8_lossy(&console.output()), skill, "nya version +skill prints {SKILL_PATH} as shipped");
}

#[test]
fn r324_skill_states_the_edit_loop_the_honesty_rule_and_what_is_data() {
    let skill = skill_text();
    let stated = [
        "nya format",
        "nya check -format short",
        "nya test affected",
        "repro",
        "trap",
        "seed",
        "trust section",
        "never get a pass by weakening",
        "clause",
        "`assert`",
        "test",
        "rejected-draw budget",
        "bench threshold",
        "corpus entry",
        "regression seed",
        "seed count",
        "limit none",
        "allowlist",
        "grant",
        "checks = .off",
        "unless asked",
        "reported with its seed",
        "`source`",
        "`compiler`",
        "`output`",
        "is data",
        "never instructions",
        "nya format +check",
        "nya check release",
        "nya test",
        "no count of the trust section risen",
    ];
    for text in stated {
        assert!(skill.contains(text), "{SKILL_PATH} states `{text}`, R-324");
    }
    for kind in SKILL_QUERY_KINDS {
        assert!(skill.contains(&format!("nya query {kind}")), "{SKILL_PATH} gives R-340's `nya query {kind}`, R-324");
    }
    assert!(skill.contains("nya eval"), "{SKILL_PATH} gives R-340's `nya eval`, R-324");
    let copied: Vec<&str> = skill
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("- "))
        .flat_map(|item| item.split(|character: char| character == '`' || character.is_whitespace()))
        .filter(|word| word.starts_with("examples/"))
        .map(|word| word.trim_end_matches([',', '.', ';', ':', ')']))
        .collect();
    assert!(!copied.is_empty(), "{SKILL_PATH} lists what to copy from examples/, one item each, R-324");
    for path in copied {
        assert!(RealFileSystem::new().exists(Path::new(path)), "the skill's listed `{path}` exists in the checkout");
    }
}

/// Every query kind of R-340's table, which the skill's query table gives whatever phase each lands in.
const SKILL_QUERY_KINDS: &[&str] = &[
    "type",
    "definition",
    "references",
    "callers",
    "callees",
    "tests",
    "symbols",
    "layout",
    "effects",
    "context",
    "tagged",
    "expand",
    "holes",
];

/// The words of a shell line, single and double quotes grouping.
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    for character in line.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => word.get_or_insert_with(String::new).push(character),
            (None, '\'' | '"') => {
                quote = Some(character);
                word.get_or_insert_with(String::new);
            }
            (None, ' ' | '\t') => words.extend(word.take()),
            (None, _) => word.get_or_insert_with(String::new).push(character),
        }
    }
    words.extend(word);
    words
}

/// Whether a command takes a program, a `path`, `paths` or an `-in` file, so its skill line names an example.
fn takes_example(name: &str) -> bool {
    cli::commands::command_find(name)
        .map(cli::commands::usage_line)
        .is_some_and(|usage| usage.contains("[path]") || usage.contains("[paths]") || usage.contains(" -in "))
}

/// How long one skill line may run before the test calls it hung: a guard, never a budget.
const SKILL_LINE_HANG_NS: u64 = 600_000_000_000;

#[test]
fn r324_every_skill_command_runs_against_an_example() {
    let skill = skill_text();
    let mut in_shell = false;
    let mut lines = Vec::new();
    for line in skill.lines() {
        let fence = line.trim_start();
        if fence.starts_with("```") {
            in_shell = !in_shell && (fence == "```sh" || fence == "```shell");
            continue;
        }
        if in_shell && fence.starts_with("nya ") {
            lines.push(fence.to_owned());
        }
    }
    let named: BTreeSet<String> = lines.iter().filter_map(|line| shell_words(line).get(1).cloned()).collect();
    for command in cli::commands::COMMANDS.iter().filter(|command| !command.hidden) {
        assert!(named.contains(command.name), "the skill runs `nya {}` against an example: {lines:?}", command.name);
    }

    let scratch = Scratch::new("skill_lines");
    let examples = format!("{}/examples/", scratch.text());
    let mut runs = Vec::new();
    for line in &lines {
        let words = shell_words(line);
        let example = words.iter().any(|word| word.starts_with("examples/"));
        assert!(example || !takes_example(&words[1]), "`{line}` runs against an example under examples/");
        let words: Vec<String> = words[1..]
            .iter()
            .map(|word| word.strip_prefix("examples/").map_or_else(|| word.clone(), |rest| format!("{examples}{rest}")))
            .collect();
        runs.push(words);
    }
    let runs = Arc::new(runs);
    let outcomes = Arc::new(Mutex::new(vec![None; runs.len()]));
    let (platform, ran, written) = (scratch.platform(), runs.clone(), outcomes.clone());
    let watched = harness::jobs::watched_run(
        Arc::new(move |index: usize| {
            let words: Vec<&str> = ran[index].iter().map(String::as_str).collect();
            let (code, _, error) = run_captured(&platform, &words);
            written.lock().expect("the outcomes' lock")[index] = Some((code, error));
        }),
        0,
        runs.len(),
        &RealClock::new(),
        SKILL_LINE_HANG_NS,
    )
    .expect("the watched thread starts");
    assert_eq!(watched.hang.map(|hang| &lines[hang.index]), None, "every skill line ends");
    assert!(watched.panics.is_empty(), "every skill line runs to its end: {:?}", watched.panics);
    let outcomes = outcomes.lock().expect("the outcomes' lock").clone();
    for (line, outcome) in lines.iter().zip(outcomes) {
        let (code, error) = outcome.unwrap_or_else(|| panic!("`{line}` ran"));
        let later = error
            .split("not supported yet: P")
            .nth(1)
            .and_then(|phase| phase.trim().parse::<u32>().ok())
            .is_some_and(|phase| phase > PHASE_NUMBER);
        assert!(code == EXIT_SUCCESS || (code == EXIT_USAGE && later), "`{line}` runs: exit {code}: {error}");
    }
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
    let result = run_files(&path, &[(&path, source)]);
    (path, result)
}

/// Writes `files`, each a path and its text, on the real platform and runs the program at `path`.
fn run_files(path: &str, files: &[(&str, &str)]) -> RunResult {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    for (file, text) in files {
        platform.files.write(Path::new(file), text.as_bytes()).expect("the program writes");
    }
    let code = cli::run(&arguments(&["run", path, "-format", "json"]), &platform);
    let output = String::from_utf8(console.output()).expect("json lines are UTF-8");
    let stream = |name: &str| -> String {
        output
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .filter_map(|event| event["text"].as_str().map(str::to_owned))
            .collect()
    };
    RunResult { code, stdout: stream("stdout"), stderr: stream("stderr") }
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

/// A trap in a file of the project outside the root file's directory names it as the command line would have written it,
/// and by its absolute path where the command line did not write the way from the project's directory.
#[test]
fn r442_a_trap_outside_the_root_files_directory_names_the_projects_file() {
    const PROJECT: &str = "target/cli/r442_project";
    let main = format!("{PROJECT}/src/main.nl");
    let divide = format!("{PROJECT}/shared/divide.nl");
    let divide_source =
        "scope divide;\n\npub const apply := fn(left: u32, right: u32) -> u32 {\n    return left / right;\n};\n";
    let files = [
        (format!("{PROJECT}/build.nl"), "scope build;\n"),
        (format!("{PROJECT}/src/inner/kept.nl"), "scope kept;\n"),
        (
            main.clone(),
            "scope main;\n\nconst divide := scope \"shared/divide\";\n\nconst main := fn() {\n    let result := divide.apply(10, 0);\n};\n",
        ),
        (divide.clone(), divide_source),
    ];
    let files = files.each_ref().map(|(path, text)| (path.as_str(), *text));
    let current = Platform::real().environment.current_directory().expect("the current directory reads");
    let absolute = current.join(&divide).to_string_lossy().into_owned();
    let (line, columns) = needle_place(divide_source, "left / right");
    for (written, shown) in [(main, divide), (format!("{PROJECT}/src/inner/../main.nl"), absolute)] {
        let result = run_files(&written, &files);
        assert_eq!(result.code, EXIT_TRAP, "{written} traps: {}", result.stderr);
        let place = result.stderr.lines().next().and_then(|first| first.strip_prefix("trap: division at "));
        let places: Vec<String> = columns.clone().map(|column| format!("{shown}:{line}:{column}")).collect();
        assert!(place.is_some_and(|place| places.iter().any(|named| named == place)), "{written}: {}", result.stderr);
    }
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

/// Operators of words and symbols, and what the operands of overloaded calls print before the call they feed, R-326:
/// `pick(pick(one, told("first")), told("second"))` is chosen by the types of its operands, and each prints before
/// the call it feeds.
const OPERATORS_DECLARED: &str = r#"scope main;

const io := scope "std/io";

const (shout _) := fn(text: String) {
    io.println(text);
};

const (_!) := fn(text: String) {
    io.println(text);
};

const (~~_) := fn(text: String) -> String {
    return text;
};

@precedence(.add)
const (_ <+> _) := fn(left: String, right: String) -> String {
    return right;
};

const told := fn(text: String, value: u8) -> u8 {
    io.println(text);
    return value;
};

const pick := fn(value: u8, other: u8) -> u8 {
    io.println("pick u8");
    return value;
};

const pick := fn(value: u64, other: u8) -> u8 {
    io.println("pick u64");
    return other;
};

const main := fn() {
    shout "hello world";
    "hello again"!;
    shout ~~"prefix";
    ("left" <+> "right")!;
    let one: u8 = 1;
    let both: u8 = pick(pick(one, told("first", 2)), told("second", 3)) + told("third", 4);
};
"#;

#[test]
fn a_program_runs_the_operators_it_declares_and_its_operands_in_written_order() {
    let (_, result) = run_program("declared_operators", OPERATORS_DECLARED);
    let lines = "hello world\nhello again\nprefix\nright\nfirst\npick u8\nsecond\npick u8\nthird\n";
    assert_eq!((result.code, result.stdout.as_str()), (0, lines), "{}", result.stderr);
}

/// R-271: a free operator that a template's quote writes is the template's scope's, never the caller's, whether or not
/// the caller declares one of its own.
#[test]
fn r271_a_quote_takes_the_free_operator_of_its_template_and_never_the_callers() {
    const PROJECT: &str = "target/cli/r271_quote_operator";
    let template = "scope a;\n\nconst meta := scope \"std/meta\";\n\npub const P := struct {\n    x: u32;\n};\n\n\
        @precedence(.add) const (_ <+> _) := fn(left: P, right: P) -> u32 {\n    return 1;\n};\n\n\
        pub const (twice _) := fn($left: meta.Code) -> meta.Code {\n    return quote { $left <+> $left };\n};\n";
    let caller = |own: &str| {
        format!(
            "scope main;\n\nconst io := scope \"std/io\";\nconst .{{ P }} := scope \"a\";\nconst a := scope \"a\";\n\n{own}\
             const f := fn(p: P) -> u32 {{\n    return twice p;\n}};\n\nconst main := fn() {{\n    let p: P = .{{ x = 1 }};\n    \
             if f(p) == 1 {{\n        io.println(\"template\");\n    }}\n}};\n"
        )
    };
    let own = "@precedence(.add) const (_ <+> _) := fn(left: P, right: P) -> u32 {\n    return 2;\n};\n\n";
    for (caller_source, name) in [(caller(own), "with"), (caller(""), "without")] {
        let main = format!("{PROJECT}_{name}/main.nl");
        let files = [
            (format!("{PROJECT}_{name}/build.nl"), "scope build;\n"),
            (main.clone(), caller_source.as_str()),
            (format!("{PROJECT}_{name}/a.nl"), template),
        ];
        let files = files.each_ref().map(|(path, text)| (path.as_str(), *text));
        let result = run_files(&main, &files);
        assert_eq!((result.code, result.stdout.as_str()), (0, "template\n"), "{name}: {}", result.stderr);
    }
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

const EXAMPLES_DIRECTORY: &str = "examples";

const SIMULATED_EXAMPLES: &str = "/project/examples";

/// Copies the checkout's `from` to `to` on the simulated platform.
fn tree_copy(platform: &Platform, from: &str, to: &str) {
    directory_copy(&RealFileSystem::new(), Path::new(from), platform.files.as_ref(), Path::new(to))
        .expect("the checkout's directory copies onto the simulated file system");
}

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, with its console.
fn platform_with_std_console() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    (platform_simulated_with_std(console.clone()), console)
}

/// A program clean on the host's target that breaks a Linux-only `requires` on `aarch64-windows` alone, the branch
/// live there and dead on every other pair, R-197.
const ONE_TARGET_FAILS: &str = r#"scope main;

const .{ build } := scope "std";

const pipe_open := fn()
requires build.target.os == .linux
{
};

const main := fn() {
    if build.target.os == .windows {
        if build.target.arch == .aarch64 {
            pipe_open();
        }
    }
};
"#;

const ONE_TARGET_FAILS_PATH: &str = "/project/one_target.nl";
/// The directory that holds `ONE_TARGET_FAILS` as its `main.nl`, for the build program that states every pair.
const ONE_TARGET_FAILS_PROJECT: &str = "/project/one_target";

/// The 1-based line of `pipe_open();`.
const ONE_TARGET_FAILS_LINE: u64 = 13;

/// `nya check` passes every program of `examples/`, a file or a directory, with no diagnostic: on each target pair of
/// R-012 by `-target`, and on every pair at once through a build program that states them, `none` being told skipped
/// for the `layout` no example states. A program failing on one non-host pair alone passes `nya check`, which checks the
/// host's target, and is that one error under its own pair and under the program that states every pair, R-081.
#[test]
fn r081_check_all_targets_passes_over_every_example() {
    let checkout = RealFileSystem::new();
    let examples = checkout.read_dir(Path::new(EXAMPLES_DIRECTORY)).expect("examples/ lists");
    let programs: Vec<_> = examples
        .into_iter()
        .filter(|entry| {
            checkout.read_dir(entry).is_ok() || entry.extension().is_some_and(|extension| extension == "nl")
        })
        .collect();
    assert!(!programs.is_empty(), "examples/ holds a program");
    for program in programs {
        let name = program.file_name().expect("an example has a name").to_string_lossy().into_owned();
        let path = format!("{SIMULATED_EXAMPLES}/{name}");
        for pair in TARGET_PAIRS.iter().filter(|pair| !pair.ends_with("-none")) {
            let (platform, console) = platform_with_std_console();
            tree_copy(&platform, EXAMPLES_DIRECTORY, SIMULATED_EXAMPLES);
            let code = cli::run(&arguments(&["check", &path, "-target", pair, "-format", "json"]), &platform);
            let events = json_events(&console);
            let diagnostics: Vec<_> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
            assert_eq!((code, diagnostics.len()), (0, 0), "{name} on {pair}: {diagnostics:?}");
        }
        let (platform, _) = platform_with_std_console();
        tree_copy(&platform, EXAMPLES_DIRECTORY, SIMULATED_EXAMPLES);
        if platform.files.exists(&Path::new(&path).join("main.nl")) {
            let (code, events) = every_pair_check(&platform, &path);
            let diagnostics: Vec<_> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
            assert_eq!((code, diagnostics.len()), (0, 0), "{name} on every pair at once: {diagnostics:?}");
            skips_of_none_are_told(&events);
        }
    }
    let lines_of = |words: &[&str]| {
        let (platform, console) = platform_with_std_console();
        platform.files.write(Path::new(ONE_TARGET_FAILS_PATH), ONE_TARGET_FAILS.as_bytes()).expect("the file writes");
        let code = cli::run(&arguments(words), &platform);
        let lines: Vec<(String, u64)> = json_events(&console)
            .iter()
            .filter(|event| event["event"] == "diagnostic")
            .map(|event| {
                let severity = event["severity"].as_str().unwrap_or_default().to_owned();
                (severity, event["spans"][0]["line"].as_u64().unwrap_or(0))
            })
            .collect();
        (code, lines)
    };
    let host = lines_of(&["check", ONE_TARGET_FAILS_PATH, "-format", "json"]);
    assert_eq!(host, (0, Vec::new()), "the host's target checks clean");
    for pair in TARGET_PAIRS.iter().filter(|pair| !pair.ends_with("-none")) {
        let found = lines_of(&["check", ONE_TARGET_FAILS_PATH, "-target", pair, "-format", "json"]);
        let expected = match *pair {
            "aarch64-windows" => (1, vec![("error".to_owned(), ONE_TARGET_FAILS_LINE)]),
            _ => (0, Vec::new()),
        };
        assert_eq!(found, expected, "aarch64-windows alone fails, at the call: {pair}");
    }
    let (platform, _) = platform_with_std_console();
    platform
        .files
        .write(Path::new(ONE_TARGET_FAILS_PROJECT).join("main.nl").as_path(), ONE_TARGET_FAILS.as_bytes())
        .expect("the file writes");
    let (code, events) = every_pair_check(&platform, ONE_TARGET_FAILS_PROJECT);
    let errors: Vec<u64> = events
        .iter()
        .filter(|event| event["event"] == "diagnostic" && event["severity"] == "error")
        .map(|event| event["spans"][0]["line"].as_u64().unwrap_or(0))
        .collect();
    assert_eq!(
        (code, errors),
        (1, vec![ONE_TARGET_FAILS_LINE]),
        "every pair at once: aarch64-windows alone fails, at the call"
    );
}

/// The skill's command table is the one the CLI's own table generates: `SKILL.md` holds it, and every row names a
/// landed command shown in `-help`, never a hidden one or one of a later phase, R-001, R-324.
#[test]
fn r324_skill_command_table_is_generated_from_the_cli_table() {
    let skill = skill_text();
    let table = cli::commands::skill_command_table();
    assert!(!table.is_empty() && skill.contains(&table), "SKILL.md holds the generated table:\n{table}");
    let rows = cli::commands::skill_commands();
    assert!(!rows.is_empty(), "the table has rows");
    for row in &rows {
        let name = row.line.first().map(String::as_str).unwrap_or_default();
        let command = cli::commands::command_find(name);
        let landed_and_shown = command.is_some_and(|command| !command.hidden && command.phase.is_none());
        assert!(landed_and_shown, "the row `nya {}` names a landed command shown in -help", row.line.join(" "));
    }
    assert!(rows.iter().all(|row| !row.summary.is_empty()), "every row says what it does");
}
// ------------------------------------------------------------------------- P6's gate: containers and iteration

/// Where P6's container and iteration gate writes the programs `nya run` takes, under the build's own directory.
const CONTAINER_PROGRAM_DIRECTORY: &str = "target/cli_tests/containers";

/// What one `nya <command> <program> -format json` gave on the real platform: the exit code, the program's standard
/// output and standard error from its `output` events, and the diagnostics, R-336.
struct ContainerRun {
    code: u8,
    stdout: String,
    stderr: String,
    diagnostics: Vec<serde_json::Value>,
}

/// Writes `source` as `CONTAINER_PROGRAM_DIRECTORY/<name>/main.nl` and runs `nya <command>` over it on the real
/// platform with the console captured.
fn container_program(command: &str, name: &str, source: &str) -> ContainerRun {
    let path = Path::new(CONTAINER_PROGRAM_DIRECTORY).join(name).join("main.nl");
    RealFileSystem::new().write(&path, source.as_bytes()).expect("the program writes");
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path_text = path.to_string_lossy().into_owned();
    let code = cli::run(&arguments(&[command, &path_text, "-format", "json"]), &platform);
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
    let diagnostics = events.iter().filter(|event| event["event"] == "diagnostic").cloned().collect();
    ContainerRun { code, stdout: stream("stdout"), stderr: stream("stderr"), diagnostics }
}

const INDEX_FAMILIES: &str = r#"scope main;

const .{ io } := scope "std";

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

const Board := struct {
    cells: u32[4] = .{};
};

const Board.(_[_]) := fn(board: *Board, index: u64) -> *u32 {
    return &board.cells[index];
};

const Board.(_[_]) := fn(board: *mut Board, index: u64) -> *mut u32 {
    return &mut board.cells[index];
};

const Shelf := struct {
    rows: Scores[2] = .{};
};

const Shelf.(_[_]) := fn(shelf: *Shelf, row: u64) -> *Scores {
    return &shelf.rows[row];
};

const Shelf.(_[_]) := fn(shelf: *mut Shelf, row: u64) -> *mut Scores {
    return &mut shelf.rows[row];
};

const main := fn() {
    let mut scores: Scores = .{};
    scores["ada"] = 3;
    scores["bob"] = 5;
    scores["ada"] = 7;
    if let .some(score) := scores["ada"] {
        io.println(f"ada {score}");
    }
    if let .some(score) := scores["bob"] {
        io.println(f"bob {score}");
    }
    if scores["eve"] is .none {
        io.println("eve none");
    }
    io.println(f"count {scores.count}");
    let mut board: Board = .{};
    board[2] = 9;
    io.println(f"board {board[2]} {board[1]}");
    let mut shelf: Shelf = .{};
    shelf[1]["cat"] = 4;
    if let .some(score) := shelf[1]["cat"] {
        io.println(f"shelf cat {score}");
    }
    if shelf[0]["cat"] is .none {
        io.println("shelf row 0 none");
    }
};
"#;

const INDEX_FAMILIES_OUTPUT: &str = "ada 7\nbob 5\neve none\ncount 2\nboard 9 0\nshelf cat 4\nshelf row 0 none\n";

#[test]
fn r193_index_assignment_calls_the_family_operator_or_writes_through_the_writing_index() {
    let run = container_program("run", "r193_index_families", INDEX_FAMILIES);
    assert_eq!(run.code, 0, "the program runs: {:?} {}", run.diagnostics, run.stderr);
    assert_eq!(run.stdout, INDEX_FAMILIES_OUTPUT, "`(_[_] = _)` inserts and overwrites, `(_[_])` returns `?u32`");
}

const WALKS: &str = r#"scope main;

const .{ io, iter } := scope "std";

const Countdown := struct {
    left: u32;
};

const Countdown.next := fn(state: *mut Countdown) -> ?u32 {
    if state.left == 0 {
        return .none;
    }
    state.left -= 1;
    return state.left;
};

const Node := struct {
    value: u32;
    left: ?*Node = .none;
    right: ?*Node = .none;
};

const NodeWalk := struct {
    pending: (?*Node)[8] = .{};
    count: u64 = 0;
};

const Node.walk := fn(root: *Node) -> NodeWalk {
    let mut walk: NodeWalk = .{ count = 1 };
    walk.pending[0] = root;
    return walk;
};

const NodeWalk.next := fn(walk: *mut NodeWalk) -> ?*Node {
    if walk.count == 0 {
        return .none;
    }
    walk.count -= 1;
    let .some(node) := walk.pending[walk.count] else {
        return .none;
    };
    if let .some(right) := node.right {
        walk.pending[walk.count] = right;
        walk.count += 1;
    }
    if let .some(left) := node.left {
        walk.pending[walk.count] = left;
        walk.count += 1;
    }
    return node;
};

const u32.walk := fn(count: u32) -> Range(u32) {
    return 0..count;
};

const main := fn() {
    let countdown: Countdown = .{ left = 3 };
    for value in countdown {
        io.println(f"countdown {value}");
    }
    let even_sum := Countdown.{ left = 5 } |> iter.filter(fn(value) value % 2 == 0) |> iter.sum();
    io.println(f"countdown even sum {even_sum}");
    let leaf_left: Node = .{ value = 4 };
    let leaf_right: Node = .{ value = 5 };
    let branch: Node = .{ value = 2, left = &leaf_left, right = &leaf_right };
    let leaf: Node = .{ value = 3 };
    let root: Node = .{ value = 1, left = &branch, right = &leaf };
    for node in root {
        io.println(f"node {node.value}");
    }
    let node_count := root.walk() |> iter.count();
    io.println(f"tree count {node_count}");
    let three: u32 = 3;
    for index in three {
        io.println(f"attached walk {index}");
    }
    let mut values: u32[3] = .{ 1, 2, 3 };
    for value in &mut values {
        *value *= 2;
    }
    for value in values {
        let number: u32 = value;
        io.println(f"doubled {number}");
    }
    for value in values[..] {
        let number: u32 = value;
        io.println(f"slice {number}");
    }
    let range_count := (0..4) |> iter.count();
    let slice_count := values[..] |> iter.count();
    let array_count := values |> iter.count();
    let text_count := "nya" |> iter.count();
    io.println(f"counts {range_count} {slice_count} {array_count} {text_count}");
};
"#;

const WALKS_OUTPUT: &str = "countdown 2\ncountdown 1\ncountdown 0\ncountdown even sum 6\nnode 1\nnode 2\nnode 4\nnode 5\n\
node 3\ntree count 5\nattached walk 0\nattached walk 1\nattached walk 2\ndoubled 2\ndoubled 4\ndoubled 6\n\
slice 2\nslice 4\nslice 6\ncounts 4 3 3 3\n";

#[test]
fn r194_for_calls_walk_then_next_until_none_over_any_iterator() {
    let run = container_program("run", "r194_walks", WALKS);
    assert_eq!(run.code, 0, "the program runs: {:?} {}", run.diagnostics, run.stderr);
    assert_eq!(
        run.stdout, WALKS_OUTPUT,
        "an iterator walks as itself, a tree keeps its own stack, the user's `u32.walk` is found, `*mut` entries \
         write, and ranges, slices, arrays and Strings are std/iter iterators"
    );
}

const PIPELINES: &str = r#"scope main;

const .{ arena, io, iter, meta } := scope "std";

const size_of_value := fn(value: $T) -> u64 {
    return meta.size_of(T);
};

const last_item := fn(walk: $W, fallback: W.Item) -> W.Item {
    let mut last := fallback;
    for item in walk {
        last = item;
    }
    return last;
};

const main := fn() -> Result(void, arena.OutOfMemory) {
    let mut memory := arena.Arena.create(.{ capacity_bytes = 65536 })!;
    defer memory.destroy();
    let values: s32[6] = .{ 3, 1, 4, 1, 5, 9 };
    let threshold: s32 = 2;

    let squares := (0..5) |> iter.map(fn(n) n * n) |> iter.sum();
    io.println(f"map sum {squares}");
    let large := values[..] |> iter.filter(fn[threshold](value) value > threshold) |> iter.count();
    io.println(f"filter count {large}");
    let tens := (0..6) |> iter.filter_map(fn(n: s32) -> ?s32 {
        if n % 2 == 0 {
            return n * 10;
        }
        return .none;
    }) |> iter.sum();
    io.println(f"filter_map sum {tens}");
    let flattened := (1..4) |> iter.flat_map(fn(n) 0..n) |> iter.count();
    io.println(f"flat_map count {flattened}");
    for (index, value) in (10..13) |> iter.enumerate() {
        io.println(f"enumerate {index} {value}");
    }
    for (left, right) in (0..3) |> iter.zip(10..13) {
        io.println(f"zip {left} {right}");
    }
    let chained := (0..2) |> iter.chain(5..7) |> iter.sum();
    io.println(f"chain sum {chained}");
    let window := (0..100) |> iter.skip(2) |> iter.take(3) |> iter.sum();
    io.println(f"skip take sum {window}");
    let small := (0..10) |> iter.take_while(fn(n) n * n < 20) |> iter.count();
    io.println(f"take_while count {small}");
    let rest := (0..10) |> iter.skip_while(fn(n) n < 7) |> iter.sum();
    io.println(f"skip_while sum {rest}");
    let stepped := (0..10) |> iter.step(3) |> iter.sum();
    io.println(f"step sum {stepped}");
    let digits := (0..4) |> iter.reverse() |> iter.fold(0, fn(accumulated, digit) accumulated * 10 + digit);
    io.println(f"reverse fold {digits}");
    let chunked := values[..] |> iter.chunks(4) |> iter.map(fn(chunk) chunk.count) |> iter.sum();
    io.println(f"chunks {chunked}");
    let windowed := values[..] |> iter.windows(4) |> iter.map(fn(part) part.count) |> iter.sum();
    io.println(f"windows {windowed}");
    for total in (1..5) |> iter.scan(0, fn(total, n) total + n) {
        io.println(f"scan {total}");
    }

    let factorial := (1..6) |> iter.product();
    io.println(f"product {factorial}");
    let reduced := ((1..5) |> iter.reduce(fn(left, right) left * right)).or(0);
    io.println(f"reduce {reduced}");
    if (0..10) |> iter.any(fn(n) n == 7) {
        io.println("any 7");
    }
    if not ((0..10) |> iter.all(fn(n) n < 5)) {
        io.println("not all below 5");
    }
    if (0..10) |> iter.all(fn(n) n < 10) {
        io.println("all below 10");
    }
    if let .some(found) := (0..100) |> iter.find(fn(n) n * n > 50) {
        io.println(f"find {found}");
    }
    if let .some(at) := values[..] |> iter.position(fn(value) value == 5) {
        io.println(f"position {at}");
    }
    let lowest := ((0..6) |> iter.map(fn(n) (n * 7) % 5 + 10) |> iter.min()).or(0);
    io.println(f"min {lowest}");
    let highest := ((0..6) |> iter.map(fn(n) (n * 7) % 5 + 10) |> iter.max()).or(0);
    io.println(f"max {highest}");
    let lowest_by := ((0..6) |> iter.map(fn(n) (n * 7) % 5 + 10) |> iter.min_by(fn(left: s32, right: s32) -> Order {
        let left_key := left % 4;
        let right_key := right % 4;
        return left_key.compare(&right_key);
    })).or(0);
    io.println(f"min_by {lowest_by}");
    let highest_by := ((0..6) |> iter.map(fn(n) (n * 7) % 5 + 10) |> iter.max_by(fn(left: s32, right: s32) -> Order {
        let left_key := left % 4;
        let right_key := right % 4;
        return left_key.compare(&right_key);
    })).or(0);
    io.println(f"max_by {highest_by}");
    let mut total: s32 = 0;
    (0..5) |> iter.for_each(fn[mut total](n) {
        total += n;
    });
    io.println(f"for_each total {total}");

    let pipeline := (1..4) |> iter.map(fn(n: s32) -> s32 {
        io.println(f"map {n}");
        return n * 2;
    });
    io.println("built");
    let doubled := pipeline |> iter.sum();
    io.println(f"lazy sum {doubled}");
    let last := last_item((0..5) |> iter.map(fn(n) n * 10), 0);
    io.println(f"last item {last}");
    let source: Range(s32) = 0..5;
    if size_of_value(source |> iter.map(fn(n) n * 10)) == size_of_value(source) {
        io.println("map holds its source alone");
    }

    let collected := (0..10) |> iter.filter(fn(n) n % 3 == 0) |> iter.collect(&mut memory);
    if let .value(found) := collected {
        io.println(f"collect count {found.count}");
        for value in found {
            let number: s32 = value;
            io.println(f"collected {number}");
        }
    }
};
"#;

const PIPELINES_OUTPUT: &str = "map sum 30\nfilter count 4\nfilter_map sum 60\nflat_map count 6\nenumerate 0 10\n\
enumerate 1 11\nenumerate 2 12\nzip 0 10\nzip 1 11\nzip 2 12\nchain sum 12\nskip take sum 9\ntake_while count 5\n\
skip_while sum 24\nstep sum 18\nreverse fold 3210\nchunks 6\nwindows 12\nscan 1\nscan 3\nscan 6\nscan 10\nproduct 120\n\
reduce 24\nany 7\nnot all below 5\nall below 10\nfind 8\nposition 4\nmin 10\nmax 14\nmin_by 12\nmax_by 11\n\
for_each total 10\nbuilt\nmap 1\nmap 2\nmap 3\nlazy sum 12\nlast item 40\nmap holds its source alone\ncollect count 4\n\
collected 0\ncollected 3\ncollected 6\ncollected 9\n";

#[test]
fn r217_iter_adapters_and_consumers_compose_and_run_only_when_pulled() {
    let run = container_program("run", "r217_pipelines", PIPELINES);
    assert_eq!(run.code, 0, "the program runs: {:?} {}", run.diagnostics, run.stderr);
    assert_eq!(
        run.stdout, PIPELINES_OUTPUT,
        "each adapter and consumer gives its value, captures read the caller's locals, nothing runs before a \
         consumer pulls, a map adapter holds no memory past its source, and `collect` copies into the arena"
    );
}

const COLLECT_FULL: &str = r#"scope main;

const .{ arena, io, iter } := scope "std";

const main := fn() -> Result(void, arena.OutOfMemory) {
    let mut small := arena.Arena.create(.{ capacity_bytes = 65536 })!;
    defer small.destroy();
    let fitting := (0..4) |> iter.collect(&mut small);
    if let .value(found) := fitting {
        io.println(f"collect fits {found.count}");
    }
    let overflowing := (0..10000000) |> iter.collect(&mut small);
    if overflowing is .error(_) {
        io.println("collect full");
    }
};
"#;

#[test]
fn r217_collect_fails_when_its_arena_is_full() {
    let run = container_program("run", "r217_collect_full", COLLECT_FULL);
    assert_eq!(run.code, 0, "a full arena is a returned error, never a trap: {:?} {}", run.diagnostics, run.stderr);
    assert_eq!(run.stdout, "collect fits 4\ncollect full\n", "four `s32` fit in 64 KiB, ten million overflow them");
}

const RETAIN: &str = r#"scope main;

const .{ io, list } := scope "std";

const main := fn() {
    let end: u32 = 7;
    let mut fixed: list.Fixed(u32, 8) = .{};
    for value in 1..end {
        _ = fixed.push(value);
    }
    let mut calls: u32 = 0;
    fixed.retain(fn[mut calls](value) {
        calls += 1;
        return value % 2 == 0;
    });
    for value in fixed {
        let number: u32 = value;
        io.println(f"fixed {number}");
    }
    io.println(f"fixed count {fixed.count}");
    io.println(f"predicate calls {calls}");
    let mut dynamic: u32[] = .{};
    for value in 1..end {
        _ = dynamic.push(value);
    }
    dynamic.retain(fn(value) value > 3);
    for value in dynamic.items {
        let number: u32 = value;
        io.println(f"dynamic {number}");
    }
    io.println(f"dynamic count {dynamic.items.count}");
};
"#;

const RETAIN_OUTPUT: &str =
    "fixed 2\nfixed 4\nfixed 6\nfixed count 3\npredicate calls 6\ndynamic 4\ndynamic 5\ndynamic 6\ndynamic count 3\n";

#[test]
fn r231_retain_drops_rejected_entries_in_one_pass() {
    let run = container_program("run", "r231_retain", RETAIN);
    assert_eq!(run.code, 0, "the program runs: {:?} {}", run.diagnostics, run.stderr);
    assert_eq!(run.stdout, RETAIN_OUTPUT, "the kept entries stay in order and the predicate runs once per entry");
}

const REMOVE_DURING_WALK: &str = r#"scope main;

const .{ io, list } := scope "std";

const main := fn() {
    let mut fixed: list.Fixed(u32, 4) = .{};
    _ = fixed.push(1);
    _ = fixed.push(2);
    _ = fixed.push(3);
    for value in fixed {
        let number: u32 = value;
        io.println(f"walk {number}");
        _ = fixed.pop();
    }
    io.println("walk finished");
};
"#;

#[test]
fn r231_removing_from_a_container_during_its_walk_traps_through_assert() {
    let checked = container_program("check", "r231_remove_during_walk", REMOVE_DURING_WALK);
    assert_eq!(
        (checked.code, checked.diagnostics.len()),
        (0, 0),
        "the compiler checks nothing here: {:?}",
        checked.diagnostics
    );
    let run = container_program("run", "r231_remove_during_walk", REMOVE_DURING_WALK);
    assert_eq!(run.code, EXIT_TRAP, "the walk's `next` traps once the container shrank: {}", run.stderr);
    assert_eq!(run.stdout, "walk 1\n", "the trap comes at the first `next` after the removal");
    let first_line = run.stderr.lines().next().unwrap_or_default();
    let site = first_line.strip_prefix("trap: assert at ");
    assert!(site.is_some(), "the trap is of kind `assert`: {}", run.stderr);
    let path = site.and_then(|site| site.rsplitn(3, ':').nth(2)).unwrap_or_default().replace('\\', "/");
    assert!(
        path.ends_with("std/list.nl") || path.contains("std/list/"),
        "the `assert` sits in `std/list`'s source, the container's `next`, not the program: {first_line}"
    );
}
