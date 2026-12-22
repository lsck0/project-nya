//! The editor sessions of R-003's and R-381's gate tests, included by `tests/incremental.rs` and `tests/simulation/`:
//! a simulated platform holding the checkout's `std/`, `nya check -format json` with its trace, and a scripted client
//! of `cli::language_server` over `lsp_server::Connection::memory()`. The client opens every file of the program,
//! `main.nl` first, then the project's other files and std's, each with the text the platform holds, and waits for the
//! diagnostics published for each, R-005, so no file is left to the server's priority one, COMPILER_SPEC, LSP and the
//! tool surface. It sends each change only once the server published the diagnostics of the version before, so every
//! revision runs to its end before the next begins, and the queries one edit executes are those of the session ending
//! after it less those of the session ending before it, counted from the trace's query spans, COMPILER_SPEC, Tracing.
//! That an open repeating a file's loaded text cancels no running query waits on the designer, TODO.md, Questions.

#![allow(dead_code, reason = "each target including this file uses a part of it")]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use harness::jobs::{ThreadExecutor, map};
use harness::log::Level;
use harness::sim::{
    Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedClock, SimulatedConsole, SimulatedEnvironment,
};
use harness::trace::{SessionOptions, session_begin};
use lsp_server::{Connection, Message, Notification, Request};
use serde_json::{Value, json};

pub const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
const PROJECT_PATH: &str = "/project";
const PROJECT_URI: &str = "file:///project";
const SOURCE_EXTENSION: &str = "nl";
pub const MAIN_PATH: &str = "/project/main.nl";
pub const MAIN_URI: &str = "file:///project/main.nl";
pub const TRACE_PATH: &str = "/project/out/trace.json";
/// The server and the client of one session, each on a thread of its own: both block on their ends of the connection,
/// so they are the transport's two threads, while the server's own jobs run on the `SimulatedExecutor` of the
/// platform's seed, as `cli::run`'s do. The client sends each message only once the answer before it arrived, so the
/// messages' order is fixed and a seed replays its session.
const SESSION_THREADS: usize = 2;
const INITIALIZE_ID: i32 = 0;
const SHUTDOWN_ID: i32 = 1;
const HOVER_FIRST_ID: i32 = 2;
/// The queries of COMPILER_SPEC's query table, Pipeline and data structures, each counted by its span begins.
pub const QUERIES: &[&str] = &[
    "file_parse",
    "file_summary",
    "file_diagnostics",
    "declaration_syntax",
    "signature_syntax",
    "scope_declarations",
    "import_graph",
    "precedence_table",
    "expression_fold",
    "declaration_signature",
    "constant_value",
    "type_layout",
    "body_check",
    "expansion",
    "macro_code",
    "call_graph",
    "tagged",
    "build_loop",
    "function_code",
    "shader_code",
];
/// What a body edit executes in a file of `declarations` declarations, per query of `QUERIES` but `function_code`, by
/// R-381's live invariant: nothing outside the edited body's instance, no whole-program query, its `signature_syntax`,
/// `expression_fold` and `body_check` once each, and its file's per-file queries, `file_parse`, `file_summary` and
/// `file_diagnostics` once each, the last adding each declaration's start to the changed body's diagnostics, and every
/// `declaration_syntax`; PROJECT_SPEC, Decisions. Whether a body edit's `function_code` counts in `nya lsp`, whose
/// check-only path lowers nothing, waits on the designer, TODO.md, Questions.
pub fn body_edit_executions(declarations: i64) -> BTreeMap<&'static str, i64> {
    let once = ["file_parse", "file_summary", "file_diagnostics", "signature_syntax", "expression_fold", "body_check"];
    QUERIES
        .iter()
        .filter(|&&query| query != "function_code")
        .map(|&query| match query {
            "declaration_syntax" => (query, declarations),
            _ if once.contains(&query) => (query, 1),
            _ => (query, 0),
        })
        .collect()
}

/// A declaration's queries past `declaration_syntax`, none of which an inserted line above it executes, R-381.
pub const PAST_DECLARATION_SYNTAX: &[&str] = &[
    "signature_syntax",
    "expression_fold",
    "declaration_signature",
    "constant_value",
    "body_check",
    "expansion",
    "function_code",
];

/// A diagnostic as `nya check` and the language server both report it: its code, its message and its primary line
/// counted from 1.
pub type Reported = (String, String, u64);

