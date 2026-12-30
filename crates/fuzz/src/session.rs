//! A scripted client of the language server, R-005: the messages of one session sent whole, the server's answers read
//! once it ended, on the calling thread, so a script and a seed replay it. The client counts positions itself, in
//! UTF-16, so the server's conversion is held to a second one.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use harness::crash::{CRASH_DIRECTORY, CrashContext};
use harness::jobs::SimulatedExecutor;
use harness::sim::{Platform, Seed};
use lsp::language_server::{Settings, serve};
use lsp_server::{Connection, Message, Notification, Request, Response};
use serde_json::{Value, json};

use crate::checkout::SHADER_COMPILER;

/// Where a session's platform holds the checkout's `std/`.
pub const SESSION_STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
pub const SESSION_LIBRARY_PATH: &str = "/toolchain";
const SESSION_PROJECT_PATH: &str = "/project";
const INITIALIZE_ID: i32 = 0;
/// The panic's words in a published diagnostic and in a refused request, which no session may hold.
const CRASH_MESSAGE: &str = "internal error";

/// The messages of one session, `initialize` and `initialized` first.
pub struct Script {
    messages: Vec<Message>,
    request_next: i32,
}

impl Script {
    /// A client without a capability, so it counts in UTF-16.
    pub fn new() -> Self {
        Self::with_capabilities(json!({}))
    }

    pub fn with_capabilities(capabilities: Value) -> Self {
        let mut script = Self { messages: Vec::new(), request_next: INITIALIZE_ID };
        script.request("initialize", json!({ "processId": null, "rootUri": null, "capabilities": capabilities }));
        script.notify("initialized", json!({}));
        script
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.messages.push(Notification { method: method.to_owned(), params }.into());
    }

    /// How many requests it holds, `initialize` among them, whose ids count them.
    pub fn request_count(&self) -> i32 {
        self.request_next
    }

    /// Adds a request and returns its id.
    pub fn request(&mut self, method: &str, params: Value) -> i32 {
        let id = self.request_next;
        self.request_next += 1;
        self.messages.push(Request { id: id.into(), method: method.to_owned(), params }.into());
        id
    }

    pub fn open(&mut self, uri: &str, version: i32, text: &str) {
        let document = json!({ "uri": uri, "languageId": "nya", "version": version, "text": text });
        self.notify("textDocument/didOpen", json!({ "textDocument": document }));
    }

    pub fn close(&mut self, uri: &str) {
        self.notify("textDocument/didClose", json!({ "textDocument": { "uri": uri } }));
    }

    /// Changes a document from `before` to `after` by the one ranged change between them.
    pub fn edit(&mut self, uri: &str, version: i32, before: &str, after: &str) {
        let changes = json!([change_between(before, after)]);
        let document = json!({ "uri": uri, "version": version });
        self.notify("textDocument/didChange", json!({ "textDocument": document, "contentChanges": changes }));
    }

    pub fn formatting(&mut self, uri: &str) -> i32 {
        let options = json!({ "tabSize": 4, "insertSpaces": true });
        self.request("textDocument/formatting", json!({ "textDocument": { "uri": uri }, "options": options }))
    }

    pub fn symbols(&mut self, uri: &str) -> i32 {
        self.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": uri } }))
    }

    /// The code actions over the whole document.
    pub fn actions(&mut self, uri: &str) -> i32 {
        let range = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": u32::MAX, "character": 0 } });
        let context = json!({ "diagnostics": [] });
        let params = json!({ "textDocument": { "uri": uri }, "range": range, "context": context });
        self.request("textDocument/codeAction", params)
    }

    /// The inlay hints of the whole document.
    pub fn hints(&mut self, uri: &str) -> i32 {
        let range = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": u32::MAX, "character": 0 } });
        self.request("textDocument/inlayHint", json!({ "textDocument": { "uri": uri }, "range": range }))
    }

    /// Signature help at the byte `at` of `text`, the document's last.
    pub fn signature_help(&mut self, uri: &str, text: &str, at: usize) -> i32 {
        self.request("textDocument/signatureHelp", document_place(uri, text, at))
    }

