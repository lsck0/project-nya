//! The language server's tests, one part per source file of `crates/lsp`, `projects` and `settled` beside them. A session drives
//! `cli::language_server` through `lsp_server::Connection::memory()`, in process, COMPILER_SPEC, LSP and the tool
//! surface: the whole script of the client's messages is queued, the server runs to `exit`, and every message it sent
//! is read back. Three tests spawn the built `nya lsp` through `NYA_BIN` over stdio, two of them running `nya query`
//! while it serves, which makes this target full tier. The sessions over the language server's corpus build their
//! projects with the bench inputs' functions, so a test and the bench it gates share one project.

mod answers;
mod completion;
mod document;
mod hints;
#[path = "../../benches/inputs.rs"]
#[allow(dead_code, reason = "the sessions build their projects with a few of the bench inputs' functions")]
mod inputs;
mod language_server;
#[path = "../process.rs"]
#[allow(dead_code, reason = "this target starts its processes itself, not through `cli::run`")]
mod process;
mod projects;
mod public_names;
mod rename;
mod settled;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use fuzz::checkout::{library_path, std_write};
use fuzz::session::{SESSION_LIBRARY_PATH, crash_absent_assert};
use harness::sim::{Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole, SimulatedEnvironment};
use lsp_server::{Connection, Message, Notification, Request};
use serde_json::{Value, json};

