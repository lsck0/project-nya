//! The simulated session suite, COMPILER_SPEC, Deterministic simulation and Live invariants: seeded sessions of opens,
//! edits and requests replayed into `cli::language_server` through `lsp_server::Connection::memory()`, in process.
//! After every step the session's answers equal a fresh database's over the same files and each edit executes only
//! the queries R-381 allows, counted from the trace; the last state's diagnostics and every
//! declaration's checked type equal `nya check`'s and `nya query type`'s, R-081.
//!
//! The server runs on a job of its own while the client sends each step only once every open document was published
//! after the last, so no step's checks are cancelled by the next; a step's query executions are the difference of the
//! server's own counters, its generated `compiler-stats` request, before and after it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fuzz::checkout::std_write;
use harness::crash::CRASH_DIRECTORY;
use harness::jobs::{Executor, ThreadExecutor};
use harness::log::Level;
use harness::sim::{
    FaultKind, Faults, Platform, Random, Seed, SeededTest, SimulatedConsole, SimulatedEnvironment, seeded_run,
    seeded_run_parallel,
};
use harness::trace::{SessionOptions, session_begin};
use lsp_server::{Connection, Message, Notification, Request};
use serde_json::{Value, json};

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const ROOT_URI: &str = "file:///project";
const SESSION_SEEDS: u64 = 10_000;
const SESSION_STEPS: usize = 6;
const WINDOW_SEEDS: u64 = 1_000;
/// What goes wrong while a session's window of faults is open: every kind a server that only reads can meet.
const WINDOW_FAULTS: Faults = Faults::NONE
    .with(FaultKind::ReadSlow, 100)
    .with(FaultKind::ReadError, 100)
    .with(FaultKind::ReadShort, 100)
    .with(FaultKind::FileMissing, 100)
    .with(FaultKind::ClockJump, 20);
/// LSP's `FileChangeType` of a changed file.
const FILE_CHANGED: u8 = 2;
const QUERIES_COUNTED: &[&str] = &["body_check", "declaration_signature", "function_code", "signature_syntax"];
const EXIT_SUCCESS: u8 = 0;
/// LSP's `DiagnosticSeverity` of `error` and `warning`.
const SEVERITY_ERROR: u64 = 1;
const SEVERITY_WARNING: u64 = 2;
const INITIALIZE_ID: i32 = 0;
const PUBLISH_DIAGNOSTICS: &str = "textDocument/publishDiagnostics";
/// The server's custom requests generated from `crates/cli/src/queries.rs`, one per query, `nya/<query>`.
const STATS_METHOD: &str = "nya/compiler-stats";
const TYPE_METHOD: &str = "nya/type";
/// The client's job and the server's.
const SERVER_THREADS: usize = 2;
/// How long the client waits on a silent server before failing the step rather than hanging the suite.
const SERVER_SILENCE_LIMIT: Duration = Duration::from_secs(60);

/// A diagnostic as both sides report it: its document's URI, its code, its LSP severity, its message and its primary
/// span's zero-based start line, start character, end line and end character.
type Reported = (String, String, u64, String, [u64; 4]);
/// Executions per counted query.
type Counts = BTreeMap<&'static str, u64>;

/// One alternative of a declaration, its text; some alternatives check and some do not.
type Alternative = &'static str;

/// A file of the session's project: its path, its scope line and its declarations, each a list of alternatives. A
/// function's alternatives differ only in its body, so switching between them is a body edit; every other declaration
/// has one.
struct ProjectFile {
    path: &'static str,
    scope_line: &'static str,
    declarations: &'static [&'static [Alternative]],
}