    /// The rename of what stands at a `document_place`.
    pub fn rename(&mut self, mut place: Value, new_name: &str) -> i32 {
        place["newName"] = json!(new_name);
        self.request("textDocument/rename", place)
    }

    /// The semantic tokens of the whole document.
    pub fn semantic_tokens(&mut self, uri: &str) -> i32 {
        self.request("textDocument/semanticTokens/full", json!({ "textDocument": { "uri": uri } }))
    }

    pub fn hover(&mut self, uri: &str, text: &str, at: usize) -> i32 {
        self.request("textDocument/hover", document_place(uri, text, at))
    }

    /// Asks for hover, completion, definition and references at the byte `at` of `text`, the document's last.
    pub fn place(&mut self, uri: &str, text: &str, at: usize) -> [i32; 4] {
        ["hover", "completion", "definition", "references"].map(|asked| {
            let mut params = document_place(uri, text, at);
            if asked == "references" {
                params["context"] = json!({ "includeDeclaration": true });
            }
            self.request(&format!("textDocument/{asked}"), params)
        })
    }

    /// The session to its `shutdown` and `exit` as `nya lsp` reads it from its standard input.
    pub fn frames(mut self) -> Vec<u8> {
        self.end();
        let mut frames = Vec::new();
        for message in &self.messages {
            message.write(&mut frames).expect("a vector takes every byte");
        }
        frames
    }

    fn end(&mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
    }

    /// Runs the session to its `shutdown` and `exit`, the server's jobs in the order `seed` draws. Panics when the
    /// server left a crash report, a broken live invariant's among them.
    pub fn run(self, platform: &Platform, seed: Seed) -> Transcript {
        let transcript = self.run_crashing(platform, seed);
        crash_absent_assert(platform);
        transcript
    }

    /// `run` for a session whose jobs are made to crash.
    pub fn run_crashing(mut self, platform: &Platform, seed: Seed) -> Transcript {
        self.end();
        let (server, client) = Connection::memory();
        for message in self.messages {
            if client.sender.send(message).is_err() {
                panic!("the server's end is open until it runs");
            }
        }
        let settings = Settings {
            library_checkout: PathBuf::from(SESSION_LIBRARY_PATH),
            libraries: BTreeSet::new(),
            shader_compiler: SHADER_COMPILER,
            context: CrashContext {
                compiler_version: String::new(),
                command: vec!["lsp".to_owned()],
                seed,
                root: PathBuf::from(SESSION_PROJECT_PATH),
            },
            version: String::new(),
        };
        let code = serve(server, platform, &(Arc::new(SimulatedExecutor::new(seed)) as _), settings);
        Transcript { code, messages: client.receiver.iter().collect() }
    }
}

/// Panics with the first crash report a server left under the current directory of `platform`. The server goes on after
/// a crash, a broken live invariant among them, and only the report tells of it, so whoever runs a session calls this
/// once it has ended.
#[track_caller]
pub fn crash_absent_assert(platform: &Platform) {
    let directory = platform.environment.current_directory().unwrap_or_default().join(CRASH_DIRECTORY);
    let reports = platform.files.read_dir(&directory).unwrap_or_default();
    let Some(report) = reports.first() else { return };
    let read = platform.files.read(report);
    let text = read.map_or_else(|error| error.to_string(), |text| String::from_utf8_lossy(&text).into_owned());
    panic!("the server crashed: {text}");
}

impl Default for Script {
    fn default() -> Self {
        Self::new()
    }
}

/// What the server sent, in order, and its exit code.
pub struct Transcript {
    pub code: u8,
    pub messages: Vec<Message>,
}

impl Transcript {
    /// The parameters of every publish, in order.
    pub fn publishes(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.messages.iter().filter_map(|message| match message {
            Message::Notification(sent) if sent.method == "textDocument/publishDiagnostics" => Some(&sent.params),
            _ => None,
        })
    }

    /// The diagnostics the client shows for `uri` at the end.
    pub fn diagnostics(&self, uri: &str) -> Vec<Value> {
        let last = self.publishes().rfind(|params| params["uri"] == uri);
        last.and_then(|params| params["diagnostics"].as_array()).cloned().unwrap_or_default()
    }

