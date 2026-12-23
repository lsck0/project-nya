//! `cargo xtask fuzz-smoke`, COMPILER_SPEC, Fuzzing: every wrapper under `fuzz/fuzz_targets/` at once through
//! cargo-fuzz on the pinned nightly through the devenv's `cargo-fuzz-nightly`, one libFuzzer process and so one core
//! each, for a fixed budget of wall time, longer at a phase gate's `./ci full`. Build output, corpora, crash inputs and
//! logs go under the target directory's `fuzz/`; `examples/` and `std/` seed each corpus. A failure is `ci: FAIL
//! fuzz-smoke <target> <message>`, its message naming the input and the replay command.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use harness::sim::{Environment, RealEnvironment, ci_gate};

use crate::Failures;

const STEP: &str = "fuzz-smoke";
/// The fuzzing toolchain of COMPILER_SPEC, Fuzzing: the devenv's script running cargo-fuzz on it, the variable naming
/// its `rustc`, and the version that `rustc` prints.
const FUZZ_TOOLCHAIN: &str = "nightly-2026-12-19";
const FUZZ_CARGO: &str = "cargo-fuzz-nightly";
const FUZZ_RUSTC_VARIABLE: &str = "NYA_FUZZ_RUSTC";
const FUZZ_RUSTC_VERSION: &str = "rustc 1.103.0-nightly";
const MANIFEST_PATH: &str = "fuzz/Cargo.toml";
const WRAPPERS_PATH: &str = "fuzz/fuzz_targets";
const SEED_CORPUS_PATHS: &[&str] = &["examples", "std"];
/// cargo-fuzz passes its own `-artifact_prefix` naming `<this>/<target>/` before ours, and creates that directory;
/// ours wins, so the directory stays empty and is removed after the run.
const CARGO_FUZZ_ARTIFACTS_PATH: &str = "fuzz/artifacts";
const SANITIZER: &str = "address";
/// Each wrapper's run, PROJECT_SPEC, Development: 30 s, and the hour of fuzzing at a phase gate.
const RUN_SECONDS: u64 = 30;
const GATE_RUN_SECONDS: u64 = 3600;
/// An input running longer is a hang, the limit `tests/fuzz/fuzz.rs` gives the in-tree mutator.
const INPUT_SECONDS_LIMIT: u64 = 10;
/// A run still going this long past its budget and one input's limit is killed: libFuzzer itself hangs.
const RUN_SECONDS_GRACE: u64 = 60;
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// A wrapper being fuzzed: its name, its libFuzzer process, the log both cargo-fuzz and libFuzzer write, and the
/// command that replays one input of it.
struct Run {
    target: String,
    child: Child,
    log_path: PathBuf,
    replay: String,
}

pub fn fuzz_smoke_run(arguments: &[String]) -> Result<(), Failures> {
    if let Some(argument) = arguments.first() {
        return Err(Failures::one("xtask", STEP, format!("takes no argument, {argument} given")));
    }
    let environment = RealEnvironment::new();
    let targets = wrappers_list()?;
    let manifest = fs::read_to_string(MANIFEST_PATH).map_err(|error| Failures::one(STEP, MANIFEST_PATH, error))?;
    manifest_check(&manifest, &targets)?;
    let host = toolchain_host(&environment)?;
    let directory = output_directory(&environment);
    let mut failures = Failures::default();
    let mut built = Vec::new();
    for target in &targets {
        match target_build(target, &features_list(&manifest, target), &host, &directory) {
            Ok(()) => built.push(target),
            Err(message) => failures.push(STEP, target, message),
        }
    }
    let seconds = if ci_gate(&environment) { GATE_RUN_SECONDS } else { RUN_SECONDS };
    let mut runs = Vec::new();
    for target in built {
        match target_spawn(target, &features_list(&manifest, target), &host, &directory, seconds) {
            Ok(run) => runs.push(run),
            Err(message) => failures.push(STEP, target, message),
        }
    }
    let deadline = Instant::now() + Duration::from_secs(seconds + INPUT_SECONDS_LIMIT + RUN_SECONDS_GRACE);
    for (target, outcome) in runs_wait(runs, deadline) {
        match outcome {
            Ok(summary) => stdout_write(&format!("{STEP} {target}: {summary}\n"))?,
            Err(message) => failures.push(STEP, &target, message),
        }
        if let Err(message) = artifacts_empty_remove(Path::new(CARGO_FUZZ_ARTIFACTS_PATH), &target) {
            failures.push(STEP, &target, message);
        }
    }
    failures.into_result()
}

