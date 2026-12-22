//! The command table, its flags and exit codes, through `cli::run`.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Faults, Platform, ProcessCommand, Seed, SimulatedConsole};

const SOURCE_PATH: &str = "/project/main.nl";
const SOURCE: &[u8] = b"scope main;\n";
const CRASH_DIRECTORY: &str = "/project/out/crash/compiler";
const EXIT_USAGE: u8 = 2;
const EXIT_INTERNAL: u8 = 4;
const COMMIT_HEX_LENGTH: usize = 40;
/// The declared commands that have not landed by P0's gate; each exits 2 naming a later phase, R-337.
const COMMANDS_LATER: &[&[&str]] = &[
    &["watch"],
    &["format"],
    &["doc"],
    &["lsp"],
    &["test"],
    &["fuzz"],
    &["bench"],
    &["explain", "N0001"],
    &["fix"],
    &["query", "symbols", "main"],
    &["eval", "1", "-in", SOURCE_PATH],
    &["mcp"],
    &["update", "github.com/lsck0/sdl"],
    &["bind", "/project/sdl.h"],
    &["debug"],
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
    assert_eq!(cli::run(&arguments(&["build", SOURCE_PATH]), &platform), EXIT_USAGE);
    assert_eq!(String::from_utf8_lossy(&console.error()), "nya build: not supported yet: P0\n");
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