const PROJECT: &[ProjectFile] = &[
    ProjectFile {
        path: "/project/main.nl",
        scope_line: "scope main;\n",
        declarations: &[
            &["const shapes := scope \"shapes\";\n"],
            &[
                "const area := fn(box: shapes.Box) -> u32 {\n    return box.width * box.height;\n};\n",
                "const area := fn(box: shapes.Box) -> u32 {\n    return box.width + box.height;\n};\n",
                "const area := fn(box: shapes.Box) -> u32 {\n    return box.depth;\n};\n",
                "const area := fn(box: shapes.Box) -> u32 {\n    return box.width * 2;\n};\n",
            ],
            &[
                "const perimeter := fn(box: shapes.Box) -> u32 {\n    return shapes.twice(box.width + box.height);\n};\n",
                "const perimeter := fn(box: shapes.Box) -> u32 {\n    return shapes.twice(box.width);\n};\n",
                "const perimeter := fn(box: shapes.Box) -> u32 {\n    return shapes.twice(box);\n};\n",
                "const perimeter := fn(box: shapes.Box) -> u32 {\n    return twice(box.width);\n};\n",
            ],
            &[
                "const total := fn(box: shapes.Box) -> u32 {\n    return area(box) + perimeter(box);\n};\n",
                "const total := fn(box: shapes.Box) -> u32 {\n    return area(box) * perimeter(box);\n};\n",
                "const total := fn(box: shapes.Box) -> u32 {\n    return area(box) + perimeter(box, box);\n};\n",
            ],
        ],
    },
    ProjectFile {
        path: "/project/shapes.nl",
        scope_line: "scope shapes;\n",
        declarations: &[
            &["pub const Box := struct {\n    width: u32;\n    height: u32;\n};\n"],
            &[
                "pub const twice := fn(value: u32) -> u32 {\n    return value + value;\n};\n",
                "pub const twice := fn(value: u32) -> u32 {\n    return value * 2;\n};\n",
                "pub const twice := fn(value: u32) -> u32 {\n    return value + missing;\n};\n",
            ],
            &[
                "pub const twice := fn(value: u64) -> u64 {\n    return value + value;\n};\n",
                "pub const twice := fn(value: u64) -> u64 {\n    return value * 3;\n};\n",
            ],
            &[
                "pub const wide := fn(box: Box) -> u64 {\n    return twice(u64.(box.width));\n};\n",
                "pub const wide := fn(box: Box) -> u64 {\n    return u64.(box.height);\n};\n",
            ],
        ],
    },
];

/// Where a request may point: a file of `PROJECT` and the text whose first byte the position names.
const REQUEST_TARGETS: &[(usize, &str)] = &[
    (0, "area(box)"),
    (0, "perimeter(box"),
    (0, "shapes.twice"),
    (0, "width"),
    (0, "Box"),
    (1, "twice(u64"),
    (1, "value"),
    (1, "Box"),
];
const REQUEST_METHODS: &[&str] = &["textDocument/hover", "textDocument/definition"];

/// The project as the session holds it: each declaration's chosen alternative and the blank lines above it.
#[derive(Clone, PartialEq, Eq, Debug)]
struct ProjectState {
    chosen: Vec<Vec<usize>>,
    blank_lines: Vec<Vec<usize>>,
}

impl ProjectState {
    fn initial() -> Self {
        Self {
            chosen: PROJECT.iter().map(|file| vec![0; file.declarations.len()]).collect(),
            blank_lines: PROJECT.iter().map(|file| vec![1; file.declarations.len()]).collect(),
        }
    }

    fn text(&self, file: usize) -> String {
        let project_file = &PROJECT[file];
        let mut text = project_file.scope_line.to_owned();
        for (index, alternatives) in project_file.declarations.iter().enumerate() {
            text.push_str(&"\n".repeat(self.blank_lines[file][index]));
            text.push_str(alternatives[self.chosen[file][index]]);
        }
        text
    }
}

fn uri(file: usize) -> String {
    format!("file://{}", PROJECT[file].path)
}

