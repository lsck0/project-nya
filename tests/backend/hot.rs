//! `crates/backend/src/hot.rs`, R-016: one edit under `nya watch -mode dev` on the real platform, saved once the
//! program has called every function it calls, against a baseline session started from the edited source. Both start
//! alike, compiling on first call what runs, R-014, all of it before the program prints `started`, so the edited
//! session's spans that begin before its revision's hand-off, less the baseline's, are what the edit re-executed; the
//! executable's rewrite comes after the hand-off, and `nya watch` ends once it is written, Decisions, 2026-12-22, the
//! last rewrite of a watch session. And `benches/hot_reload`'s times against their `[speed]` rows. Then the program
//! beside `nya watch` patched through ORC, `std/hot`'s safe points, slot swap and token check, and LLVM's
//! `OrcTargetProcess` mapping and relocating in the program, R-016, R-019, R-353.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use harness::jobs::{Executor, Spawner, ThreadExecutor};
use harness::sim::{FileSystem, Platform, ProcessCommand, RealFileSystem, SimulatedConsole};
use serde_json::Value;

use crate::watch_session::{
    GENERATION_PROGRAM, HotReloadTimes, OUTPUT_BEFORE, Save, Session, hot_reload_times, program, watch_session,
};

const SESSIONS_DIRECTORY: &str = "target/backend_tests/hot";
const MAIN_FILE: &str = "main.nl";
const TRACE_FILE: &str = "out/trace.json";
const EXECUTABLE_FILE: &str = "out/bin/main";
/// How long the editor waits for the program's first line before it gives up, in nanoseconds of the real clock.
const START_WAIT_NS: u64 = 120_000_000_000;
const STARTED: &str = "started\n";
const STARTED_AND_PATCHED: &str = "started\npatched\n";