    /// The id of each answer, in order.
    pub fn answered(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for message in &self.messages {
            if let Message::Response(response) = message {
                ids.push(response.id.to_string());
            }
        }
        ids
    }

    /// The answer to request `id`, its error's message for one refused.
    pub fn response(&self, id: i32) -> Result<&Value, &str> {
        let id = id.into();
        let response = self.messages.iter().find_map(|message| match message {
            Message::Response(Response { id: answered, response_result }) if *answered == id => Some(response_result),
            _ => None,
        });
        match response {
            Some(response) => response.as_ref().map_err(|error| error.message.as_str()),
            None => panic!("request {id} has no answer"),
        }
    }

    /// The answer to request `id`; a request without a result panics with its error.
    pub fn result(&self, id: i32) -> &Value {
        self.response(id).unwrap_or_else(|error| panic!("request {id} has no result: {error}"))
    }

    /// Panics when a job of the session panicked.
    pub fn crash_free(&self) {
        for message in &self.messages {
            let text = match message {
                Message::Notification(sent) => sent.params.to_string(),
                Message::Response(response) => format!("{:?}", response.response_result.as_ref().err()),
                Message::Request(_) => continue,
            };
            assert!(!text.contains(CRASH_MESSAGE), "the server met a panic: {text}");
        }
        assert_eq!(self.code, 0, "a session that shut down ends with 0");
    }
}

/// Whether a position names the byte `at`: none lies inside a character or between a `\r` and its `\n`.
fn boundary(text: &str, at: usize) -> bool {
    text.is_char_boundary(at) && !(text[..at].ends_with('\r') && text[at..].starts_with('\n'))
}

/// The ranged change that turns `before` into `after`: what differs between their common start and end, widened to
/// whole characters and whole line ends, since no position lies inside either.
pub fn change_between(before: &str, after: &str) -> Value {
    let (old, new) = (before.as_bytes(), after.as_bytes());
    let mut start = old.iter().zip(new).take_while(|(left, right)| left == right).count();
    while !(boundary(before, start) && boundary(after, start)) {
        start -= 1;
    }
    let room = old.len().min(new.len()) - start;
    let mut end = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(left, right)| left == right).count();
    while !(boundary(before, old.len() - end) && boundary(after, new.len() - end)) {
        end -= 1;
    }
    let range = json!({ "start": position(before, start), "end": position(before, old.len() - end) });
    json!({ "range": range, "text": &after[start..new.len() - end] })
}

/// The byte `at` of `text`, a document's last, as a request names it.
pub fn document_place(uri: &str, text: &str, at: usize) -> Value {
    json!({ "textDocument": { "uri": uri }, "position": position(text, at) })
}

/// The position of a byte in UTF-16, by a walk over every character before it.
pub fn position(text: &str, at: usize) -> Value {
    let (mut line, mut character) = (0u32, 0usize);
    let mut characters = text[..at].chars().peekable();
    while let Some(next) = characters.next() {
        if next == '\n' || (next == '\r' && characters.peek() != Some(&'\n')) {
            (line, character) = (line + 1, 0);
        } else {
            character += next.len_utf16();
        }
    }
    json!({ "line": line, "character": character })
}

/// `edits`, `TextEdit`s none of which overlap, applied to `text`.
pub fn edits_apply(text: &str, edits: &Value) -> String {
    let byte_at = |wanted: &Value| {
        let mut places = (0..=text.len()).filter(|&at| boundary(text, at));
        places
            .find(|&at| position(text, at) == *wanted)
            .unwrap_or_else(|| panic!("{wanted} is no position of {text:?}"))
    };
    let mut replaced: Vec<(usize, usize, &str)> = edits
        .as_array()
        .into_iter()
        .flatten()
        .map(|edit| {
            let range = &edit["range"];
            (byte_at(&range["start"]), byte_at(&range["end"]), edit["newText"].as_str().unwrap_or_default())
        })
        .collect();
    replaced.sort();
    let mut applied = text.to_owned();
    for (start, end, new) in replaced.into_iter().rev() {
        applied.replace_range(start..end, new);
    }
    applied
}