/// A simulated platform of `seed` holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, and the
/// project's files at `state`.
fn platform_at(seed: Seed, state: &ProjectState) -> Platform {
    let platform = Platform::simulated(seed, Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    for (file, project_file) in PROJECT.iter().enumerate() {
        let path = Path::new(project_file.path);
        platform.files.write(path, state.text(file).as_bytes()).expect("the simulated file system writes");
    }
    platform
}

/// The zero-based line and character of byte `offset` in `text`, which is ASCII.
fn position_at(text: &str, offset: usize) -> Value {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let character = offset - before.rfind('\n').map_or(0, |newline| newline + 1);
    json!({ "line": line, "character": character })
}

/// The zero-based line and character of the first `needle` in `text`.
fn position(text: &str, needle: &str) -> Option<Value> {
    Some(position_at(text, text.find(needle)?))
}

/// The position of each declaration's name in `file` at `state`, in declaration order.
fn declaration_positions(state: &ProjectState, file: usize) -> Vec<Value> {
    let text = state.text(file);
    let project_file = &PROJECT[file];
    let mut offset = project_file.scope_line.len();
    let mut positions = Vec::new();
    for (index, alternatives) in project_file.declarations.iter().enumerate() {
        offset += state.blank_lines[file][index];
        let declaration = alternatives[state.chosen[file][index]];
        let name = declaration.find("const ").expect("every declaration is a `const`") + "const ".len();
        positions.push(position_at(&text, offset + name));
        offset += declaration.len();
    }
    positions
}

/// One step of a session and the state it leaves.
#[derive(Clone, Debug)]
enum Step {
    /// A function's body replaced by another alternative, which may or may not check.
    BodyEdit { file: usize },
    /// A blank line inserted above a declaration.
    LineInserted { file: usize },
    /// A request at a position of a file.
    Request { method: &'static str, file: usize, position: Value },
}

/// A seeded session: each step with the state after it.
fn session_draw(seed: Seed, steps: usize) -> Vec<(Step, ProjectState)> {
    let mut random = Random::from_seed(seed);
    let mut state = ProjectState::initial();
    let below = |random: &mut Random, bound: usize| random.below(bound as u64) as usize;
    let functions: Vec<(usize, usize)> = PROJECT
        .iter()
        .enumerate()
        .flat_map(|(file, project_file)| {
            project_file
                .declarations
                .iter()
                .enumerate()
                .filter(|(_, alternatives)| alternatives.len() > 1)
                .map(move |(declaration, _)| (file, declaration))
        })
        .collect();
    let mut session = Vec::with_capacity(steps);
    while session.len() < steps {
        let step = match random.below(4) {
            0 | 1 => {
                let (file, declaration) = functions[below(&mut random, functions.len())];
                let alternatives = PROJECT[file].declarations[declaration];
                let next = (state.chosen[file][declaration] + 1 + below(&mut random, alternatives.len() - 1))
                    % alternatives.len();
                state.chosen[file][declaration] = next;
                Step::BodyEdit { file }
            }
            2 => {
                let file = below(&mut random, PROJECT.len());
                let declaration = below(&mut random, PROJECT[file].declarations.len());
                state.blank_lines[file][declaration] += 1;
                Step::LineInserted { file }
            }
            _ => {
                let method = REQUEST_METHODS[below(&mut random, REQUEST_METHODS.len())];
                let (file, needle) = REQUEST_TARGETS[below(&mut random, REQUEST_TARGETS.len())];
                let Some(position) = position(&state.text(file), needle) else { continue };
                Step::Request { method, file, position }
            }
        };
        session.push((step, state.clone()));
    }
    session
}

/// A live session with the server: the client's end of the connection, the next request id, each open document's
/// version and the last diagnostics published per document.
struct Client {
    connection: Connection,
    next_id: i32,
    versions: Vec<i32>,
    published: BTreeMap<String, Value>,
}

impl Client {
    fn new(connection: Connection) -> Self {
        Self { connection, next_id: INITIALIZE_ID, versions: vec![1; PROJECT.len()], published: BTreeMap::new() }
    }

    fn send(&self, message: Message) -> Result<(), String> {
        self.connection.sender.send(message).map_err(|error| format!("the server is gone: {error}"))
    }

    fn receive(&self) -> Result<Message, String> {
        let received = self.connection.receiver.recv_timeout(SERVER_SILENCE_LIMIT);
        received.map_err(|error| format!("the server sends nothing: {error}"))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(Message::Notification(Notification { method: method.to_owned(), params }))
    }

    /// Records a `textDocument/publishDiagnostics`, returning its URI and version; any other message is `None`.
    fn publish_record(&mut self, message: Message) -> Result<Option<(String, Option<i64>)>, String> {
        let Message::Notification(notification) = message else { return Ok(None) };
        if notification.method != PUBLISH_DIAGNOSTICS {
            return Ok(None);
        }
        let uri = notification.params["uri"].as_str().ok_or("a publish without its URI")?.to_owned();
        let version = notification.params["version"].as_i64();
        self.published.insert(uri.clone(), notification.params["diagnostics"].clone());
        Ok(Some((uri, version)))
    }

    /// Sends a request and waits for its response, its result and error, recording every publish meanwhile.
    fn request(&mut self, method: &str, params: Value) -> Result<(Value, Value), String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(Message::Request(Request { id: id.into(), method: method.to_owned(), params }))?;
        loop {
            match self.receive()? {
                Message::Response(response) if response.id == id.into() => {
                    return Ok(match response.response_result {
                        Ok(result) => (result, Value::Null),
                        Err(error) => (Value::Null, json!({ "code": error.code, "message": error.message })),
                    });
                }
                message => {
                    self.publish_record(message)?;
                }
            }
        }
    }

    /// Waits until every open document has been published once more, `edited`'s at its new version, so the next step
    /// starts after this revision's checks finished and none of them is cancelled by it.
    fn settle(&mut self, edited: Option<usize>) -> Result<(), String> {
        let mut waiting: BTreeSet<String> = (0..PROJECT.len()).map(uri).collect();
        while !waiting.is_empty() {
            let message = self.receive()?;
            let Some((published, version)) = self.publish_record(message)? else { continue };
            let stale =
                edited.is_some_and(|file| published == uri(file) && version != Some(self.versions[file].into()));
            if !stale {
                waiting.remove(&published);
            }
        }
        Ok(())
    }

    /// `initialize`, then every file opened at `state`, each published.
    fn open(&mut self, state: &ProjectState) -> Result<(), String> {
        let initialize = json!({ "processId": null, "rootUri": ROOT_URI, "capabilities": {} });
        let (_, error) = self.request("initialize", initialize)?;
        if !error.is_null() {
            return Err(format!("initialize fails: {error}"));
        }
        self.notify("initialized", json!({}))?;
        for file in 0..PROJECT.len() {
            let document = json!({ "uri": uri(file), "languageId": "nya", "version": 1, "text": state.text(file) });
            self.notify("textDocument/didOpen", json!({ "textDocument": document }))?;
        }
        self.settle(None)
    }

    /// `file`'s whole text replaced by `text` at its next version, every document published after it.
    fn edit(&mut self, file: usize, text: &str) -> Result<(), String> {
        self.versions[file] += 1;
        let document = json!({ "uri": uri(file), "version": self.versions[file] });
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": document, "contentChanges": [{ "text": text }] }),
        )?;
        self.settle(Some(file))
    }

    /// One step of a session, the answer of a request step.
    fn step(&mut self, step: &Step, state: &ProjectState) -> Result<Option<(Value, Value)>, String> {
        match step {
            Step::BodyEdit { file } | Step::LineInserted { file } => {
                self.edit(*file, &state.text(*file)).map(|()| None)
            }
            Step::Request { method, file, position } => {
                let params = json!({ "textDocument": { "uri": uri(*file) }, "position": position });
                self.request(method, params).map(Some)
            }
        }
    }

    /// The counted queries' executions so far, from the server's generated `compiler-stats` request, the counters
    /// `nya query compiler-stats` prints: a memo hit executes nothing and counts nothing.
    fn executions(&mut self) -> Result<Counts, String> {
        let (stats, error) = self.request(STATS_METHOD, json!({}))?;
        if !error.is_null() {
            return Err(format!("{STATS_METHOD} fails: {error}"));
        }
        let mut counts = Counts::new();
        for name in QUERIES_COUNTED {
            let executions = stats["queries"][name]["executions"].as_u64();
            counts.insert(name, executions.ok_or(format!("{STATS_METHOD} gives no executions of {name}: {stats}"))?);
        }
        Ok(counts)
    }

    fn close(&mut self) -> Result<(), String> {
        self.request("shutdown", Value::Null)?;
        self.notify("exit", Value::Null)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Serves one session on `platform`: the server on one job of its own, `script` driving it from another and the
/// session closed with `shutdown` and `exit`, after which the server must exit 0.
fn serve<T, Script>(platform: &Platform, script: Script) -> Result<T, String>
where
    T: Send + 'static,
    Script: FnOnce(&mut Client) -> Result<T, String> + Send + 'static,
{
    let (server, client) = Connection::memory();
    let crashes = platform.environment.current_directory().unwrap_or_default().join(CRASH_DIRECTORY);
    let files = platform.files.clone();
    let platform = platform.clone();
    let exit: Arc<Mutex<Option<u8>>> = Arc::new(Mutex::new(None));
    let outcome: Arc<Mutex<Option<Result<T, String>>>> = Arc::new(Mutex::new(None));
    let (exit_written, outcome_written) = (Arc::clone(&exit), Arc::clone(&outcome));
    ThreadExecutor::new(SERVER_THREADS).run(Box::new(move |spawner| {
        spawner.spawn(Box::new(move |_| {
            let code = cli::language_server(server, &platform);
            *lock(&exit_written) = Some(code);
        }));
        let mut client = Client::new(client);
        let result = script(&mut client).and_then(|value| client.close().map(|()| value));
        drop(client);
        *lock(&outcome_written) = Some(result);
    }));
    let value = lock(&outcome).take().ok_or("the client's job never finished")??;
    // The server goes on after a crash, a broken live invariant among them, and only its report tells of it.
    if let Some(report) = files.read_dir(&crashes).ok().and_then(|reports| reports.into_iter().next()) {
        let text = files.read(&report).map_err(|error| error.to_string())?;
        return Err(format!("the server crashed: {}", String::from_utf8_lossy(&text)));
    }
    match lock(&exit).take() {
        Some(EXIT_SUCCESS) => Ok(value),
        code => Err(format!("the server exited {code:?}, not 0, after shutdown and exit")),
    }
}

/// The counts a step must give, R-381: a body edit executes `body_check` and `function_code` once each, whether the new
/// body checks or not, and `declaration_signature` never; an inserted line executes none of the queries past
/// `declaration_syntax`, `signature_syntax` among them. A request may execute what it asks.
fn counts_hold(step: &Step, counts: &Counts) -> bool {
    match step {
        Step::BodyEdit { .. } => {
            counts["body_check"] == 1 && counts["function_code"] == 1 && counts["declaration_signature"] == 0
        }
        Step::LineInserted { .. } => counts.values().all(|count| *count == 0),
        Step::Request { .. } => true,
    }
}

fn counts_less(after: &Counts, before: &Counts) -> Counts {
    after
        .iter()
        .map(|(name, count)| (*name, count.saturating_sub(before.get(name).copied().unwrap_or_default())))
        .collect()
}

/// What a step leaves to compare: every document's last published diagnostics and a request step's answer.
type Observed = (BTreeMap<String, Value>, Option<(Value, Value)>);

/// A fresh database opened at `state`, with a request step asked of it: what it publishes and answers.
fn fresh_observed(seed: Seed, step: &Step, state: &ProjectState) -> Result<Observed, String> {
    let (step, state) = (step.clone(), state.clone());
    serve(&platform_at(seed, &state), move |client| {
        client.open(&state)?;
        let answer = match step {
            Step::Request { .. } => client.step(&step, &state)?,
            _ => None,
        };
        Ok((client.published.clone(), answer))
    })
}

/// One seeded session, R-381's live invariants after every step: the step executes only the queries it may, and the
/// session's published diagnostics and its answer equal those of a fresh database opened at the same files.
fn session_holds(seed: Seed) -> Result<(), String> {
    let session = session_draw(seed, SESSION_STEPS);
    let opened = ProjectState::initial();
    let steps = session.clone();
    let observed = serve(&platform_at(seed, &opened), move |client| {
        client.open(&opened)?;
        let mut before = client.executions()?;
        let mut observed: Vec<Observed> = Vec::with_capacity(steps.len());
        for (index, (step, state)) in steps.iter().enumerate() {
            let answer = client.step(step, state)?;
            let after = client.executions()?;
            let counts = counts_less(&after, &before);
            if !counts_hold(step, &counts) {
                return Err(format!("step {index}, {step:?}, executed {counts:?}"));
            }
            observed.push((client.published.clone(), answer));
            before = after;
        }
        Ok(observed)
    })?;
    for (index, ((step, state), observed)) in session.iter().zip(observed).enumerate() {
        let fresh = fresh_observed(seed, step, state)?;
        if observed != fresh {
            return Err(format!("step {index}, {step:?}: the session gives {observed:?}, a fresh database {fresh:?}"));
        }
    }
    Ok(())
}

#[test]
fn r381_lsp_sessions_equal_a_fresh_database_and_body_edits_run_only_their_queries() {
    let test = SeededTest::new(
        "simulation",
        "session::r381_lsp_sessions_equal_a_fresh_database_and_body_edits_run_only_their_queries",
        SESSION_SEEDS,
    );
    seeded_run(&test, session_holds);
}

#[test]
fn r381_query_counters_count_executions_never_memo_hits() {
    let opened = ProjectState::initial();
    let platform = platform_at(Seed(0), &opened);
    let mut edited = opened.clone();
    edited.chosen[0][1] = 1;
    let hover_position = position(&edited.text(0), "area(box)").expect("total calls area");
    let hover = json!({ "textDocument": { "uri": uri(0) }, "position": hover_position });
    let [opening, edited_counts, repeated, hovered, hovered_twice] = serve(&platform, move |client| {
        client.open(&opened)?;
        let opening = client.executions()?;
        client.edit(0, &edited.text(0))?;
        let edited_counts = client.executions()?;
        client.edit(0, &edited.text(0))?;
        let repeated = client.executions()?;
        client.request("textDocument/hover", hover.clone())?;
        let hovered = client.executions()?;
        client.request("textDocument/hover", hover)?;
        Ok([opening, edited_counts, repeated, hovered, client.executions()?])
    })
    .expect("the session runs");
    let expected = |body_check, function_code, signature_syntax| {
        Counts::from([
            ("body_check", body_check),
            ("declaration_signature", 0),
            ("function_code", function_code),
            ("signature_syntax", signature_syntax),
        ])
    };
    assert!(opening["body_check"] > 0, "opening the project checks its bodies: {opening:?}");
    assert_eq!(counts_less(&edited_counts, &opening), expected(1, 1, 1), "a body edit of `area` runs its body once");
    assert_eq!(counts_less(&repeated, &edited_counts), expected(0, 0, 0), "the same text again executes nothing");
    assert_eq!(counts_less(&hovered_twice, &hovered), expected(0, 0, 0), "a repeated hover is memo hits alone");
}

/// `nya check -format json`'s diagnostics over the project's files on `platform`, in `Reported`'s form.
fn check_diagnostics(platform: &Platform) -> Result<Vec<Reported>, String> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments = ["check", PROJECT[0].path, "-format", "json"].map(str::to_owned);
    cli::run(&arguments, &platform);
    let mut diagnostics = Vec::new();
    for line in String::from_utf8_lossy(&console.output()).lines() {
        let event: Value = serde_json::from_str(line).map_err(|error| format!("{line:?} is no JSON: {error}"))?;
        if event["event"] != "diagnostic" {
            continue;
        }
        let severity = match event["severity"].as_str() {
            Some("error") => SEVERITY_ERROR,
            Some("warning") => SEVERITY_WARNING,
            other => return Err(format!("a diagnostic of severity {other:?}")),
        };
        let spans = event["spans"].as_array().ok_or("a diagnostic without spans")?;
        let primary = spans.iter().find(|span| span["primary"] == true).ok_or("a diagnostic without a primary span")?;
        let file = primary["file"].as_str().ok_or("a primary span without a file")?;
        let number =
            |field: &str| primary[field].as_u64().and_then(|value| value.checked_sub(1)).ok_or(format!("no {field}"));
        let range = [number("line")?, number("column")?, number("end_line")?, number("end_column")?];
        let code = event["code"].as_str().ok_or("a diagnostic without a code")?.to_owned();
        let message = event["message"].as_str().ok_or("a diagnostic without a message")?.to_owned();
        diagnostics.push((format!("file://{file}"), code, severity, message, range));
    }
    diagnostics.sort();
    Ok(diagnostics)
}

/// The server's published diagnostics in `Reported`'s form.
fn published_diagnostics(published: &BTreeMap<String, Value>) -> Result<Vec<Reported>, String> {
    let mut diagnostics = Vec::new();
    for (uri, list) in published {
        for diagnostic in list.as_array().ok_or("published diagnostics are no array")? {
            let range = &diagnostic["range"];
            let number = |point: &str, field: &str| range[point][field].as_u64().ok_or(format!("no {point}.{field}"));
            let range = [
                number("start", "line")?,
                number("start", "character")?,
                number("end", "line")?,
                number("end", "character")?,
            ];
            let code = diagnostic["code"].as_str().ok_or("a diagnostic without a code")?.to_owned();
            let severity = diagnostic["severity"].as_u64().ok_or("a diagnostic without a severity")?;
            let message = diagnostic["message"].as_str().ok_or("a diagnostic without a message")?.to_owned();
            diagnostics.push((uri.clone(), code, severity, message, range));
        }
    }
    diagnostics.sort();
    Ok(diagnostics)
}

/// The `-at` location of a zero-based `position` in `file`, one-based as `nya query` takes it.
fn location(file: usize, position: &Value) -> Result<String, String> {
    let number = |field: &str| position[field].as_u64().map(|value| value + 1).ok_or(format!("no {field}"));
    Ok(format!("{}:{}:{}", PROJECT[file].path, number("line")?, number("character")?))
}

/// `nya query type -at <location> -format json`'s answer on `platform`: the one event before the summary, its fields
/// but `event`, the JSON shape of the query's row in `crates/cli/src/queries.rs`, R-340.
fn query_type(platform: &Platform, location: &str) -> Result<Value, String> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments = ["query", "type", "-at", location, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    let events: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).map_err(|error| format!("{line:?} is no JSON: {error}")))
        .collect::<Result<_, _>>()?;
    let answers: Vec<&Value> = events.iter().filter(|event| event["event"] != "summary").collect();
    let [Value::Object(answer)] = answers.as_slice() else {
        return Err(format!("nya query type -at {location} exits {code} with {output}"));
    };
    let mut answer = answer.clone();
    answer.remove("event");
    Ok(Value::Object(answer))
}

