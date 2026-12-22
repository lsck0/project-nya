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