pub const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
pub const LIBRARY_PATH: &str = "/toolchain";
pub const SOURCE_PATH: &str = "/project/main.nl";
pub const SOURCE_URI: &str = "file:///project/main.nl";
pub const ROOT_URI: &str = "file:///project";
pub const EXIT_SUCCESS: u8 = 0;

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`.
pub fn platform_with_std(seed: Seed) -> Platform {
    platform_with_std_faulted(seed, Faults::NONE)
}

/// `platform_with_std` with `faults` injected at the simulated file system's probe points.
pub fn platform_with_std_faulted(seed: Seed, faults: Faults) -> Platform {
    let platform = Platform::simulated(seed, faults);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform
}

/// A simulated platform for `fuzz::session::Script`: three files of the checkout's `lib/` where its sessions expect it,
/// so few that the first completion reads the names of all, and `files`, by their paths under the project directory,
/// which a `build.nl` makes one, R-442.
pub fn script_platform(files: &[(&str, &str)]) -> Platform {
    let platform = script_platform_loose(files);
    let written = platform.files.write(Path::new("/project/build.nl"), b"scope build;\n");
    written.expect("the simulated file system writes");
    platform
}

/// `script_platform` without the `build.nl`, so that each file is a program of its own.
pub fn script_platform_loose(files: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for path in ["core.nl", "io.nl", "meta.nl"].map(library_path) {
        let bytes = RealFileSystem::new().read(&Path::new("lib").join(&path)).expect("a std file reads");
        let written = platform.files.write(&Path::new(SESSION_LIBRARY_PATH).join(&path), &bytes);
        written.expect("the simulated file system writes");
    }
    for (path, text) in files {
        let written = platform.files.write(&Path::new("/project").join(path), text.as_bytes());
        written.expect("the simulated file system writes");
    }
    platform
}

/// `nya <words> -format json` on `platform` with its console captured: the exit code and every JSON event.
pub fn cli_events(platform: &Platform, words: &[&str]) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap_or_else(|_| panic!("a JSON line: {line}")))
        .collect();
    (code, events)
}

/// `nya check -format json` over `source` written at `SOURCE_PATH`: the diagnostic events.
pub fn check_diagnostics(platform: &Platform, source: &str) -> Vec<Value> {
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let (_, events) = cli_events(platform, &["check", SOURCE_PATH]);
    events.into_iter().filter(|event| event["event"] == "diagnostic").collect()
}

/// The 0-based line and UTF-16 character of the `occurrence`th match of `needle` in `source`, plus `offset` bytes,
/// the position the LSP names. The sources are ASCII, so a byte is a character.
pub fn position(source: &str, needle: &str, occurrence: usize, offset: usize) -> (u32, u32) {
    let start = source
        .match_indices(needle)
        .nth(occurrence)
        .unwrap_or_else(|| panic!("`{needle}` occurs {} times", occurrence + 1))
        .0
        + offset;
    let before = &source[..start];
    let line = before.matches('\n').count();
    let character = start - before.rfind('\n').map_or(0, |newline| newline + 1);
    (u32::try_from(line).expect("a line fits u32"), u32::try_from(character).expect("a column fits u32"))
}

pub fn position_json(position: (u32, u32)) -> Value {
    json!({ "line": position.0, "character": position.1 })
}

/// A range's start as a 0-based line and character.
pub fn range_start(range: &Value) -> (u32, u32) {
    let line = range["start"]["line"].as_u64().expect("a range's start has a line");
    let character = range["start"]["character"].as_u64().expect("a range's start has a character");
    (u32::try_from(line).expect("a line fits u32"), u32::try_from(character).expect("a character fits u32"))
}

/// The byte offset of a 0-based line and character in ASCII `text`.
fn offset_of(text: &str, line: u64, character: u64) -> usize {
    let line_start: usize =
        text.split_inclusive('\n').take(usize::try_from(line).expect("a line fits usize")).map(str::len).sum();
    line_start + usize::try_from(character).expect("a character fits usize")
}

/// `text` with the LSP `TextEdit`s applied, each range read against the original text.
pub fn edits_apply(text: &str, edits: &[Value]) -> String {
    let mut spans: Vec<(usize, usize, String)> = edits
        .iter()
        .map(|edit| {
            let range = &edit["range"];
            let start = offset_of(
                text,
                range["start"]["line"].as_u64().expect("a line"),
                range["start"]["character"].as_u64().expect("a character"),
            );
            let end = offset_of(
                text,
                range["end"]["line"].as_u64().expect("a line"),
                range["end"]["character"].as_u64().expect("a character"),
            );
            (start, end, edit["newText"].as_str().expect("an edit's new text").to_owned())
        })
        .collect();
    spans.sort_by_key(|span| std::cmp::Reverse(span.0));
    let mut result = text.to_owned();
    for (start, end, replacement) in spans {
        result.replace_range(start..end, &replacement);
    }
    result
}

/// What a session received: the responses by request id and the notifications in order.
pub struct Transcript {
    pub responses: BTreeMap<i32, Value>,
    pub notifications: Vec<Value>,
}

impl Transcript {
    /// The `result` of the response to request `id`, which must have succeeded.
    pub fn result(&self, id: i32) -> &Value {
        let response = self.responses.get(&id).unwrap_or_else(|| panic!("no response to request {id}"));
        assert!(response.get("error").is_none(), "request {id} failed: {response}");
        &response["result"]
    }

    /// The diagnostics of the last `textDocument/publishDiagnostics` for `uri`.
    pub fn diagnostics_last(&self, uri: &str) -> Vec<Value> {
        let published = self
            .notifications
            .iter()
            .rfind(|notification| {
                notification["method"] == "textDocument/publishDiagnostics" && notification["params"]["uri"] == uri
            })
            .unwrap_or_else(|| panic!("no diagnostics were published for {uri}"));
        published["params"]["diagnostics"].as_array().expect("published diagnostics are an array").clone()
    }
}

/// A scripted client: `initialize` and `initialized` first, then what the test adds, then `shutdown` and `exit`. It
/// answers no request of the server's, so a server request is read back and dropped.
pub struct Session {
    messages: Vec<Message>,
    next_id: i32,
}

pub const INITIALIZE_ID: i32 = 0;

impl Session {
    pub fn start() -> Self {
        let mut session = Self { messages: Vec::new(), next_id: INITIALIZE_ID };
        session.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": ROOT_URI,
                "workspaceFolders": [{ "uri": ROOT_URI, "name": "project" }],
                "capabilities": {},
            }),
        );
        session.notify("initialized", json!({}));
        session
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.messages.push(Message::Notification(Notification { method: method.to_owned(), params }));
    }

    /// Queues a request and returns its id.
    pub fn request(&mut self, method: &str, params: Value) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        self.messages.push(Message::Request(Request { id: id.into(), method: method.to_owned(), params }));
        id
    }

    pub fn open(&mut self, uri: &str, text: &str) {
        let document = json!({ "uri": uri, "languageId": "nya", "version": 1, "text": text });
        self.notify("textDocument/didOpen", json!({ "textDocument": document }));
    }

    /// Replaces the whole text of `uri`, a change without a range.
    pub fn change(&mut self, uri: &str, version: i32, text: &str) {
        let params = json!({
            "textDocument": { "uri": uri, "version": version },
            "contentChanges": [{ "text": text }],
        });
        self.notify("textDocument/didChange", params);
    }

    /// A request about one position of `uri`, with `extra` merged into its parameters.
    pub fn at(&mut self, method: &str, uri: &str, position: (u32, u32), extra: Value) -> i32 {
        let mut params = json!({ "textDocument": { "uri": uri }, "position": position_json(position) });
        if let (Some(params), Value::Object(extra)) = (params.as_object_mut(), extra) {
            params.extend(extra);
        }
        self.request(method, params)
    }

    /// Runs the server over the queued script to `exit` and reads back everything it sent.
    pub fn run(mut self, platform: &Platform) -> Transcript {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        let (server, client) = Connection::memory();
        for message in self.messages {
            client.sender.send(message).expect("the server's end is open while the script is queued");
        }
        let Connection { sender, receiver } = client;
        drop(sender);
        let exit_code = cli::language_server(server, platform);
        let mut responses = BTreeMap::new();
        let mut notifications = Vec::new();
        for message in receiver.try_iter() {
            match message {
                Message::Response(response) => {
                    let id: i32 = response.id.to_string().parse().expect("the client's ids are numbers");
                    responses.insert(id, serde_json::to_value(&response).expect("a response serializes"));
                }
                Message::Notification(notification) => {
                    notifications.push(serde_json::to_value(&notification).expect("a notification serializes"));
                }
                Message::Request(_) => {}
            }
        }
        crash_absent_assert(platform);
        assert_eq!(exit_code, EXIT_SUCCESS, "the server exits 0 after shutdown and exit, R-337");
        Transcript { responses, notifications }
    }
}