#[test]
fn r081_nya_check_equals_the_replayed_session_for_every_seed() {
    let test = SeededTest::new(
        "simulation",
        "session::r081_nya_check_equals_the_replayed_session_for_every_seed",
        SESSION_SEEDS,
    );
    seeded_run(&test, |seed| {
        let session = session_draw(seed, SESSION_STEPS);
        let opened = ProjectState::initial();
        let last = session.last().map_or(opened.clone(), |(_, state)| state.clone());
        let checked_platform = platform_at(seed, &last);
        let mut locations = Vec::new();
        for file in 0..PROJECT.len() {
            for position in declaration_positions(&last, file) {
                locations.push(location(file, &position)?);
            }
        }
        let queried: Vec<Value> =
            locations.iter().map(|location| query_type(&checked_platform, location)).collect::<Result<_, _>>()?;
        let asked = locations.clone();
        let (published, answers) = serve(&platform_at(seed, &opened), move |client| {
            client.open(&opened)?;
            for (step, state) in &session {
                client.step(step, state)?;
            }
            let mut answers = Vec::with_capacity(asked.len());
            for location in &asked {
                answers.push(client.request(TYPE_METHOD, json!({ "at": location }))?);
            }
            Ok((client.published.clone(), answers))
        })?;
        let checked = check_diagnostics(&checked_platform)?;
        let published = published_diagnostics(&published)?;
        if checked != published {
            return Err(format!("nya check reports {checked:?}, the replayed server {published:?}"));
        }
        for ((location, queried), (result, error)) in locations.iter().zip(&queried).zip(&answers) {
            if !error.is_null() || result != queried {
                return Err(format!(
                    "the declaration at {location}: nya query type answers {queried}, the replayed server's \
                     {TYPE_METHOD} {result} with error {error}"
                ));
            }
        }
        Ok(())
    });
}