/// The program every session runs: it calls each function once, prints `started`, then polls at a safe point
/// until `poll` returns other than 0, and prints `patched`. `declarations` defines `poll`.
fn session_source(declarations: &str) -> String {
    format!(
        "scope main;

const hot := scope \"std/hot\";
const io := scope \"std/io\";

{declarations}
const main := fn() {{
    hot.safe_point();
    let mut current := poll();
    io.println(\"started\");
    while current == 0 limit iterations 1000000000 {{
        hot.safe_point();
        current = poll();
    }}
    io.println(\"patched\");
}};
"
    )
}

/// `poll` returning `phase`: an edit of 0 to 1 changes its body alone.
fn body_source(phase: u8) -> String {
    session_source(&format!("const poll := fn() -> u8 {{\n    return {phase};\n}};\n"))
}

/// `poll` passing no argument to `phase`, whose default is `phase`: an edit of 0 to 1 changes a signature.
fn default_source(phase: u8) -> String {
    session_source(&format!(
        "const phase := fn(step: u8 = {phase}) -> u8 {{\n    return step;\n}};\n\n\
         const poll := fn() -> u8 {{\n    return phase();\n}};\n"
    ))
}

/// `poll` calling `phase`, a project function marked `@inline`, returning `phase`: an edit of 0 to 1 changes the
/// inlined body alone.
fn inline_source(phase: u8) -> String {
    session_source(&format!(
        "@inline\nconst phase := fn() -> u8 {{\n    return {phase};\n}};\n\n\
         const poll := fn() -> u8 {{\n    return phase();\n}};\n"
    ))
}

/// `poll` returning the constant `PHASE`, which `poll`'s IR folds.
fn constant_source(phase: u8) -> String {
    session_source(&format!("const PHASE := {phase};\n\nconst poll := fn() -> u8 {{\n    return PHASE;\n}};\n"))
}

/// What one session ended with.
struct SessionEnd {
    /// The program's standard output, its `output` events' texts joined in order.
    stdout: String,
    trace: Vec<serde_json::Value>,
    directory: PathBuf,
}

/// A trace event's time, in the trace's microseconds.
fn time(event: &serde_json::Value) -> f64 {
    event["ts"].as_f64().expect("a trace event has its time")
}

impl SessionEnd {
    /// The begin events of the spans named `name`, in time order.
    fn begins(&self, name: &str) -> Vec<&serde_json::Value> {
        let mut begins: Vec<&serde_json::Value> =
            self.trace.iter().filter(|event| event["ph"] == "B" && event["name"] == name).collect();
        begins.sort_by(|left, right| time(left).total_cmp(&time(right)));
        begins
    }

    /// The spans of `name` the session's trace began.
    fn spans(&self, name: &str) -> usize {
        self.begins(name).len()
    }

    /// The spans of `name` that began at or before `until`.
    fn spans_until(&self, name: &str, until: f64) -> usize {
        self.begins(name).iter().filter(|event| time(event) <= until).count()
    }

    /// The edited session's revision's ORC module against `baseline`, which started alike and saved nothing: the first
    /// `codegen` span after the `baseline.spans("codegen")` of the start, with the time its module is handed to the
    /// agent, the end of that span on its thread, and its function count.
    fn hand_off(&self, baseline: &SessionEnd) -> (f64, u64) {
        let begins = self.begins("codegen");
        let start = baseline.spans("codegen");
        let begin = begins.get(start).unwrap_or_else(|| panic!("the edit compiles its ORC module after the start's"));
        let functions = begin["args"]["argument"].as_u64().expect("a codegen span counts its functions");
        let end = self
            .trace
            .iter()
            .filter(|event| event["ph"] == "E" && event["name"] == "codegen" && event["tid"] == begin["tid"])
            .map(time)
            .filter(|end| *end >= time(begin))
            .reduce(f64::min)
            .expect("the ORC module's codegen span ends");
        (end, functions)
    }
}

/// The program's standard output so far: the texts of the `stdout` `output` events, joined in order, however the
/// program's writes were split into events.
fn stdout(console: &SimulatedConsole) -> String {
    String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect()
}

/// Removes every file under `directory`, its subdirectories' files included.
fn files_remove(files: &dyn FileSystem, directory: &Path) {
    let Ok(entries) = files.read_dir(directory) else {
        return;
    };
    for entry in entries {
        if files.read_dir(&entry).is_ok() {
            files_remove(files, &entry);
        } else {
            files.remove_file(&entry).expect("a file of the last run is removed");
        }
    }
}

/// `nya watch -mode dev` over `source` under `SESSIONS_DIRECTORY/<name>`; with `edited`, a second job saves it over
/// the source once the program printed `started`. The session ends when the program does, `nya watch` exiting with
/// the program's own code, R-337, so 0 once `main` returns.
fn session_run(name: &str, source: &str, edited: Option<String>) -> SessionEnd {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = Path::new(SESSIONS_DIRECTORY).join(name);
    files_remove(platform.files.as_ref(), &directory);
    let source_path = directory.join(MAIN_FILE);
    let trace_path = directory.join(TRACE_FILE);
    platform.files.write(&source_path, source.as_bytes()).expect("the source is written");
    let arguments = vec![
        "watch".to_owned(),
        source_path.display().to_string(),
        "-mode".to_owned(),
        "dev".to_owned(),
        "-format".to_owned(),
        "json".to_owned(),
        "-compiler_trace".to_owned(),
        trace_path.display().to_string(),
    ];
    let finished = Arc::new(AtomicBool::new(false));
    let code: Arc<Mutex<Option<u8>>> = Arc::default();
    let (job_platform, job_console, job_finished, job_code) =
        (platform.clone(), console.clone(), finished.clone(), code.clone());
    ThreadExecutor::new(2).run(Box::new(move |spawner: &Spawner| {
        if let Some(edited) = edited {
            let (editor_platform, editor_finished) = (job_platform.clone(), job_finished.clone());
            spawner.spawn(Box::new(move |_: &Spawner| {
                let started_ns = editor_platform.clock.now_ns();
                while !editor_finished.load(Ordering::Acquire)
                    && editor_platform.clock.now_ns().saturating_sub(started_ns) < START_WAIT_NS
                {
                    if stdout(&job_console).starts_with(STARTED) {
                        editor_platform.files.write(&source_path, edited.as_bytes()).expect("the edit is saved");
                        return;
                    }
                    std::hint::spin_loop();
                }
            }));
        }
        let exit = cli::run(&arguments, &job_platform);
        *job_code.lock().unwrap_or_else(PoisonError::into_inner) = Some(exit);
        job_finished.store(true, Ordering::Release);
    }));
    let code = code.lock().unwrap_or_else(PoisonError::into_inner).expect("the session ran");
    assert_eq!(code, 0, "nya watch over {name}: {}", String::from_utf8_lossy(&console.error()));
    let trace = platform.files.read(&trace_path).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let trace = trace["traceEvents"].as_array().expect("the trace has its events").clone();
    SessionEnd { stdout: stdout(&console), trace, directory }
}

/// The baseline session from the edited source and the session saving that edit.
fn sessions(name: &str, source: impl Fn(u8) -> String) -> (SessionEnd, SessionEnd) {
    let baseline = session_run(&format!("{name}_baseline"), &source(1), None);
    let edited = session_run(name, &source(0), Some(source(1)));
    for session in [&baseline, &edited] {
        assert_eq!(session.stdout, STARTED_AND_PATCHED, "one run of main, patched in place, never restarted");
    }
    (baseline, edited)
}

#[test]
fn r016_body_edit_under_watch_checks_and_generates_one_function() {
    let (baseline, edited) = sessions("body_edit", body_source);
    let (handed, functions) = edited.hand_off(&baseline);
    assert_eq!(functions, 1, "the changed function is compiled alone as its revision's ORC module");
    for (query, executions) in [("body_check", 1), ("function_code", 1), ("declaration_signature", 0)] {
        assert_eq!(
            edited.spans_until(query, handed),
            baseline.spans(query) + executions,
            "up to the hand-off a body edit keeping the summary executes `{query}` {executions} times more; under watch \
             dev inlines no project function, so `main` keeps its code"
        );
    }
}

#[test]
fn r016_body_edit_patches_through_the_call_table_and_rewrites_the_executable_afterwards() {
    let (baseline, edited) = sessions("body_rewrite", body_source);
    let (handed, _) = edited.hand_off(&baseline);
    assert_eq!(
        edited.spans_until("link", handed),
        baseline.spans("link"),
        "no link begins between the save and the ORC module's hand-off at {handed} us: the patch reaches the running \
         program through the call table, without relinking"
    );
    assert_eq!(
        edited.spans("link"),
        baseline.spans("link") + 1,
        "after the hand-off the edit links once, the executable's rewrite, which nya watch finishes before it ends"
    );
    let command = ProcessCommand {
        program: edited.directory.join(EXECUTABLE_FILE),
        arguments: Vec::new(),
        directory: None,
        environment: Vec::new(),
    };
    let output = Platform::real().processes.run(&command).expect("the rewritten executable runs");
    assert_eq!(output.code, Some(0), "the rewritten executable exits 0");
    assert_eq!(output.stdout, STARTED_AND_PATCHED.as_bytes(), "the executable on disk holds the edit");
}

#[test]
fn r016_default_argument_edit_rechecks_its_callers() {
    let (baseline, edited) = sessions("default_edit", default_source);
    let (handed, _) = edited.hand_off(&baseline);
    for (query, executions) in [("declaration_signature", 1), ("body_check", 2)] {
        assert_eq!(
            edited.spans_until(query, handed),
            baseline.spans(query) + executions,
            "a default is part of the signature, so `phase` and its caller `poll` run `{query}` {executions} times \
             more, and `main`, calling `poll`, none"
        );
    }
}

#[test]
fn r016_inline_marked_function_edit_under_watch_regenerates_its_inliners() {
    let (baseline, edited) = sessions("inline_edit", inline_source);
    let (handed, _) = edited.hand_off(&baseline);
    for (query, executions) in [("body_check", 1), ("function_code", 2), ("declaration_signature", 0)] {
        assert_eq!(
            edited.spans_until(query, handed),
            baseline.spans(query) + executions,
            "under watch dev inlines `@inline` `phase` into `poll`, so its body edit checks `phase` alone and runs \
             `{query}` {executions} times more, `function_code` for `phase` and its inliner `poll`"
        );
    }
}

#[test]
fn r016_constant_edit_regenerates_the_functions_that_folded_it() {
    let (baseline, edited) = sessions("constant_edit", constant_source);
    let (handed, functions) = edited.hand_off(&baseline);
    assert_eq!(
        edited.spans_until("function_code", handed),
        baseline.spans("function_code") + 1,
        "only `poll` folded `PHASE`"
    );
    assert_eq!(functions, 1, "`poll` is compiled alone as its revision's ORC module");
}

const BUDGETS_PATH: &str = "benches/budgets.toml";
/// R-016's `[speed.<row>]` rows of `benches/budgets.toml`, in milliseconds, each reported by `benches/hot_reload` as
/// `bench <row> wall_ns <ns>`: save to pending in the agent from the first inotify event, its watcher included, and
/// rebuilt to the ORC hand-off, gates held under `gate_ms`; the executable's rewrite at 1M lines and the hot session's
/// start, targets reported against `target_ms`; the wait for the next safe point and a constant edit per regenerated
/// function, reported beside them.
const SPEED_ROWS: &[(&str, &str, i64)] = &[
    ("hot_reload_pending", "gate_ms", 10),
    ("hot_reload_rebuilt", "gate_ms", 8),
    ("hot_reload_executable_rewrite", "target_ms", 60),
    ("hot_reload_session_start", "target_ms", 100),
];
const REPORTED_ROWS: &[&str] = &["hot_reload_safe_point_wait", "hot_reload_constant_edit_per_function"];
const PLANTED_ROW: &str = "hot_reload_rebuilt";
const BENCH_PLANTED_PATH: &str = "target/backend_tests/hot/budgets_planted.toml";

fn budgets_read() -> toml::Table {
    let text = RealFileSystem::new().read(Path::new(BUDGETS_PATH)).expect("benches/budgets.toml reads");
    String::from_utf8(text).expect("budgets.toml is UTF-8").parse().expect("budgets.toml parses")
}

fn cargo_run(platform: &Platform, arguments: &[&str]) -> harness::sim::ProcessOutput {
    let cargo = platform.environment.variable("CARGO").expect("cargo test sets CARGO");
    let command = ProcessCommand {
        program: PathBuf::from(cargo),
        arguments: arguments.iter().map(|argument| (*argument).to_owned()).collect(),
        directory: None,
        environment: Vec::new(),
    };
    platform.processes.run(&command).expect("cargo runs")
}

#[test]
fn r016_hot_reload_bench_reports_save_to_pending_rebuild_and_swap() {
    let budgets = budgets_read();
    let speed = budgets.get("speed").expect("budgets.toml has its [speed] rows");
    for (row, key, milliseconds) in SPEED_ROWS {
        let value = speed.get(*row).and_then(|row| row.get(*key)).and_then(toml::Value::as_integer);
        assert_eq!(value, Some(*milliseconds), "[speed.{row}] {key}");
    }
    let platform = Platform::real();
    if !harness::sim::wall_time_clause_runs("r016_hot_reload_bench_reports_save_to_pending_rebuild_and_swap", &platform)
    {
        return;
    }
    let checked = cargo_run(&platform, &["xtask", "bench", "--check"]);
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    for row in SPEED_ROWS.iter().map(|(row, _, _)| *row).chain(REPORTED_ROWS.iter().copied()) {
        let prefix = format!("bench {row} wall_ns ");
        let wall = stdout.lines().find_map(|line| line.strip_prefix(prefix.as_str())).map(str::parse::<u64>);
        assert!(matches!(wall, Some(Ok(_))), "cargo xtask bench reports {row}: {stdout}");
    }
    let failures: Vec<&str> = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).collect();
    assert_eq!(failures, Vec::<&str>::new(), "pending under 10 ms and rebuilt under 8 ms on the 1M corpus");
    assert_eq!(checked.code, Some(0), "cargo xtask bench --check: {}", String::from_utf8_lossy(&checked.stderr));
    let mut planted = budgets.clone();
    let planted_row = planted
        .get_mut("speed")
        .and_then(|speed| speed.get_mut(PLANTED_ROW))
        .and_then(toml::Value::as_table_mut)
        .expect("[speed.hot_reload_rebuilt] is a table");
    planted_row.insert("gate_ms".to_owned(), toml::Value::Integer(0));
    let text = toml::to_string(&planted).expect("budgets serialize");
    platform.files.write(Path::new(BENCH_PLANTED_PATH), text.as_bytes()).expect("the planted copy writes");
    let checked = cargo_run(&platform, &["xtask", "bench", "--check", "--budgets", BENCH_PLANTED_PATH]);
    assert_ne!(checked.code, Some(0), "a rebuild held under a 0 ms gate passes the bench check");
    let stdout = String::from_utf8_lossy(&checked.stdout).into_owned();
    let failures: Vec<&str> = stdout.lines().filter(|line| line.starts_with("ci: FAIL bench")).collect();
    assert_eq!(failures.len(), 1, "one bench failure line, got: {failures:?}");
    assert!(failures[0].contains(PLANTED_ROW), "the failure names {PLANTED_ROW}: {}", failures[0]);
}

/// How long a connection without the token waits to be closed.
const TOKEN_CLOSE_WAIT: Duration = Duration::from_secs(10);

/// The same program calling `generation` only through a function value stored in a struct field, bounded as it is.
const STORED_VALUE_PROGRAM: &str = "scope main;

const io := scope \"std/io\";
const hot := scope \"std/hot\";

const generation := fn() -> u32 {
    return {generation};
};

const Picker := struct {
    pick: fn() -> u32;
};

const main := fn() {
    let picker: Picker = .{ pick = generation };
    let mut printed: u32 = 0;
    loop limit iterations PASSES_MAX {
        hot.safe_point();
        let pick := picker.pick;
        let current := pick();
        if current != printed {
            printed = current;
            if current == 1 {
                io.println(\"generation 1\");
            }
            if current == 2 {
                io.println(\"generation 2\");
                break;
            }
        }
    }
};

const PASSES_MAX := 2000000000;
";

const OUTPUT_AFTER: &str = "generation 2\n";
const GENERATION_SYMBOL: &str = "main.generation() -> u32";
const GENERATION_LINE: u64 = 6;

fn outputs(session: &Session) -> Vec<&str> {
    session
        .events
        .iter()
        .filter(|event| event["event"] == "output")
        .filter_map(|event| event["text"].as_str())
        .collect()
}

/// The `watch` events of the saves' revisions, `pending` and `applied`, in order.
fn revisions(session: &Session) -> Vec<&Value> {
    session
        .events
        .iter()
        .filter(|event| event["event"] == "watch" && (event["kind"] == "pending" || event["kind"] == "applied"))
        .collect()
}

/// The symbols of a `watch` event, each its stable symbol, file and line.
fn symbols(event: &Value) -> Vec<(String, String, u64)> {
    let Some(symbols) = event["symbols"].as_array() else {
        return Vec::new();
    };
    symbols
        .iter()
        .map(|symbol| {
            (
                symbol["symbol"].as_str().unwrap_or_default().to_owned(),
                symbol["file"].as_str().unwrap_or_default().to_owned(),
                symbol["line"].as_u64().unwrap_or_default(),
            )
        })
        .collect()
}

/// The one `pending` and one `applied` event of a session of one save: same revision, `applied` naming `symbols`.
fn one_revision_patching(session: &Session, symbols_expected: &[(String, String, u64)]) {
    let revisions = revisions(session);
    let kinds: Vec<&str> = revisions.iter().filter_map(|event| event["kind"].as_str()).collect();
    assert_eq!(kinds, ["pending", "applied"], "one save, one revision: {revisions:?}");
    assert_eq!(revisions[0]["revision"], revisions[1]["revision"], "the applied revision is the pending one");
    assert_eq!(symbols(revisions[1]), symbols_expected, "the revision patched only the edited function");
}

fn generation_symbol(name: &str) -> Vec<(String, String, u64)> {
    let file = Path::new(SESSIONS_DIRECTORY).join(name).join("main.nl").to_string_lossy().into_owned();
    vec![(GENERATION_SYMBOL.to_owned(), file, GENERATION_LINE)]
}

/// The agent's socket and the token beside it, COMPILER_SPEC, Hot reload (compiler side), R-353.
const AGENT_SOCKET_PATH: &str = "out/hot/agent.socket";
const AGENT_TOKEN_PATH: &str = "out/hot/agent.token";
/// `st_mode`'s file type bits, and the types of a socket and a regular file.
const MODE_TYPE_MASK: u32 = 0o170_000;
const MODE_SOCKET: u32 = 0o140_000;
const MODE_REGULAR: u32 = 0o100_000;
/// Read and write for the owner alone.
const MODE_OWNER_ONLY: u32 = 0o600;

/// Fails unless `path` is of `kind` with exactly the permissions 0600.
fn owner_only(path: &Path, kind: u32) -> Result<(), String> {
    let mode = RealFileSystem::new().mode(path).map_err(|error| format!("{} has no mode: {error}", path.display()))?;
    if mode & MODE_TYPE_MASK != kind || mode & 0o7777 != MODE_OWNER_ONLY {
        return Err(format!("{} has mode {mode:o}, not {:o}", path.display(), kind | MODE_OWNER_ONLY));
    }
    Ok(())
}

/// The agent's socket and its token are owner-only, and a connection to the socket without the token is closed, no
/// answer read.
fn connection_without_token_closed(directory: &Path) -> Result<(), String> {
    let socket = directory.join(AGENT_SOCKET_PATH);
    owner_only(&socket, MODE_SOCKET)?;
    owner_only(&directory.join(AGENT_TOKEN_PATH), MODE_REGULAR)?;
    let mut stream =
        UnixStream::connect(&socket).map_err(|error| format!("{} does not connect: {error}", socket.display()))?;
    stream.set_read_timeout(Some(TOKEN_CLOSE_WAIT)).map_err(|error| error.to_string())?;
    // A peer that already closed may refuse the write; the read below decides.
    let _written = stream.write_all(b"no token\n");
    let mut answer = [0u8; 64];
    match stream.read(&mut answer) {
        Ok(0) => Ok(()),
        Err(error) if matches!(error.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => Ok(()),
        Ok(count) => Err(format!("a connection without the token was answered: {:?}", &answer[..count])),
        Err(error) => Err(format!("a connection without the token stayed open: {error}")),
    }
}

#[test]
fn r016_watch_body_edit_patches_one_function_and_the_program_runs_it() {
    let name = "body_edit";
    let session = watch_session(
        &Path::new(SESSIONS_DIRECTORY).join(name),
        &program(GENERATION_PROGRAM, 1),
        vec![Save { after_output: OUTPUT_BEFORE, probe: None, text: program(GENERATION_PROGRAM, 2) }],
    );
    assert_eq!(session.exit_code, 0, "nya watch exits with the program's code: {:?}", session.events);
    assert_eq!(outputs(&session), [OUTPUT_BEFORE, OUTPUT_AFTER], "the patched function ran at the next safe point");
    one_revision_patching(&session, &generation_symbol(name));
}

#[test]
fn r019_function_value_stored_in_data_follows_the_slot_swap() {
    let name = "stored_value";
    let session = watch_session(
        &Path::new(SESSIONS_DIRECTORY).join(name),
        &program(STORED_VALUE_PROGRAM, 1),
        vec![Save { after_output: OUTPUT_BEFORE, probe: None, text: program(STORED_VALUE_PROGRAM, 2) }],
    );
    assert_eq!(session.exit_code, 0, "nya watch exits with the program's code: {:?}", session.events);
    assert_eq!(outputs(&session), [OUTPUT_BEFORE, OUTPUT_AFTER], "the stored value called the patched slot");
    one_revision_patching(&session, &generation_symbol(name));
}

#[test]
fn r353_agent_closes_a_connection_without_the_token_and_takes_the_next_patch() {
    let name = "token";
    let session = watch_session(
        &Path::new(SESSIONS_DIRECTORY).join(name),
        &program(GENERATION_PROGRAM, 1),
        vec![Save {
            after_output: OUTPUT_BEFORE,
            probe: Some(connection_without_token_closed),
            text: program(GENERATION_PROGRAM, 2),
        }],
    );
    assert_eq!(session.exit_code, 0, "nya watch exits with the program's code: {:?}", session.events);
    assert_eq!(outputs(&session), [OUTPUT_BEFORE, OUTPUT_AFTER], "the agent took the patch after the refusal");
    one_revision_patching(&session, &generation_symbol(name));
}

#[test]
fn r016_hot_reload_bench_reports_rebuild_save_to_pending_and_pending_to_swap() {
    let name = "bench_times";
    let session = watch_session(
        &Path::new(SESSIONS_DIRECTORY).join(name),
        &program(GENERATION_PROGRAM, 1),
        vec![Save { after_output: OUTPUT_BEFORE, probe: None, text: program(GENERATION_PROGRAM, 2) }],
    );
    assert_eq!(session.exit_code, 0, "nya watch exits with the program's code: {:?}", session.events);
    one_revision_patching(&session, &generation_symbol(name));
    let times: HotReloadTimes = hot_reload_times(&session.events).expect("the revision's events carry its three times");
    assert!(times.rebuild_ns > 0, "the rebuild took time: {times:?}");
    assert!(
        times.rebuild_ns < times.save_to_pending_ns,
        "the rebuild ends at the ORC hand-off, inside the save's way to pending: {times:?}"
    );
}