/// A simulated platform of `seed` holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names, and `files`.
pub fn platform_with(seed: Seed, files: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(seed, Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    let checkout = RealFileSystem::new();
    for path in checkout.read_dir(Path::new(STD_SOURCE_DIRECTORY)).expect("std/ lists") {
        let name = path.file_name().expect("a std file has a name");
        let bytes = checkout.read(&path).expect("a std file reads");
        platform.files.write(&Path::new(STD_PATH).join(name), &bytes).expect("the simulated file system writes");
    }
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

fn text_of(value: &Value) -> String {
    value.as_str().expect("a code and a message are strings").to_owned()
}

/// The events of a Chrome trace.
fn trace_events_parse(trace: &[u8]) -> Vec<Value> {
    let trace: Value = serde_json::from_slice(trace).expect("the trace is JSON");
    trace["traceEvents"].as_array().expect("the trace has a traceEvents array").clone()
}

/// How often a span named `name` began in `events`.
pub fn span_count(events: &[Value], name: &str) -> usize {
    events.iter().filter(|event| event["ph"] == "B" && event["name"] == name).count()
}

/// How often each query of `QUERIES` executed in `events`.
pub fn executions(events: &[Value]) -> BTreeMap<&'static str, usize> {
    QUERIES.iter().map(|&query| (query, span_count(events, query))).collect()
}

/// The executions of `queries` that `after` added to `before`, signed, so a server executing fewer shows as a count
/// below 0.
pub fn executions_added(before: &[Value], after: &[Value], queries: &[&'static str]) -> BTreeMap<&'static str, i64> {
    let count = |events: &[Value], query: &str| i64::try_from(span_count(events, query)).expect("a count fits i64");
    queries.iter().map(|&query| (query, count(after, query) - count(before, query))).collect()
}

/// `nya check -format json` over `path` with `flags` and the trace on: its exit code, its diagnostics and the trace's
/// events.
pub fn check_run(platform: &Platform, path: &str, flags: &[&str]) -> (u8, Vec<Reported>, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> =
        ["check", path, "-format", "json", "-compiler_trace", TRACE_PATH].map(str::to_owned).to_vec();
    arguments.extend(flags.iter().map(|flag| (*flag).to_owned()));
    let code = cli::run(&arguments, &platform);
    let reported = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .map(|event| {
            let spans = event["spans"].as_array().expect("a diagnostic lists its spans");
            let primary = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
            (text_of(&event["code"]), text_of(&event["message"]), primary["line"].as_u64().expect("a span has a line"))
        })
        .collect();
    let trace = platform.files.read(Path::new(TRACE_PATH)).expect("the run writes its trace");
    (code, reported, trace_events_parse(&trace))
}

/// What one session left: the server's exit code, the last diagnostics published for `main.nl` per document version,
/// each hover's response in order, and the trace's events.
pub struct Session {
    pub code: u8,
    pub published: BTreeMap<u64, Vec<Reported>>,
    pub hovers: Vec<Value>,
    pub events: Vec<Value>,
}

/// What the client does: open `main.nl` as `opened` and each of `others`, a URI and its text, change `main.nl` to each
/// of `changes` in turn, versions 2 on, then ask a hover at each of `hovers`, 0-based line and character, and shut
/// down.
struct Script {
    opened: String,
    others: Vec<(String, String)>,
    changes: Vec<String>,
    hovers: Vec<(u32, u32)>,
}

/// What the client received.
#[derive(Default)]
struct Transcript {
    published: BTreeMap<u64, Vec<Reported>>,
    hovers: Vec<Value>,
}

enum Side {
    Server(Connection, Platform),
    Client(Connection, Script),
}

enum Ended {
    Server(u8),
    Client(Transcript),
}

/// The server of `cli::language_server` on `platform` and the scripted client, each a job of a two-thread executor,
/// inside one trace session; the server schedules its own jobs on the `SimulatedExecutor` of `platform`'s seed.
pub fn lsp_session(platform: &Platform, opened: &str, changes: &[String], hovers: &[(u32, u32)]) -> Session {
    let others = program_files(platform)
        .into_iter()
        .map(|path| {
            let bytes = platform.files.read(&path).expect("a program file reads");
            let text = String::from_utf8(bytes).expect("a program file is UTF-8");
            (format!("file://{}", path.display()), text)
        })
        .collect();
    let script = Script { opened: opened.to_owned(), others, changes: changes.to_vec(), hovers: hovers.to_vec() };
    let (server, client) = Connection::memory();
    let trace = session_begin(SessionOptions {
        clock: Arc::new(SimulatedClock::new()),
        fault_probe: None,
        log_level: Level::Error,
    });
    let sides = vec![Side::Server(server, platform.clone()), Side::Client(client, script)];
    let ended = map(
        &ThreadExecutor::new(SESSION_THREADS),
        sides,
        Arc::new(|side| match side {
            Side::Server(connection, platform) => Ended::Server(cli::language_server(connection, &platform)),
            Side::Client(connection, script) => Ended::Client(client_run(&connection, &script)),
        }),
    );
    let events = trace_events_parse(trace.end().chrome_json().as_bytes());
    let mut session = Session { code: u8::MAX, published: BTreeMap::new(), hovers: Vec::new(), events };
    for side in ended {
        match side.unwrap_or_else(|crash| panic!("a session job crashed: {}", crash.message)) {
            Ended::Server(code) => session.code = code,
            Ended::Client(transcript) => {
                session.published = transcript.published;
                session.hovers = transcript.hovers;
            }
        }
    }
    session
}

/// The program's files besides `main.nl`: the project's other sources, then std's, each sorted by path.
fn program_files(platform: &Platform) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for directory in [PROJECT_PATH, STD_PATH] {
        let entries = platform.files.read_dir(Path::new(directory)).expect("the program's directories list");
        files.extend(entries.into_iter().filter(|path| {
            path.extension().is_some_and(|extension| extension == SOURCE_EXTENSION) && path != Path::new(MAIN_PATH)
        }));
    }
    files
}

fn notification(method: &str, params: Value) -> Message {
    Message::Notification(Notification { method: method.to_owned(), params })
}

fn request(id: i32, method: &str, params: Value) -> Message {
    Message::Request(Request { id: id.into(), method: method.to_owned(), params })
}

/// Runs `script` against the server, each step waiting for the answer to the one before; it ends early when the
/// server's end closes.
fn client_run(connection: &Connection, script: &Script) -> Transcript {
    let mut transcript = Transcript::default();
    let initialize = json!({ "processId": null, "rootUri": PROJECT_URI, "capabilities": {} });
    if !exchange(connection, &mut transcript, request(INITIALIZE_ID, "initialize", initialize), Awaited::Response) {
        return transcript;
    }
    if connection.sender.send(notification("initialized", json!({}))).is_err() {
        return transcript;
    }
    let document = json!({ "uri": MAIN_URI, "languageId": "nya", "version": 1, "text": script.opened });
    let open = notification("textDocument/didOpen", json!({ "textDocument": document }));
    if !exchange(connection, &mut transcript, open, Awaited::Published(MAIN_URI, 1)) {
        return transcript;
    }
    for (uri, text) in &script.others {
        let document = json!({ "uri": uri, "languageId": "nya", "version": 1, "text": text });
        let open = notification("textDocument/didOpen", json!({ "textDocument": document }));
        if !exchange(connection, &mut transcript, open, Awaited::Published(uri, 1)) {
            return transcript;
        }
    }
    for (version, text) in (2..).zip(&script.changes) {
        let params = json!({
            "textDocument": { "uri": MAIN_URI, "version": version },
            "contentChanges": [{ "text": text }],
        });
        let change = notification("textDocument/didChange", params);
        if !exchange(connection, &mut transcript, change, Awaited::Published(MAIN_URI, version)) {
            return transcript;
        }
    }
    for (id, (line, character)) in (HOVER_FIRST_ID..).zip(&script.hovers) {
        let params = json!({
            "textDocument": { "uri": MAIN_URI },
            "position": { "line": line, "character": character },
        });
        if !exchange(connection, &mut transcript, request(id, "textDocument/hover", params), Awaited::Response) {
            return transcript;
        }
    }
    if exchange(connection, &mut transcript, request(SHUTDOWN_ID, "shutdown", Value::Null), Awaited::Response) {
        // The server ends at `exit`; a closed end here only means it ended first.
        let _sent = connection.sender.send(notification("exit", Value::Null));
    }
    transcript
}

/// What a step waits for: the response to its request, or the diagnostics published for a version of a file, by its
/// URI.
#[derive(Clone, Copy)]
enum Awaited<'a> {
    Response,
    Published(&'a str, u64),
}

/// Sends `message` and reads until what it awaits arrives, recording every publish for `main.nl` and a hover's whole
/// response, a publish naming no version counted as the awaited one; false once the server's end closed.
fn exchange(connection: &Connection, transcript: &mut Transcript, message: Message, awaited: Awaited<'_>) -> bool {
    let id = match &message {
        Message::Request(request) => Some(request.id.clone()),
        _ => None,
    };
    let hover = matches!(&message, Message::Request(request) if request.method == "textDocument/hover");
    if connection.sender.send(message).is_err() {
        return false;
    }
    while let Ok(received) = connection.receiver.recv() {
        match (received, awaited) {
            (Message::Response(response), Awaited::Response) if Some(&response.id) == id.as_ref() => {
                if hover {
                    transcript.hovers.push(serde_json::to_value(&response).expect("a response serializes"));
                }
                return true;
            }
            (Message::Notification(notification), _) if notification.method == "textDocument/publishDiagnostics" => {
                let uri = notification.params["uri"].as_str().expect("a publish names its document");
                let named = notification.params["version"].as_u64();
                let version = match (named, awaited) {
                    (Some(version), _) => version,
                    (None, Awaited::Published(awaited_uri, version)) if awaited_uri == uri => version,
                    (None, _) => continue,
                };
                if uri == MAIN_URI {
                    transcript.published.insert(version, published_parse(&notification.params));
                }
                if let Awaited::Published(awaited_uri, awaited_version) = awaited
                    && (awaited_uri, awaited_version) == (uri, version)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn published_parse(params: &Value) -> Vec<Reported> {
    let diagnostics = params["diagnostics"].as_array().expect("a publish lists its diagnostics");
    diagnostics
        .iter()
        .map(|diagnostic| {
            let line = diagnostic["range"]["start"]["line"].as_u64().expect("a diagnostic has a start line");
            (text_of(&diagnostic["code"]), text_of(&diagnostic["message"]), line + 1)
        })
        .collect()
}