/// What the server says at the end of a session with `main.nl` alone open: each document's diagnostics, those without
/// any left out, and its answer to every request of `REQUEST_TARGETS` in `main.nl`.
type Settled = (BTreeMap<String, Value>, Vec<(Value, Value)>);

/// Opens `main.nl` at `state`, its imports left on disk.
fn main_open(client: &mut Client, state: &ProjectState) -> Result<(), String> {
    let initialize = json!({ "processId": null, "rootUri": ROOT_URI, "capabilities": {} });
    client.request("initialize", initialize)?;
    client.notify("initialized", json!({}))?;
    let document = json!({ "uri": uri(0), "languageId": "nya", "version": 1, "text": state.text(0) });
    client.notify("textDocument/didOpen", json!({ "textDocument": document }))
}

/// Asks every request, whose answers follow all the server published before them, since its one thread ends each
/// message's jobs before it reads the next message.
fn settled(client: &mut Client, state: &ProjectState) -> Result<Settled, String> {
    let text = state.text(0);
    let mut answers = Vec::new();
    for (_, needle) in REQUEST_TARGETS.iter().filter(|(file, _)| *file == 0) {
        let Some(position) = position(&text, needle) else { continue };
        for method in REQUEST_METHODS {
            let params = json!({ "textDocument": { "uri": uri(0) }, "position": position });
            answers.push(client.request(method, params)?);
        }
    }
    let mut published = client.published.clone();
    published.retain(|_, diagnostics| diagnostics.as_array().is_none_or(|list| !list.is_empty()));
    Ok((published, answers))
}