/// The wrappers' names, `fuzz/fuzz_targets/<name>.rs`, sorted.
fn wrappers_list() -> Result<Vec<String>, Failures> {
    let entries = fs::read_dir(WRAPPERS_PATH).map_err(|error| Failures::one(STEP, WRAPPERS_PATH, error))?;
    let mut targets = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| Failures::one(STEP, WRAPPERS_PATH, error))?.path();
        if path.extension().is_some_and(|extension| extension == "rs")
            && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
        {
            targets.push(stem.to_owned());
        }
    }
    targets.sort();
    Ok(targets)
}

/// Each wrapper is a `[[bin]]` of its own name and path, and each `[[bin]]` a wrapper, so cargo-fuzz builds them all.
fn manifest_check(manifest: &str, targets: &[String]) -> Result<(), Failures> {
    let table = crate::toml_parse(MANIFEST_PATH, manifest)?;
    let bins: Vec<(Option<&str>, Option<&str>)> = table
        .get("bin")
        .and_then(toml::Value::as_array)
        .map(|bins| {
            bins.iter()
                .map(|bin| {
                    (bin.get("name").and_then(toml::Value::as_str), bin.get("path").and_then(toml::Value::as_str))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut failures = Failures::default();
    for target in targets {
        let path = format!("fuzz_targets/{target}.rs");
        if !bins.iter().any(|(name, bin_path)| *name == Some(target.as_str()) && *bin_path == Some(path.as_str())) {
            failures.push(STEP, target, format!("has no [[bin]] named {target} with path {path} in {MANIFEST_PATH}"));
        }
    }
    for (name, path) in &bins {
        let wrapped = name.is_some_and(|name| targets.iter().any(|target| target == name));
        if !wrapped {
            let name = name.unwrap_or("a [[bin]] without a name");
            let path = path.unwrap_or("no path");
            failures.push(STEP, MANIFEST_PATH, format!("{name}, {path}, is no wrapper under {WRAPPERS_PATH}/"));
        }
    }
    failures.into_result()
}

/// The `required-features` of `target`'s `[[bin]]`, split by `,`, without which cargo builds no such binary.
fn features_list(manifest: &str, target: &str) -> String {
    let table: toml::Table = manifest.parse().unwrap_or_default();
    let bins = table.get("bin").and_then(toml::Value::as_array).cloned().unwrap_or_default();
    let bin = bins.iter().find(|bin| bin.get("name").and_then(toml::Value::as_str) == Some(target));
    let features = bin.and_then(|bin| bin.get("required-features")).and_then(toml::Value::as_array);
    let names: Vec<&str> = features.into_iter().flatten().filter_map(toml::Value::as_str).collect();
    names.join(",")
}

/// Checks the devenv names the pinned nightly's `rustc` and that it is the version the spec measured, and returns its
/// host triple, the explicit `--target` that keeps the sanitizer flags out of build scripts.
fn toolchain_host(environment: &dyn Environment) -> Result<String, Failures> {
    let rustc = environment.variable(FUZZ_RUSTC_VARIABLE).filter(|path| !path.is_empty()).ok_or_else(|| {
        Failures::one(STEP, "toolchain", format!("{FUZZ_RUSTC_VARIABLE} unset: enter the devenv, devenv shell"))
    })?;
    let output = Command::new(&rustc).arg("-vV").output().map_err(|error| {
        Failures::one(STEP, "toolchain", format!("{FUZZ_TOOLCHAIN}'s rustc, {rustc}, does not run: {error}"))
    })?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or_default().to_owned();
        let message = format!("{FUZZ_TOOLCHAIN}'s rustc, {rustc}, fails: {reason}");
        return Err(Failures::one(STEP, "toolchain", message));
    }
    let version = text.lines().next().unwrap_or_default();
    if !version.starts_with(FUZZ_RUSTC_VERSION) {
        let message = format!("{FUZZ_TOOLCHAIN} prints {version}, {FUZZ_RUSTC_VERSION} required");
        return Err(Failures::one(STEP, "toolchain", message));
    }
    text.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| Failures::one(STEP, "toolchain", format!("{rustc} -vV names no host")))
}

/// `fuzz/` under the target directory the workspace builds into.
fn output_directory(environment: &dyn Environment) -> PathBuf {
    let target = environment.variable("CARGO_TARGET_DIR").unwrap_or_else(|| "target".to_owned());
    Path::new(&target).join("fuzz")
}

/// `cargo-fuzz-nightly <command> <target>` with the flags every invocation shares. The `CARGO` that `cargo xtask`
/// sets names the stable cargo, so it is removed: nothing under cargo-fuzz runs the stable one.
fn cargo_fuzz(command: &str, target: &str, features: &str, host: &str, directory: &Path) -> Command {
    let mut cargo = Command::new(FUZZ_CARGO);
    cargo
        .env_remove("CARGO")
        .args([command, "--features", features, "--sanitizer", SANITIZER, "--target", host, "--target-dir"])
        .arg(directory.join("build"))
        .arg(target);
    cargo
}

fn target_build(target: &str, features: &str, host: &str, directory: &Path) -> Result<(), String> {
    let output = cargo_fuzz("build", target, features, host, directory)
        .output()
        .map_err(|error| format!("cargo fuzz build does not run: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = stderr
        .lines()
        .find(|line| line.starts_with("error"))
        .or_else(|| stderr.lines().rev().find(|line| !line.trim().is_empty()))
        .unwrap_or("no output");
    Err(format!("does not build: {reason}"))
}

fn target_spawn(target: &str, features: &str, host: &str, directory: &Path, seconds: u64) -> Result<Run, String> {
    let corpus = directory.join("corpus").join(target);
    let artifacts = directory.join("artifacts").join(target);
    let logs = directory.join("logs");
    for path in [&corpus, &artifacts, &logs] {
        fs::create_dir_all(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let log_path = logs.join(format!("{target}.log"));
    let log = fs::File::create(&log_path).map_err(|error| format!("{}: {error}", log_path.display()))?;
    let log_copy = log.try_clone().map_err(|error| format!("{}: {error}", log_path.display()))?;
    let mut command = cargo_fuzz("run", target, features, host, directory);
    command.arg(&corpus);
    command.args(SEED_CORPUS_PATHS.iter().filter(|path| Path::new(path).is_dir()));
    command
        .arg("--")
        .arg(format!("-max_total_time={seconds}"))
        .arg(format!("-timeout={INPUT_SECONDS_LIMIT}"))
        .arg(format!("-artifact_prefix={}/", artifacts.display()))
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_copy);
    let child = command.spawn().map_err(|error| format!("cargo fuzz run does not start: {error}"))?;
    let features = if features.is_empty() { String::new() } else { format!("--features {features} ") };
    let replay = format!("{FUZZ_CARGO} run {features}--target-dir {} {target}", directory.join("build").display());
    Ok(Run { target: target.to_owned(), child, log_path, replay })
}

/// Waits for every run, killing those past `deadline`, and gives each target its summary or its failure.
fn runs_wait(mut runs: Vec<Run>, deadline: Instant) -> Vec<(String, Result<String, String>)> {
    let mut outcomes = Vec::new();
    while !runs.is_empty() {
        let mut index = 0;
        while index < runs.len() {
            let status = match runs[index].child.try_wait() {
                Ok(Some(status)) => Ok(status),
                Ok(None) if Instant::now() < deadline => {
                    index += 1;
                    continue;
                }
                Ok(None) => Err(run_kill(&mut runs[index].child)),
                Err(error) => Err(format!("cannot be waited for: {error}")),
            };
            let run = runs.swap_remove(index);
            outcomes.push((run.target.clone(), run_outcome(&run.log_path, &run.replay, status)));
        }
        if !runs.is_empty() {
            std::thread::sleep(POLL_INTERVAL);
        }
    }
    outcomes.sort_by(|left, right| left.0.cmp(&right.0));
    outcomes
}

/// Kills cargo-fuzz and every process under it, the libFuzzer process among them, and reaps cargo-fuzz. The runs stay
/// in xtask's process group, so an interrupt of `./ci` reaches them too.
fn run_kill(child: &mut Child) -> String {
    let budget = "ran past its budget, its input limit and the grace";
    let mut processes = vec![child.id().to_string()];
    let mut problems = Vec::new();
    let mut index = 0;
    while index < processes.len() {
        match children_list(&processes[index]) {
            Ok(children) => processes.extend(children),
            Err(message) => problems.push(message),
        }
        index += 1;
    }
    let descendants = &processes[1..];
    if !descendants.is_empty()
        && let Err(error) = Command::new("kill").arg("-KILL").arg("--").args(descendants).status()
    {
        problems.push(format!("kill does not run: {error}"));
    }
    if let Err(error) = child.kill().and_then(|()| child.wait().map(|_| ())) {
        problems.push(error.to_string());
    }
    if problems.is_empty() {
        format!("{budget} and was killed")
    } else {
        format!("{budget} and could not be killed: {}", problems.join(", "))
    }
}

/// The ids of the processes whose parent is `process`, through `pgrep -P`, which exits with 1 when there is none.
fn children_list(process: &str) -> Result<Vec<String>, String> {
    let output =
        Command::new("pgrep").args(["-P", process]).output().map_err(|error| format!("pgrep does not run: {error}"))?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(format!("pgrep -P {process} exited with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).split_whitespace().map(str::to_owned).collect())
}

/// A run's outcome from its exit and its log; a log that cannot be read is named with its error in place of the detail
/// it would give.
fn run_outcome(log_path: &Path, replay: &str, status: Result<ExitStatus, String>) -> Result<String, String> {
    let log_named = format!("log {}", log_path.display());
    let log = fs::read(log_path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|error| format!("{}: {error}", log_path.display()));
    match (status, log) {
        (Ok(status), Ok(log)) if status.success() => {
            Ok(log_runs_done(&log)
                .map_or_else(|| format!("passed, {log_named}"), |done| format!("{done}, {log_named}")))
        }
        (Ok(status), Err(log_error)) if status.success() => Ok(format!("passed, log unreadable: {log_error}")),
        (Ok(status), Ok(log)) => Err(format!("{}, {log_named}", log_finding_describe(&log, replay, status))),
        (Ok(status), Err(log_error)) => Err(format!("cargo fuzz run exited with {status}, {log_error}")),
        (Err(message), Ok(_)) => Err(format!("{message}, {log_named}")),
        (Err(message), Err(log_error)) => Err(format!("{message}, {log_error}")),
    }
}

/// libFuzzer's closing `Done <n> runs in <s> second(s)`.
fn log_runs_done(log: &str) -> Option<String> {
    log.lines().rev().find_map(|line| line.strip_prefix("Done ")).map(|done| done.trim().to_owned())
}

/// One line from a failed run's log: libFuzzer's or the sanitizer's summary, the panic's place and message, and the
/// input libFuzzer wrote with the command that replays it.
fn log_finding_describe(log: &str, replay: &str, status: ExitStatus) -> String {
    let lines: Vec<&str> = log.lines().collect();
    let mut parts = Vec::new();
    let summary = lines.iter().rev().find_map(|line| line.strip_prefix("SUMMARY: "));
    parts.push(summary.map_or_else(|| format!("cargo fuzz run exited with {status}"), str::to_owned));
    if let Some(index) = lines.iter().position(|line| line.contains(" panicked at ")) {
        let place = lines[index].split(" panicked at ").nth(1).unwrap_or_default().trim_end_matches(':');
        let message = lines.get(index + 1).map_or("", |line| line.trim());
        parts.push(format!("panicked at {place} {message}").trim_end().to_owned());
    }
    let input = lines.iter().find_map(|line| line.split("Test unit written to ").nth(1)).map(str::trim);
    if let Some(input) = input {
        parts.push(format!("input {input}, replay {replay} {input}"));
    }
    parts.join("; ")
}

/// Removes `<artifacts>/<target>/`, then `<artifacts>/`, each only while empty: a by-hand `cargo fuzz run` writes its
/// findings there, and they stay.
fn artifacts_empty_remove(artifacts: &Path, target: &str) -> Result<(), String> {
    for path in [artifacts.join(target).as_path(), artifacts] {
        match fs::remove_dir(path) {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(())
}

fn stdout_write(text: &str) -> Result<(), Failures> {
    std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes())
        .map_err(|error| Failures::one("xtask", "stdout", error))
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    const MANIFEST: &str =
        "[package]\nname = \"nya-fuzz\"\n\n[[bin]]\nname = \"lex\"\npath = \"fuzz_targets/lex.rs\"\n";

    const REPLAY: &str = "cargo-fuzz-nightly run --target-dir target/fuzz/build lex";

    fn failure_lines(result: Result<(), Failures>) -> Vec<String> {
        result.err().map(|failures| failures.lines).unwrap_or_default()
    }

    #[test]
    fn manifest_check_accepts_a_bin_per_wrapper() {
        assert!(manifest_check(MANIFEST, &["lex".to_owned()]).is_ok());
    }

    #[test]
    fn features_list_gives_a_bins_required_features() {
        assert_eq!(features_list(MANIFEST, "lex"), "");
        let manifest = format!("{MANIFEST}required-features = [\"tree_sitter\", \"backend\"]\n");
        assert_eq!(features_list(&manifest, "lex"), "tree_sitter,backend");
        assert_eq!(features_list(&manifest, "parse"), "");
    }

    #[test]
    fn manifest_check_fails_a_wrapper_without_its_bin_and_a_bin_without_its_wrapper() {
        let lines = failure_lines(manifest_check(MANIFEST, &["parse".to_owned()]));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("ci: FAIL fuzz-smoke parse has no [[bin]] named parse"), "{}", lines[0]);
        assert!(lines[1].starts_with("ci: FAIL fuzz-smoke fuzz/Cargo.toml lex, fuzz_targets/lex.rs"), "{}", lines[1]);
    }

    #[test]
    fn manifest_check_fails_a_bin_whose_path_is_not_the_wrapper() {
        let manifest = MANIFEST.replace("fuzz_targets/lex.rs", "elsewhere/lex.rs");
        let lines = failure_lines(manifest_check(&manifest, &["lex".to_owned()]));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("with path fuzz_targets/lex.rs"), "{}", lines[0]);
    }

    #[test]
    fn artifacts_empty_remove_removes_only_empty_directories() {
        let root = std::env::temp_dir().join(format!("nya-xtask-artifacts-{}", std::process::id()));
        let artifacts = root.join("artifacts");
        fs::create_dir_all(artifacts.join("lex")).expect("the lex directory is made");
        fs::create_dir_all(artifacts.join("parse")).expect("the parse directory is made");
        fs::write(artifacts.join("parse").join("crash-ab12"), b"x").expect("the finding is written");
        assert_eq!(artifacts_empty_remove(&artifacts, "lex"), Ok(()));
        assert!(!artifacts.join("lex").exists());
        assert_eq!(artifacts_empty_remove(&artifacts, "parse"), Ok(()));
        assert!(artifacts.join("parse").join("crash-ab12").exists());
        fs::remove_dir_all(artifacts.join("parse")).expect("the finding is removed");
        assert_eq!(artifacts_empty_remove(&artifacts, "parse"), Ok(()));
        assert!(!artifacts.exists());
        assert_eq!(artifacts_empty_remove(&artifacts, "lex"), Ok(()));
        fs::remove_dir(&root).expect("the scratch root is empty");
    }

    #[test]
    fn run_kill_kills_the_child_and_the_processes_under_it() {
        let mut child = Command::new("sh")
            .args(["-c", "sleep 600 & echo $!; wait"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh starts");
        let mut line = String::new();
        let stdout = child.stdout.take().expect("the stdout is piped");
        std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line).expect("sh names its sleep");
        let sleep = line.trim().to_owned();
        assert!(run_kill(&mut child).ends_with("and was killed"));
        assert!(child.try_wait().expect("sh is waited for").is_some());
        let mut gone = false;
        for _ in 0..50 {
            let state = fs::read_to_string(format!("/proc/{sleep}/stat")).unwrap_or_default();
            if state.is_empty() || state.split_whitespace().nth(2) == Some("Z") {
                gone = true;
                break;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        assert!(gone, "the sleep under sh, {sleep}, still runs");
    }

    #[test]
    fn run_outcome_reads_the_log_and_names_one_it_cannot_read() {
        let root = std::env::temp_dir().join(format!("nya-xtask-outcome-{}", std::process::id()));
        fs::create_dir_all(&root).expect("the scratch root is made");
        let log_path = root.join("lex.log");
        fs::write(&log_path, "SUMMARY: libFuzzer: timeout\nDone 12 runs in 1 second(s)\n").expect("the log is written");
        let named = format!("log {}", log_path.display());
        assert_eq!(
            run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(0))),
            Ok(format!("12 runs in 1 second(s), {named}"))
        );
        assert_eq!(
            run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(70 << 8))),
            Err(format!("libFuzzer: timeout, {named}"))
        );
        assert_eq!(run_outcome(&log_path, REPLAY, Err("killed".to_owned())), Err(format!("killed, {named}")));
        fs::remove_file(&log_path).expect("the log is removed");
        let unreadable = run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(1 << 8)));
        let unreadable = unreadable.expect_err("a failed run stays failed");
        assert!(unreadable.starts_with("cargo fuzz run exited with exit status: 1, "), "{unreadable}");
        assert!(unreadable.contains(&format!("{}: ", log_path.display())), "{unreadable}");
        let passed = run_outcome(&log_path, REPLAY, Ok(ExitStatus::from_raw(0))).expect("a passed run stays passed");
        assert!(passed.starts_with(&format!("passed, log unreadable: {}: ", log_path.display())), "{passed}");
        let killed = run_outcome(&log_path, REPLAY, Err("killed".to_owned())).expect_err("a killed run is failed");
        assert!(killed.starts_with(&format!("killed, {}: ", log_path.display())), "{killed}");
        fs::remove_dir(&root).expect("the scratch root is empty");
    }

    #[test]
    fn log_runs_done_reads_the_closing_line() {
        let log = "#3\tINITED cov: 157\nDone 660333 runs in 31 second(s)\n";
        assert_eq!(log_runs_done(log).as_deref(), Some("660333 runs in 31 second(s)"));
        assert_eq!(log_runs_done("INFO: Seed: 1\n"), None);
    }

    #[test]
    fn log_finding_describe_names_the_panic_and_the_replay() {
        let log = "INFO: Seed: 7\n\
            thread '<unnamed>' panicked at crates/fuzz/src/targets.rs:10:5:\n\
            assertion `left == right` failed: the tokens' texts concatenate to the input\n\
            ==1== ERROR: libFuzzer: deadly signal\n\
            artifact_prefix='target/fuzz/artifacts/lex/'; Test unit written to target/fuzz/artifacts/lex/crash-ab12\n\
            SUMMARY: libFuzzer: deadly signal\n";
        let described = log_finding_describe(log, REPLAY, ExitStatus::from_raw(77 << 8));
        assert_eq!(
            described,
            "libFuzzer: deadly signal; panicked at crates/fuzz/src/targets.rs:10:5 assertion `left == right` failed: \
             the tokens' texts concatenate to the input; input target/fuzz/artifacts/lex/crash-ab12, replay \
             cargo-fuzz-nightly run --target-dir target/fuzz/build lex target/fuzz/artifacts/lex/crash-ab12"
        );
    }

    #[test]
    fn log_finding_describe_names_a_timeout_and_a_silent_exit() {
        let log = "ALARM: working on the last Unit for 10 seconds\n\
            artifact_prefix='a/'; Test unit written to a/timeout-cd34\n\
            SUMMARY: libFuzzer: timeout\n";
        let described = log_finding_describe(log, REPLAY, ExitStatus::from_raw(70 << 8));
        assert_eq!(described, format!("libFuzzer: timeout; input a/timeout-cd34, replay {REPLAY} a/timeout-cd34"));
        let silent = log_finding_describe("", REPLAY, ExitStatus::from_raw(1 << 8));
        assert_eq!(silent, "cargo fuzz run exited with exit status: 1");
    }
}