/// The saves that wait for a read to fail: a window without one proves nothing.
const WINDOW_SAVES_MAX: usize = 64;

fn read_failed(platform: &Platform) -> bool {
    let failures = [FaultKind::ReadError, FaultKind::ReadShort, FaultKind::FileMissing];
    platform.faults.fired().iter().any(|fault| failures.contains(&fault.kind))
}

/// Replays a seeded session while reads fail, closes the window and says that a file was saved, the one word a client
/// that watches nothing gives of the disk: from then on the server answers as one that never met a fault.
fn window_closes_whole(seed: Seed) -> Result<(), String> {
    let session = session_draw(seed, SESSION_STEPS);
    let last = session.last().map_or(ProjectState::initial(), |(_, state)| state.clone());
    let platform = platform_at(seed, &ProjectState::initial());
    let (client_platform, client_last) = (platform.clone(), last.clone());
    platform.faults.rates_set(WINDOW_FAULTS);
    // A read is a fault point only inside a trace session, which the server's threads inherit.
    let trace_session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let recovered = serve(&platform, move |client| {
        main_open(client, &ProjectState::initial())?;
        for (step, state) in &session {
            match step {
                Step::BodyEdit { file: 0 } | Step::LineInserted { file: 0 } => {
                    client.versions[0] += 1;
                    let document = json!({ "uri": uri(0), "version": client.versions[0] });
                    let changes = json!([{ "text": state.text(0) }]);
                    let params = json!({ "textDocument": document, "contentChanges": changes });
                    client.notify("textDocument/didChange", params)?;
                }
                Step::BodyEdit { file } | Step::LineInserted { file } => {
                    let path = Path::new(PROJECT[*file].path);
                    let written = client_platform.files.write(path, state.text(*file).as_bytes());
                    written.map_err(|error| format!("the editor's own write fails: {error}"))?;
                    let changes = json!({ "changes": [{ "uri": uri(*file), "type": FILE_CHANGED }] });
                    client.notify("workspace/didChangeWatchedFiles", changes)?;
                }
                Step::Request { file: 0, .. } => drop(client.step(step, state)?),
                // A document that is not open answers nothing.
                Step::Request { .. } => {}
            }
        }
        settled(client, &client_last)?;
        let save = json!({ "textDocument": { "uri": uri(0) } });
        // Few reads may have met no failure yet: each save reads the files again.
        for _ in 0..WINDOW_SAVES_MAX {
            if read_failed(&client_platform) {
                break;
            }
            client.notify("textDocument/didSave", save.clone())?;
            settled(client, &client_last)?;
        }
        client_platform.faults.rates_set(Faults::NONE);
        client.notify("textDocument/didSave", save)?;
        settled(client, &client_last)
    });
    trace_session.end();
    let recovered = recovered?;
    if !read_failed(&platform) {
        return Err("no read failed while the window was open, so the run proves nothing".to_owned());
    }
    let fresh_state = last.clone();
    let fresh = serve(&platform_at(seed, &last), move |client| {
        main_open(client, &fresh_state)?;
        settled(client, &fresh_state)
    })?;
    if recovered != fresh {
        return Err(format!("after the window the session gives {recovered:?}, a fresh database {fresh:?}"));
    }
    Ok(())
}

#[test]
fn session_after_a_window_of_faults_equals_a_fresh_database() {
    let test = SeededTest::new(
        "simulation",
        "session::session_after_a_window_of_faults_equals_a_fresh_database",
        WINDOW_SEEDS,
    );
    seeded_run_parallel(&test, window_closes_whole);
}
