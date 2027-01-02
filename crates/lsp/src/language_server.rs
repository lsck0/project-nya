//! The language server, R-005, COMPILER_SPEC, LSP and the tool surface: diagnostics of the open files and of what they
//! import, formatting, document symbols, the edits of a diagnostic as code actions, R-141, hover, completion,
//! definition and references, over the database `nya check` reads and the answers `nya query` gives,
//! `frontend::query`, so each pair says the same, R-081, R-351.
//!
//! The server holds one `Program` per open file, what `nya check` on that file loads, with the open documents' texts
//! over the files on disk; one serves every open file of its project that it reaches, R-442. A message is handled on
//! one thread, which alone writes the databases, and gives back jobs, each a reader over a database clone of its own:
//! the checks that publish diagnostics, and the requests. A write unwinds the readers of the revision before it,
//! `ReadStop::Edited`, and `$/cancelRequest` one reader. An edit writes the changed text alone; the program's imports
//! are followed again over the same database only when a file names others, when one that an import names appeared, or
//! when one it held went.
//!
//! Something a later phase brings, `harness::not_supported`, is one error where the server met it, and a panic one
//! error naming its crash report, so an open file never ends the session.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Read as _};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use frontend::check::PRELUDE_FILE;
use frontend::completion::{Outside, OutsideScope};
use frontend::database::{
    Database, FileHead, ReadStop, ReadToken, ScopeTarget, ShaderCompiler, SourceFile, SourceText,
};
use frontend::diagnostic::{self, Applicability, Code, Diagnostic, FileId, Severity};
use frontend::editor::HintKinds;
use frontend::format::tree_format;
use frontend::importers::{
    CanonicalFile, CanonicalFiles, ImportRoot, Importer, ImporterSearch, LinkFollowed, RootsAsked, SearchEnd,
    StopCheck, UnreadPlace, canonical_or_written, file_named_twice, import_roots, importer_find,
};
use frontend::laws::{FrontendState, LawRead, labels_check};
use frontend::loader::{self, ImportPath, Layout, Library, Loaded, LoadedFile};
use frontend::project::{BUILD_FILE, FilePlace, Projects, SourcesUnread, is_project_mark};
use frontend::syntax::{NodeIndex, NodeKind, SyntaxTree, name_joined, parse};
use frontend::{query, rename};
use harness::crash::{self, Crash, CrashContext, CrashesReported};
use harness::invariant::{Broken, Law, LawCheck, MEMORY_LAWS, Sample};
use harness::jobs::{Executor, Job, Spawner, lock};
use harness::log::Level;
use harness::meter::{Exemption, Owner, exempt_enter, owner_enter};
use harness::sim::{FileSystem, Platform};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    ClientCapabilities, CodeAction, CodeActionKind, CodeActionOptions, CodeActionProviderCapability, CompletionOptions,
    DiagnosticRelatedInformation, DiagnosticSeverity, DidChangeTextDocumentParams, DidOpenTextDocumentParams,
    DocumentSymbol, DocumentSymbolResponse, HoverProviderCapability, Location, MarkupKind, NumberOrString, OneOf,
    PublishDiagnosticsParams, RenameOptions, SaveOptions, SemanticTokensFullOptions, SemanticTokensOptions,
    SemanticTokensServerCapabilities, ServerCapabilities, SignatureHelpOptions, SymbolInformation, SymbolKind,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions,
    TextDocumentSyncSaveOptions, TextEdit, Uri, WorkDoneProgressOptions, WorkspaceEdit, notification, request,
};
use serde_json::{Map, Value, json};

use crate::answers::{self, OpenDocument, Places};
use crate::completion::{self, UnknownName};
use crate::document::{Document, Documents, Encoding, Lines, Overlay, path_uri, uri_path};
use crate::hints;
use crate::public_names::{self, Filling, PublicNames};

const EXIT_SUCCESS: u8 = 0;
/// How often a read that another job's crash ended is asked again.
const READS_MAX: usize = 8;
const ECHO_MESSAGE: &str =
    "not checked: the compiler crashed on something it uses, whose own file names the crash report";
/// `exit` or the input's end before `shutdown`, as the protocol asks.
const EXIT_WITHOUT_SHUTDOWN: u8 = 1;
const EXIT_INTERNAL: u8 = 4;

/// The id of the one request the server sends, which registers its file watcher.
const WATCH_REGISTRATION_ID: &str = "nya/watch";
const HINT_REFRESH_ID: &str = "nya/hints";
const WATCH_GLOB: &str = "**/*.nl";
const HOME_VARIABLE: &str = "HOME";
/// The `source` of every diagnostic, which an editor shows beside its code.
const DIAGNOSTIC_SOURCE: &str = "nya";
/// The most characters of a source text a code action's title quotes.
const TITLE_TEXT_CHARACTERS_MAX: usize = 40;

// ----------------------------------------------------------------------------------------------------------- frames

/// The largest message the server takes. A document past it is no source a person edits, and a length past it no
/// frame's.
const FRAME_BYTES_MAX: u64 = 256 << 20;
/// The longest line of a frame's header; the protocol's two are under a hundred bytes.
const HEADER_LINE_BYTES_MAX: u64 = 4096;
const LENGTH_HEADER: &str = "content-length";

/// What `frame_read` read, `End` where the input ends. `Refused` is a whole frame whose content is no message, or one
/// that was skipped for want of memory: `answer` is the frame that answers it, and the next one can still be read.
/// `closes` tells the server in its place that the document closed whose text or change was skipped, `DOCUMENT_SKIPPED`,
/// since a later edit of a range would land in the wrong place of the text from before.
#[derive(Debug)]
pub enum Frame {
    Message(Message),
    Refused { answer: Vec<u8>, closes: Option<Message> },
    End,
}

/// Reads one frame of the protocol. `lsp_server::Message::read` allocates whatever length the header names and ends
/// the session at a content that is no message; this reads what is there, up to `FRAME_BYTES_MAX`, and answers such a
/// content, COMPILER_SPEC, LSP and the tool surface, and skips one the machine has no memory for, `frame_skip`. An error
/// is a header after which no next frame can be found.
/// A client's own `DOCUMENT_SKIPPED` is dropped.
pub fn frame_read(input: &mut dyn BufRead) -> io::Result<Frame> {
    loop {
        let frame = frame_next(input)?;
        if !matches!(&frame, Frame::Message(Message::Notification(sent)) if sent.method == DOCUMENT_SKIPPED) {
            return Ok(frame);
        }
        harness::log!(Level::Warn, "lsp.notification_refused", text = DOCUMENT_SKIPPED);
    }
}

fn frame_next(input: &mut dyn BufRead) -> io::Result<Frame> {
    let _owner = owner_enter(Owner::LanguageServer);
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut length = None;
    let mut started = false;
    let mut line_read = Vec::new();
    loop {
        line_read.clear();
        input.take(HEADER_LINE_BYTES_MAX).read_until(b'\n', &mut line_read)?;
        if line_read.is_empty() && !started {
            return Ok(Frame::End);
        }
        started = true;
        let Some(line) = line_read.strip_suffix(b"\n") else {
            return Err(invalid("a header line does not end".to_owned()));
        };
        let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid(format!("`{line}` is no header")));
        };
        if name.trim().eq_ignore_ascii_case(LENGTH_HEADER) {
            let read = value.trim().parse::<u64>().ok().filter(|&length| length <= FRAME_BYTES_MAX);
            let Some(read) = read else {
                return Err(invalid(format!("`{}` is no length up to {FRAME_BYTES_MAX} bytes", value.trim())));
            };
            length = Some(read);
        }
    }
    let Some(length) = length else { return Err(invalid("a header without `Content-Length`".to_owned())) };
    let (read, frame) = match content_room(length) {
        Some(mut content) => {
            let read = input.take(length).read_to_end(&mut content)? as u64;
            (read, content_parse(&content))
        }
        None => frame_skip(input, length)?,
    };
    if read < length {
        return Err(invalid(format!("the input ends after {read} of {length} bytes")));
    }
    Ok(frame)
}

fn content_parse(content: &[u8]) -> Frame {
    let message = {
        let _exempt = exempt_enter(Exemption::IncomingMessages);
        serde_json::from_slice(content)
    };
    match message {
        Ok(message) => Frame::Message(message),
        Err(error) => {
            let (code, id) = match serde_json::from_slice::<Value>(content) {
                Ok(parsed) => (ErrorCode::InvalidRequest, parsed.get("id").cloned()),
                Err(_) => (ErrorCode::ParseError, None),
            };
            Frame::Refused { answer: frame_refusal(id, code, &error.to_string()), closes: None }
        }
    }
}

/// The notification that ends a document whose text or change was skipped: its `uri`, and why, its `message`. It comes
/// from `frame_skip` alone.
const DOCUMENT_SKIPPED: &str = "$/nya/documentSkipped";
/// How much of the head and of the end of a skipped content is read: what is large is a document's text between them.
const SKIPPED_PART_BYTES: usize = 4 << 10;

/// Skips a content of `length` bytes and answers it under the id its head names before its parameters, whose own may
/// hold another. The bytes read, fewer where the input ends, and the frame.
fn frame_skip(input: &mut dyn BufRead, length: u64) -> io::Result<(u64, Frame)> {
    let mut content = input.take(length);
    let mut head = Vec::with_capacity(SKIPPED_PART_BYTES);
    content.by_ref().take(SKIPPED_PART_BYTES as u64).read_to_end(&mut head)?;
    let mut end = Vec::new();
    loop {
        let bytes = content.fill_buf()?;
        let count = bytes.len();
        if count == 0 {
            break;
        }
        end.extend_from_slice(bytes);
        end.drain(..end.len().saturating_sub(SKIPPED_PART_BYTES));
        content.consume(count);
    }
    let value_find = |key: &str| part_value(&head, key).or_else(|| part_value(&end, key));
    let head_end = key_values(&head, "params").next().map_or(head.len(), |(place, _)| place);
    let id = part_value(&head[..head_end], "id");
    let method = value_find("method").unwrap_or_default();
    let is_of_text = ["textDocument/didOpen", "textDocument/didChange"].iter().any(|sent| method == *sent);
    let skipped = value_find("uri").filter(|_| is_of_text);
    let mut message = format!("the machine refuses memory for a message of {length} bytes");
    if let Some(uri) = &skipped {
        message.push_str(&format!(", and {uri} is closed until the client opens it again"));
    }
    let closes = skipped.map(|uri| {
        let params = json!({ "uri": uri, "message": message });
        Notification { method: DOCUMENT_SKIPPED.to_owned(), params }.into()
    });
    let answer = frame_refusal(id, ErrorCode::InternalError, &message);
    Ok((length - content.limit(), Frame::Refused { answer, closes }))
}

/// Where each `key` stands in a part of a message, with what follows its `:`. Nothing inside a string reads the same,
/// since its quotes are escaped there.
fn key_values<'part>(part: &'part [u8], key: &str) -> impl Iterator<Item = (usize, &'part [u8])> {
    let quoted = format!("\"{key}\"");
    (0..part.len()).filter_map(move |place| {
        let after_key = part[place..].strip_prefix(quoted.as_bytes())?;
        Some((place, after_key.trim_ascii_start().strip_prefix(b":")?))
    })
}

/// The value of the first `key` in a part of a message that the part holds whole.
fn part_value(part: &[u8], key: &str) -> Option<Value> {
    key_values(part, key).find_map(|(_, value)| serde_json::Deserializer::from_slice(value).into_iter().next()?.ok())
}

/// Room for a content of `length` bytes, only where the machine itself gives as much three times more: the parse copies
/// a document's text while it reads its escapes, and once for each form of message it tries, and could not be refused.
fn content_room(length: u64) -> Option<Vec<u8>> {
    let length = usize::try_from(length).ok()?;
    let room = |bytes: usize| {
        let mut room = Vec::new();
        room.try_reserve_exact(bytes).ok().map(|()| room)
    };
    harness::reserve::without(|| {
        let content = room(length)?;
        let _parsed = room(length.checked_mul(3)?)?;
        Some(content)
    })
}

/// The error answer to a content that is no message, under its id, or the id `null` JSON-RPC asks for where none can be
/// read, which `lsp_server::Response` has no form for.
fn frame_refusal(id: Option<Value>, code: ErrorCode, message: &str) -> Vec<u8> {
    let id = id.filter(|id| id.is_string() || id.is_number());
    let error = json!({ "code": code as i32, "message": message });
    let content = json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string();
    format!("Content-Length: {}\r\n\r\n{content}", content.len()).into_bytes()
}

// ---------------------------------------------------------------------------------------------------------- serving

/// What the driver gives the server.
pub struct Settings {
    /// The `lib/` of the checkout the executable was built from, for `loader::library_directory`.
    pub library_checkout: PathBuf,
    /// The C libraries the toolchain ships for the host, R-403, for `Database::libraries_install`.
    pub libraries: BTreeSet<String>,
    /// What compiles the shaders that `gpu.spirv` names, R-093.
    pub shader_compiler: ShaderCompiler,
    /// What a crash report records.
    pub context: CrashContext,
    /// `nya version`'s commit, the server's version in its answer to `initialize`.
    pub version: String,
}

/// Serves one client over `connection` until it sends `exit` or closes its end, and returns the exit code. On an
/// executor of one thread each message's jobs end before the next message is read, so a seeded session replays; on
/// more, the loop is the run's root job and the jobs run beside it.
pub fn serve(connection: Connection, platform: &Platform, executor: &Arc<dyn Executor>, settings: Settings) -> u8 {
    let _owner = owner_enter(Owner::LanguageServer);
    let connection = Arc::new(connection);
    let mut server = LanguageServer::new(connection.clone(), platform, executor.clone(), settings);
    if executor.thread_count() == 1 {
        while !server.ended()
            && let Ok(message) = connection.receiver.recv()
        {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            server.laws_check(true);
        }
        return server.finish();
    }
    let code = Arc::new(AtomicU8::new(EXIT_INTERNAL));
    let ended = code.clone();
    executor.run(Box::new(move |spawner| {
        while !server.ended()
            && let Ok(message) = connection.receiver.recv()
        {
            server.handle(message).into_iter().for_each(|job| spawner.spawn(job));
            server.laws_check(false);
        }
        ended.store(server.finish(), Ordering::Release);
    }));
    code.load(Ordering::Acquire)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// Before `initialize`.
    Started,
    Running,
    /// After `shutdown`.
    ShutDown,
    /// After `exit`, with whether `shutdown` came before it.
    Exited {
        shut_down: bool,
    },
}

/// What the client's capabilities ask of the answers.
#[derive(Clone, Copy, Debug)]
struct Client {
    encoding: Encoding,
    related_information: bool,
    hierarchical_symbols: bool,
    watch_registration: bool,
    hover_markdown: bool,
    hint_refresh: bool,
    rename_range: bool,
    versioned_edits: bool,
}

impl Client {
    fn new(capabilities: &ClientCapabilities) -> Self {
        let text_document = capabilities.text_document.as_ref();
        let encodings = capabilities.general.as_ref().and_then(|general| general.position_encodings.as_deref());
        let publish = text_document.and_then(|text_document| text_document.publish_diagnostics.as_ref());
        let symbols = text_document.and_then(|text_document| text_document.document_symbol.as_ref());
        let hover = text_document.and_then(|text_document| text_document.hover.as_ref());
        let rename = text_document.and_then(|text_document| text_document.rename.as_ref());
        let workspace = capabilities.workspace.as_ref();
        let watched = workspace.and_then(|workspace| workspace.did_change_watched_files);
        let hints = workspace.and_then(|workspace| workspace.inlay_hint.as_ref());
        let edits = workspace.and_then(|workspace| workspace.workspace_edit.as_ref());
        Self {
            encoding: Encoding::negotiate(encodings),
            related_information: publish.and_then(|publish| publish.related_information).unwrap_or(false),
            hierarchical_symbols: symbols
                .and_then(|symbols| symbols.hierarchical_document_symbol_support)
                .unwrap_or(false),
            watch_registration: watched.and_then(|watched| watched.dynamic_registration).unwrap_or(false),
            hover_markdown: hover
                .and_then(|hover| hover.content_format.as_ref())
                .is_some_and(|formats| formats.first() == Some(&MarkupKind::Markdown)),
            hint_refresh: hints.and_then(|hints| hints.refresh_support).unwrap_or(false),
            rename_range: rename.and_then(|rename| rename.prepare_support).unwrap_or(false),
            versioned_edits: edits.and_then(|edits| edits.document_changes).unwrap_or(false),
        }
    }
}

/// A file whose diagnostics the server gives, from the check started last until no program holds it. The checks of its
/// `round` alone may publish it, with the `version` of an open document, and `published` is what they did last.
struct Checked {
    uri: Uri,
    version: Option<i32>,
    round: Arc<CheckRound>,
    published: Option<Vec<lsp_types::Diagnostic>>,
    /// Whether the client shows diagnostics of it.
    shown: bool,
}

/// All checks of one program over one version of its inputs, `Program::round_begin`, which the message `generation`
/// brought. The last one to end begins the settled check, `Check::round_end`, for which `files` has the program's files
/// in the order of its load.
struct CheckRound {
    root: PathBuf,
    generation: u64,
    files: Arc<[LoadedFile]>,
    checks_running: AtomicUsize,
    settling: Mutex<Settling>,
}

/// Whether a round's inputs are outdated, and what stops the settled check of it, which no write to the program's own
/// database reaches.
#[derive(Default)]
struct Settling {
    is_outdated: bool,
    token: Option<ReadToken>,
}

impl CheckRound {
    fn new(root: PathBuf, generation: u64, files: Arc<[LoadedFile]>) -> Arc<Self> {
        let settling = Mutex::default();
        Arc::new(Self { root, generation, files, checks_running: AtomicUsize::new(0), settling })
    }

    fn outdate(&self) {
        let mut settling = lock(&self.settling);
        settling.is_outdated = true;
        if let Some(token) = settling.token.take() {
            token.cancel();
        }
    }

    /// Holds what stops the settled check that begins, in the place of one before it; false in an outdated round.
    fn settling_begin(&self, token: ReadToken) -> bool {
        let mut settling = lock(&self.settling);
        if settling.is_outdated {
            return false;
        }
        if let Some(before) = settling.token.replace(token) {
            before.cancel();
        }
        true
    }
}

impl Checked {
    /// A file that shows what no check found.
    fn shown(uri: Uri, round: Arc<CheckRound>) -> Self {
        Self { uri, version: None, round, published: None, shown: true }
    }
}

/// What the server's thread and its jobs share.
struct Shared {
    platform: Platform,
    libraries: BTreeSet<String>,
    shader_compiler: ShaderCompiler,
    context: CrashContext,
    /// Every check of a text that makes the compiler panic meets the panic: one report, not one a keystroke.
    crashes: CrashesReported,
    connection: Arc<Connection>,
    /// By path; the server's thread alone adds, replaces and removes entries, a job marks its own `shown`.
    checked: Mutex<BTreeMap<PathBuf, Checked>>,
    /// The running requests, for `$/cancelRequest`.
    requests: Mutex<BTreeMap<RequestId, Running>>,
    requests_read: AtomicU64,
    requests_answered: AtomicU64,
    /// Counts the changes of texts, for a job over a database of its own, which no write unwinds.
    revision: AtomicU64,
    /// What completion and code actions offer to import.
    public_names: Arc<PublicNames>,
}

/// A running request.
struct Running {
    /// Stops the queries it runs.
    token: ReadToken,
    /// Whether they run over a database of the request's own.
    project: bool,
}

/// Why a job gives no answer. `Refused` holds why what the client asks for would be wrong. After `OutOfMemory` the
/// machine would refuse the rest of the work too.
enum Stop {
    /// `$/cancelRequest` reached it.
    Cancelled,
    /// A newer edit ended its revision.
    Edited,
    /// It met something this later phase brings.
    Later(&'static str),
    /// It panicked.
    Failed(String),
    OutOfMemory(String),
    Refused(String),
}

impl Stop {
    /// What to say of work that failed; `None` when a client or an edit ended it.
    fn failure(&self) -> Option<String> {
        match self {
            Self::Later(phase) => Some(later_message(phase)),
            Self::Failed(message) | Self::OutOfMemory(message) | Self::Refused(message) => Some(message.clone()),
            Self::Cancelled | Self::Edited => None,
        }
    }
}

impl Shared {
    /// Stops a request and forgets it, which its job reads as its cancellation.
    fn request_cancel(&self, id: &RequestId) {
        if let Some(running) = lock(&self.requests).remove(id) {
            running.token.cancel();
        }
    }

    /// Why a request asked at a `revision` of the texts is to end: the client waits no more, or a text changed since.
    fn request_stop(&self, id: &RequestId, revision: u64) -> Option<Stop> {
        if !lock(&self.requests).contains_key(id) {
            return Some(Stop::Cancelled);
        }
        (self.revision.load(Ordering::Acquire) != revision).then_some(Stop::Edited)
    }

    /// Stops the requests over databases of their own, whose texts are outdated.
    fn projects_outdate(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        lock(&self.requests).values().filter(|running| running.project).for_each(|running| running.token.cancel());
    }

    /// Runs `work` in the crash funnel, COMPILER_SPEC, The crash funnel.
    fn catch<Answer>(&self, work: impl FnOnce() -> Answer) -> Result<Answer, Stop> {
        let told = |message: String, report: PathBuf| {
            harness::log!(Level::Error, "lsp.crash", text = &message);
            format!("internal error: {message}, the crash report: {}", report.display())
        };
        crash::catch_once(&self.context, &self.platform, &self.crashes, AssertUnwindSafe(work)).map_err(|crash| {
            match crash {
                Crash::NotSupported(phase) => Stop::Later(phase),
                Crash::Internal { message, report } => Stop::Failed(told(message, report)),
                Crash::OutOfMemory { message, report } => Stop::OutOfMemory(told(message, report)),
            }
        })
    }

    /// `catch` for a whole job, which has its own reasons to stop.
    fn catch_job<Answer>(&self, work: impl FnOnce() -> Result<Answer, Stop>) -> Result<Answer, Stop> {
        self.catch(work).and_then(|answer| answer)
    }

    /// Runs `read` over a database clone in the crash funnel. One that waited on a query another job crashed in runs it
    /// again and meets the crash itself; one that meets only the echo of a crash, `ReadStop::Crashed`, each time ends as
    /// failed, its crash being reported where it was met first.
    fn read<Answer>(&self, database: &Database, mut read: impl FnMut(&Database) -> Answer) -> Result<Answer, Stop> {
        for _ in 0..READS_MAX {
            match self.catch(|| database.read_catch(&mut read))? {
                Ok(answer) => return Ok(answer),
                Err(ReadStop::Cancelled) => return Err(Stop::Cancelled),
                Err(ReadStop::Edited) => return Err(Stop::Edited),
                Err(ReadStop::Crashed) => {}
            }
        }
        Err(Stop::Failed(ECHO_MESSAGE.to_owned()))
    }

    /// The public names of a file; none of one that makes the parser panic, whose diagnostics say so once it is open.
    /// `None` where the machine refuses their memory.
    fn scope_read(&self, library: &Library, path: &Path, text: Vec<u8>) -> Option<OutsideScope> {
        let read = if library.is_std(path) { OutsideScope::read_of_std } else { OutsideScope::read };
        match self.catch(|| read(path, text)) {
            Ok(scope) => Some(scope),
            Err(Stop::OutOfMemory(_)) => None,
            Err(_) => Some(OutsideScope { path: path.to_path_buf(), stated: String::new(), names: Vec::new() }),
        }
    }

    /// Sends a message; a client that closed its end reads no more.
    fn send(&self, message: Message) {
        let _sent = self.connection.sender.send(message);
    }

    fn respond(&self, id: RequestId, answer: Result<Value, (ErrorCode, String)>) {
        let response = match answer {
            Ok(value) => Response::new_ok(id, value),
            Err((code, message)) => Response::new_err(id, code as i32, message),
        };
        self.requests_answered.fetch_add(1, Ordering::AcqRel);
        self.send(response.into());
    }

    /// Publishes a file's diagnostics as a check of `round` found them, unless a later round of it began or no program
    /// holds it any more: an open document's always, with its version, another file's only while it has some or the
    /// client still shows some, and those of a settled check only where they differ from the first ones.
    fn publish(&self, path: &Path, round: &Arc<CheckRound>, diagnostics: Vec<lsp_types::Diagnostic>) {
        let mut checked = lock(&self.checked);
        let Some(file) = checked.get_mut(path).filter(|file| Arc::ptr_eq(&file.round, round)) else { return };
        let is_new = file.published.as_ref() != Some(&diagnostics);
        if is_new && (file.version.is_some() || !diagnostics.is_empty() || file.shown) {
            file.shown = !diagnostics.is_empty();
            self.publish_send(file.uri.clone(), file.version, diagnostics.clone());
        }
        file.published = Some(diagnostics);
    }

    fn publish_send(&self, uri: Uri, version: Option<i32>, diagnostics: Vec<lsp_types::Diagnostic>) {
        harness::counter!("lsp.publishes", 1);
        harness::counter!("lsp.diagnostics", diagnostics.len() as u64);
        let params = PublishDiagnosticsParams { uri, diagnostics, version };
        self.send(Notification::new("textDocument/publishDiagnostics".to_owned(), params).into());
    }
}

/// A file whose diagnostics a check publishes.
#[derive(Clone)]
struct Target {
    path: PathBuf,
    uri: Uri,
}

const _: () = assert!(size_of::<Target>() == 96);

/// A check on its way through its files, each a job of its own that spawns the next one's, so what the client asks
/// for waits for one file and not for a program. The second one of a round `is_settled`.
struct Check {
    shared: Arc<Shared>,
    client: Client,
    round: Arc<CheckRound>,
    reader: Reader,
    targets: std::vec::IntoIter<Target>,
    /// Why what it shares with other checks was not found, which it publishes with its first file.
    failure: Option<String>,
    is_settled: bool,
}

const _: () = assert!(size_of::<Check>() == 344);

impl Check {
    /// Publishes the next target's diagnostics, and goes on in the background, until an edit ends its revision. A
    /// file whose check crashed publishes the crash.
    fn step(mut self, spawner: &Spawner) {
        let _span = harness::probe!("lsp.check");
        let Some(target) = self.targets.next() else { return };
        let found = self.shared.catch_job(|| {
            let report = self.reader.report(&self.shared, &target.path, self.failure.take())?;
            self.shared.platform.invariants.laws_check("lsp.report", &report, REPORT_LAWS);
            Ok(report.published(&target.uri, self.client))
        });
        let diagnostics = match found {
            Ok(diagnostics) => diagnostics,
            Err(stop) => {
                self.reader.has_refused.note(&stop);
                let Some(message) = stop.failure() else {
                    harness::log!(Level::Debug, "lsp.check_cancelled", self.round.generation, 0);
                    return;
                };
                vec![failure_published(lsp_types::Range::default(), message)]
            }
        };
        self.shared.publish(&target.path, &self.round, diagnostics);
        if self.targets.len() > 0 {
            spawner.spawn_background(Box::new(move |spawner| self.step(spawner)));
        } else if !self.is_settled && self.round.checks_running.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.round_end(spawner);
        }
    }

    /// Ends the round of this check, the last one. Where what the round found may follow from the order of its checks,
    /// the settled check begins: `settled_check`.
    fn round_end(self, spawner: &Spawner) {
        let shared = self.shared.clone();
        let has_refused = self.reader.has_refused.clone();
        match shared.catch_job(|| self.settled_check()) {
            Ok(Some(check)) => spawner.spawn_background(Box::new(move |spawner| check.step(spawner))),
            Ok(None) => {}
            Err(stop) => has_refused.note(&stop),
        }
    }

    /// The check of the whole program as `nya check` makes it once it met a circle: in a new database, file after file.
    /// Its answers replace the first ones where they differ. `None` where the first ones follow from the program alone,
    /// and in an outdated round.
    fn settled_check(self) -> Result<Option<Self>, Stop> {
        if let ReaderSource::Loaded(first) = &self.reader.source
            && self.shared.read(&first.database, Database::has_scopes_in_scopes)?
        {
            self.files_elsewhere_ask(&first.database)?;
        }
        let ReaderSource::Loaded(mut first) = self.reader.source else { return Ok(None) };
        if !self.shared.read(&first.database, Database::may_follow_order)? {
            return Ok(None);
        }
        let _span = harness::probe!("lsp.settle");
        harness::counter!("lsp.checks_settled", 1);
        first.files = self.round.files.to_vec();
        let loaded = first.unasked();
        drop(first);
        if !self.round.settling_begin(loaded.database.read_token()) {
            return Ok(None);
        }
        let checked = lock(&self.shared.checked);
        let target = |&file: &SourceFile| {
            let path = file.path(&loaded.database).clone();
            // One that another program publishes is asked in its place too.
            let uri = checked.get(&path).map(|file| file.uri.clone()).or_else(|| path_uri(&path))?;
            Some(Target { path, uri })
        };
        let targets: Vec<Target> = loaded.database.files().iter().filter_map(target).collect();
        drop(checked);
        let reader = Reader { source: ReaderSource::Loaded(loaded), has_refused: self.reader.has_refused };
        Ok(Some(Self { reader, targets: targets.into_iter(), failure: None, is_settled: true, ..self }))
    }

    /// Checks the files that another program publishes, since the scopes that they make count here too.
    fn files_elsewhere_ask(&self, database: &Database) -> Result<(), Stop> {
        for &file in database.files() {
            let is_own = lock(&self.shared.checked)
                .get(file.path(database))
                .is_some_and(|checked| Arc::ptr_eq(&checked.round, &self.round));
            if !is_own {
                self.shared.read(database, |database| {
                    database.file_check_alone(file);
                })?;
            }
        }
        Ok(())
    }
}

/// The checks of a program's outlined files, `Database::is_outlined`, which all ask what the program reads of them.
struct OutlinedChecks {
    shared: Arc<Shared>,
    reader: Reader,
    /// Of those that are open.
    documents: Vec<Check>,
    imported: Vec<Check>,
}

const _: () = assert!(size_of::<OutlinedChecks>() == 312);

impl OutlinedChecks {
    /// Finds what the checks share, once and before the first of them, then starts them, those of the imported files in
    /// the background. The first check publishes why the finding failed: a query that crashed once may name its crash to
    /// no later reader, `ReadStop::Crashed`. An edit ends them all.
    fn start(mut self, spawner: &Spawner) {
        if let ReaderSource::Loaded(loaded) = &self.reader.source
            && let Err(stop) = self.shared.read(&loaded.database, Database::outlined_reads_find)
        {
            self.reader.has_refused.note(&stop);
            let Some(message) = stop.failure() else { return };
            if let Some(first) = self.documents.iter_mut().chain(&mut self.imported).next() {
                first.failure = Some(message);
            }
        }
        drop(self.reader);
        for check in self.documents {
            spawner.spawn(Box::new(move |spawner| check.step(spawner)));
        }
        for check in self.imported {
            spawner.spawn_background(Box::new(move |spawner| check.step(spawner)));
        }
    }
}

/// One server's state, on the thread that handles its messages.
///
/// `documents_skipped` holds the files whose documents a skipped text or change ended, `DOCUMENT_SKIPPED`, under their
/// URIs: the client shows why at each until it opens or closes it, and no check publishes there.
struct LanguageServer {
    shared: Arc<Shared>,
    executor: Arc<dyn Executor>,
    library: Library,
    version: String,
    phase: Phase,
    client: Client,
    hint_kinds: HintKinds,
    documents: Documents,
    documents_skipped: BTreeMap<PathBuf, Uri>,
    /// By root, the order in which a file takes its diagnostics from the first program that holds it.
    programs: BTreeMap<PathBuf, Program>,
    file_places: BTreeMap<PathBuf, FilePlace>,
    /// What changed in an update that stopped halfway, or in files whose reads were refused memory, which the next
    /// message takes first, `changes_take`.
    changes_left: Option<BTreeSet<PathBuf>>,
    /// Counts the messages that started checks, so a later check's publish is never followed by an earlier one's.
    generation: u64,
}

impl LanguageServer {
    fn new(connection: Arc<Connection>, platform: &Platform, executor: Arc<dyn Executor>, settings: Settings) -> Self {
        Self {
            library: Library::listed(
                platform.files.as_ref(),
                loader::library_directory(platform, &settings.library_checkout),
            ),
            shared: Arc::new(Shared {
                platform: platform.clone(),
                context: settings.context,
                libraries: settings.libraries,
                shader_compiler: settings.shader_compiler,
                crashes: CrashesReported::default(),
                connection,
                checked: Mutex::default(),
                requests: Mutex::default(),
                requests_read: AtomicU64::new(0),
                requests_answered: AtomicU64::new(0),
                revision: AtomicU64::new(0),
                public_names: Arc::default(),
            }),
            executor,
            version: settings.version,
            phase: Phase::Started,
            client: Client::new(&ClientCapabilities::default()),
            hint_kinds: hints::kinds_of(&Value::Null),
            documents: Documents::new(),
            documents_skipped: BTreeMap::new(),
            programs: BTreeMap::new(),
            file_places: BTreeMap::new(),
            changes_left: None,
            generation: 0,
        }
    }

    fn ended(&self) -> bool {
        matches!(self.phase, Phase::Exited { .. })
    }

    /// Stops every job and gives the exit code: a client that initialized the server shuts it down before it leaves.
    fn finish(&mut self) -> u8 {
        self.shared.projects_outdate();
        self.shared.public_names.close();
        for program in self.programs.values_mut() {
            program.close();
        }
        self.programs.clear();
        match self.phase {
            Phase::Started | Phase::ShutDown | Phase::Exited { shut_down: true } => EXIT_SUCCESS,
            Phase::Running | Phase::Exited { shut_down: false } => EXIT_WITHOUT_SHUTDOWN,
        }
    }

    // ---------------------------------------------------------------------------------------------------- messages

    /// Handles one message and returns the jobs it starts. A panic ends the message, never the server.
    fn handle(&mut self, message: Message) -> Vec<Job> {
        let _span = harness::probe!("lsp.message");
        harness::counter!("lsp.messages", 1);
        let shared = self.shared.clone();
        match message {
            Message::Request(request) => {
                harness::log!(Level::Debug, "lsp.message", text = &request.method);
                shared.requests_read.fetch_add(1, Ordering::AcqRel);
                let id = request.id.clone();
                let is_shutdown = request.method == "shutdown";
                let mut checks = Vec::new();
                let is_left = self.changes_left.is_some() || self.has_refused();
                if is_left && !is_shutdown {
                    match self.update_catch(|server, update| server.changes_take("", BTreeSet::new(), update)) {
                        Ok(started) => checks = started,
                        Err(stop) => {
                            shared.respond(id, Err(stop_error(stop)));
                            return checks;
                        }
                    }
                }
                let mut jobs = shared.catch(|| self.request(request)).unwrap_or_else(|stop| {
                    shared.respond(id, Err(stop_error(stop)));
                    Vec::new()
                });
                jobs.extend(checks);
                jobs
            }
            Message::Notification(notification) => {
                harness::log!(Level::Debug, "lsp.message", text = &notification.method);
                self.update_catch(|server, update| server.notification(notification, update)).unwrap_or_default()
            }
            // The server's request with this id registers its watcher: a client that refuses it reports no change on
            // disk, so its saves stand for them again.
            Message::Response(response) => {
                let watcher = RequestId::from(WATCH_REGISTRATION_ID.to_owned());
                if let Err(error) = &response.response_result
                    && response.id == watcher
                {
                    harness::log!(Level::Warn, "lsp.watch_refused", text = &error.message);
                    self.client.watch_registration = false;
                }
                Vec::new()
            }
        }
    }

    /// Holds the server to its laws after a message, `is_idle` once the jobs it started have ended.
    fn laws_check(&self, is_idle: bool) {
        let state = ServerState { server: self, is_idle };
        let Platform { invariants, memory, .. } = &self.shared.platform;
        // A broken law is reported and the server goes on, as after any panic of a message.
        let _reported = self.shared.catch(|| {
            invariants.laws_check("lsp.message", &state, ServerState::LAWS);
            invariants.laws_check("lsp.message", &memory.account(), MEMORY_LAWS);
        });
    }

    fn request(&mut self, request: Request) -> Vec<Job> {
        let Request { id, method, params } = request;
        let refused = match (self.phase, method.as_str()) {
            (Phase::Started, "initialize") => None,
            (Phase::Started, _) => Some((ErrorCode::ServerNotInitialized, "`initialize` comes first".to_owned())),
            (Phase::Running, "initialize") => Some((ErrorCode::InvalidRequest, "initialized already".to_owned())),
            (Phase::Running, _) => None,
            _ => Some((ErrorCode::InvalidRequest, "the server is shut down".to_owned())),
        };
        if let Some(error) = refused {
            self.shared.respond(id, Err(error));
            return Vec::new();
        }
        let started = match method.as_str() {
            "initialize" => self.initialize(params).map(|answer| {
                self.shared.respond(id.clone(), Ok(answer));
                None
            }),
            "shutdown" => {
                self.phase = Phase::ShutDown;
                self.shared.respond(id.clone(), Ok(Value::Null));
                Ok(None)
            }
            "textDocument/formatting" => self.formatting(id.clone(), params).map(Some),
            "textDocument/documentSymbol" => self.document_symbols(id.clone(), params).map(Some),
            "textDocument/codeAction" => self.code_actions(id.clone(), params).map(Some),
            "textDocument/hover" => self.hover(id.clone(), params).map(Some),
            "textDocument/completion" => self.completion(id.clone(), params).map(Some),
            "textDocument/signatureHelp" => self.signature_help(id.clone(), params).map(Some),
            "textDocument/definition" => self.definition(id.clone(), params).map(Some),
            "textDocument/references" => self.references(id.clone(), params).map(Some),
            "textDocument/prepareRename" => self.rename_range(id.clone(), params).map(Some),
            "textDocument/rename" => self.rename(id.clone(), params).map(Some),
            "textDocument/semanticTokens/full" => self.semantic_tokens(id.clone(), params).map(Some),
            "textDocument/semanticTokens/range" => self.semantic_tokens_of_range(id.clone(), params).map(Some),
            "textDocument/inlayHint" => self.inlay_hints(id.clone(), params).map(Some),
            _ => Err((ErrorCode::MethodNotFound, format!("`{method}` is no request this server answers"))),
        };
        match started {
            Ok(job) => job.into_iter().collect(),
            Err(error) => {
                self.shared.respond(id, Err(error));
                Vec::new()
            }
        }
    }

    fn initialize(&mut self, params: Value) -> Result<Value, (ErrorCode, String)> {
        let params = request_params::<request::Initialize>(params)?;
        self.client = Client::new(&params.capabilities);
        self.hint_kinds = hints::kinds_of(&params.initialization_options.unwrap_or_default());
        self.phase = Phase::Running;
        let capabilities = ServerCapabilities {
            position_encoding: Some(self.client.encoding.kind()),
            text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::INCREMENTAL),
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions { include_text: Some(false) })),
                ..TextDocumentSyncOptions::default()
            })),
            document_formatting_provider: Some(OneOf::Left(true)),
            document_symbol_provider: Some(OneOf::Left(true)),
            hover_provider: Some(HoverProviderCapability::Simple(true)),
            completion_provider: Some(CompletionOptions {
                trigger_characters: Some([".", "\"", "/"].map(str::to_owned).to_vec()),
                ..CompletionOptions::default()
            }),
            rename_provider: Some(if self.client.rename_range {
                OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                })
            } else {
                OneOf::Left(true)
            }),
            semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
                SemanticTokensOptions {
                    legend: answers::semantic_legend(),
                    range: Some(true),
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                    ..SemanticTokensOptions::default()
                },
            )),
            signature_help_provider: Some(SignatureHelpOptions {
                trigger_characters: Some(["(", ","].map(str::to_owned).to_vec()),
                ..SignatureHelpOptions::default()
            }),
            definition_provider: Some(OneOf::Left(true)),
            references_provider: Some(OneOf::Left(true)),
            inlay_hint_provider: Some(OneOf::Left(true)),
            code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
                code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                ..CodeActionOptions::default()
            })),
            ..ServerCapabilities::default()
        };
        Ok(json!({ "capabilities": capabilities, "serverInfo": { "name": "nya", "version": self.version } }))
    }

    /// A notification whose parameters do not parse is logged and dropped, since it has no answer.
    fn notification(&mut self, notification: Notification, update: &mut Option<BTreeSet<PathBuf>>) -> Vec<Job> {
        let Notification { method, params } = notification;
        if method == "exit" {
            self.phase = Phase::Exited { shut_down: self.phase == Phase::ShutDown };
            return Vec::new();
        }
        if self.phase != Phase::Running {
            return Vec::new();
        }
        let changed = match method.as_str() {
            "initialized" => {
                self.watch_register();
                Ok(BTreeSet::new())
            }
            "$/cancelRequest" => notification_params::<notification::Cancel>(params).map(|params| {
                let id = match params.id {
                    NumberOrString::Number(number) => RequestId::from(number),
                    NumberOrString::String(text) => RequestId::from(text),
                };
                self.shared.request_cancel(&id);
                BTreeSet::new()
            }),
            "workspace/didChangeConfiguration" => notification_params::<notification::DidChangeConfiguration>(params)
                .map(|params| {
                    self.hint_kinds_set(hints::kinds_of(&params.settings));
                    BTreeSet::new()
                }),
            "textDocument/didOpen" => notification_params::<notification::DidOpenTextDocument>(params)
                .map(|params| self.document_open(params)),
            "textDocument/didChange" => notification_params::<notification::DidChangeTextDocument>(params)
                .map(|params| self.document_change(params)),
            "textDocument/didClose" => {
                notification_params::<notification::DidCloseTextDocument>(params).map(|params| {
                    let path = uri_path(&params.text_document.uri);
                    path.filter(|path| self.document_close(path)).into_iter().collect()
                })
            }
            DOCUMENT_SKIPPED => Ok(self.document_skip(&params)),
            // A client that watches no files says so by its saves alone, so each of them looks at every file on disk.
            "textDocument/didSave" if !self.client.watch_registration => Ok(self.files_on_disk()),
            "workspace/didChangeWatchedFiles" => notification_params::<notification::DidChangeWatchedFiles>(params)
                .map(|params| {
                    let paths = params.changes.iter().filter_map(|change| uri_path(&change.uri));
                    paths.filter(|path| !self.documents.contains_key(path)).collect()
                }),
            _ => Ok(BTreeSet::new()),
        };
        match changed {
            Ok(changed) => self.changes_take(&method, changed, update),
            Err((_, message)) => {
                harness::log!(Level::Warn, "lsp.notification_refused", text = &format!("{method}: {message}"));
                Vec::new()
            }
        }
    }

    /// Runs a message's work, which hands `changes_take` its last argument. An update that stops halfway, refused memory
    /// or by a panic, leaves its changes to the next message, since it left the programs half taken over.
    fn update_catch<Work>(&mut self, work: Work) -> Result<Vec<Job>, Stop>
    where
        Work: FnOnce(&mut Self, &mut Option<BTreeSet<PathBuf>>) -> Vec<Job>,
    {
        let shared = self.shared.clone();
        let mut update = None;
        let started = shared.catch(|| work(self, &mut update));
        if let Some(message) = started.as_ref().err().and_then(Stop::failure)
            && update.is_some()
        {
            self.changes_left = update;
            self.programs_drop(&message);
        }
        started
    }

    /// Brings the programs to what a message changed, and to what an update before it left, and returns the checks this
    /// starts, those of a program that was refused memory among them. `update` holds the changes from here on, for
    /// `update_catch`.
    fn changes_take(
        &mut self,
        method: &str,
        mut changed: BTreeSet<PathBuf>,
        update: &mut Option<BTreeSet<PathBuf>>,
    ) -> Vec<Job> {
        let was_dropped = self.is_dropped();
        let left = self.changes_left.take().unwrap_or_default();
        let read_again: BTreeSet<PathBuf> = left.difference(&changed).cloned().collect();
        changed.extend(left);
        let changed = &*update.insert(changed);
        // A save can tell of a `build.nl` that came or went although no program reads one.
        let has_moved =
            if was_dropped { self.file_places_find(true) } else { self.file_places_follow(method, changed) };
        if changed.is_empty() && !has_moved && !was_dropped && !self.has_refused() {
            return Vec::new();
        }
        self.shared.public_names.files_changed(changed);
        let updated = self.programs_update(changed, &read_again);
        self.checks_start(&updated, matches!(method, "textDocument/didOpen" | "textDocument/didChange"))
    }

    /// Ends every program after an update that stopped halfway, so that nothing answers from the texts before it, and
    /// says why at each open document, which stands as shown there for the next checks to replace or clear. The next
    /// update loads them again.
    fn programs_drop(&mut self, message: &str) {
        self.programs.values_mut().for_each(Program::close);
        self.programs.clear();
        // No running check has it, so none publishes over the failure.
        self.generation += 1;
        let mut checked = lock(&self.shared.checked);
        for (path, file) in std::mem::take(&mut *checked) {
            let is_replaced = self.documents.get(&path).is_some_and(|document| document.uri == file.uri);
            if file.shown && !is_replaced {
                self.shared.publish_send(file.uri, None, Vec::new());
            }
        }
        for (path, document) in &self.documents {
            let failure = failure_published(lsp_types::Range::default(), message.to_owned());
            self.shared.publish_send(document.uri.clone(), Some(document.version), vec![failure]);
            let round = CheckRound::new(path.clone(), self.generation, Arc::default());
            checked.insert(path.clone(), Checked::shown(document.uri.clone(), round));
        }
    }

    /// Whether work of a program was refused memory, which the next message runs again.
    fn has_refused(&self) -> bool {
        self.programs.values().any(|program| program.has_refused.get())
    }

    /// Whether every program ended with an update that the next message takes again.
    fn is_dropped(&self) -> bool {
        self.changes_left.is_some() && self.programs.is_empty()
    }

    /// Takes the client's setting and has a client that can ask for its hints again.
    fn hint_kinds_set(&mut self, kinds: HintKinds) {
        if self.hint_kinds != kinds && self.client.hint_refresh {
            let id = RequestId::from(HINT_REFRESH_ID.to_owned());
            self.shared.send(Request::new(id, "workspace/inlayHint/refresh".to_owned(), Value::Null).into());
        }
        self.hint_kinds = kinds;
    }

    /// Asks a client that can to report changes of the project's files on disk.
    fn watch_register(&self) {
        if !self.client.watch_registration {
            return;
        }
        let registration = json!({
            "id": WATCH_REGISTRATION_ID,
            "method": "workspace/didChangeWatchedFiles",
            "registerOptions": { "watchers": [{ "globPattern": WATCH_GLOB }] },
        });
        let params = json!({ "registrations": [registration] });
        let id = RequestId::from(WATCH_REGISTRATION_ID.to_owned());
        self.shared.send(Request::new(id, "client/registerCapability".to_owned(), params).into());
    }

    // --------------------------------------------------------------------------------------------------- documents

    /// Each returns the paths whose text changed, for `programs_update`.
    fn document_open(&mut self, params: DidOpenTextDocumentParams) -> BTreeSet<PathBuf> {
        let document = params.text_document;
        let Some(path) = uri_path(&document.uri) else {
            harness::log!(Level::Warn, "lsp.document_without_path", text = document.uri.as_str());
            return BTreeSet::new();
        };
        harness::counter!("lsp.bytes", document.text.len() as u64);
        if let Some(uri) = self.documents_skipped.remove(&path) {
            // The client shows why it was skipped, which its check or its end replaces. No running check has it.
            self.generation += 1;
            let round = CheckRound::new(path.clone(), self.generation, Arc::default());
            lock(&self.shared.checked).insert(path.clone(), Checked::shown(uri, round));
        }
        self.documents.insert(path.clone(), Document::new(document.uri, document.version, document.text));
        BTreeSet::from([path])
    }

    /// Whether a document or a skipped one stood at `path`.
    fn document_close(&mut self, path: &Path) -> bool {
        let skipped = self.documents_skipped.remove(path);
        let is_skipped = skipped.is_some();
        if let Some(uri) = skipped {
            self.shared.publish_send(uri, None, Vec::new());
        }
        self.documents.remove(path).is_some() || is_skipped
    }

    /// Ends the document of a `DOCUMENT_SKIPPED`, where one is open, and publishes why in the place of its diagnostics.
    fn document_skip(&mut self, skipped: &Value) -> BTreeSet<PathBuf> {
        let uri: Option<Uri> = skipped["uri"].as_str().and_then(|uri| uri.parse().ok());
        let Some((uri, path)) = uri.and_then(|uri| uri_path(&uri).map(|path| (uri, path))) else {
            return BTreeSet::new();
        };
        let document = self.documents.remove(&path);
        let changed = document.is_some().then(|| path.clone()).into_iter().collect();
        let uri = document.map_or(uri, |document| document.uri);
        lock(&self.shared.checked).remove(&path);
        let message = skipped["message"].as_str().unwrap_or_default().to_owned();
        let failure = failure_published(lsp_types::Range::default(), message);
        self.shared.publish_send(uri.clone(), None, vec![failure]);
        self.documents_skipped.insert(path, uri);
        changed
    }

    fn document_change(&mut self, params: DidChangeTextDocumentParams) -> BTreeSet<PathBuf> {
        let open = uri_path(&params.text_document.uri)
            .and_then(|path| self.documents.get_mut(&path).map(|document| (path, document)));
        let Some((path, document)) = open else {
            harness::log!(Level::Warn, "lsp.document_not_open", text = params.text_document.uri.as_str());
            return BTreeSet::new();
        };
        let bytes: usize = params.content_changes.iter().map(|change| change.text.len()).sum();
        harness::counter!("lsp.bytes", bytes as u64);
        document.change(params.text_document.version, params.content_changes, self.client.encoding);
        BTreeSet::from([path])
    }

    /// Every file a program read from disk, or would read there now; a program that failed to load missed files it does
    /// not know, so its root stands for them.
    fn files_on_disk(&self) -> BTreeSet<PathBuf> {
        let mut paths: BTreeSet<PathBuf> = BTreeSet::new();
        for program in self.programs.values() {
            let on_disk = |path: &PathBuf| !self.documents.contains_key(path);
            paths.extend(program.paths(self.shared.platform.files.as_ref()).into_iter().filter(on_disk));
            paths.extend(program.failure.is_some().then(|| program.root.clone()));
        }
        paths
    }

    // ---------------------------------------------------------------------------------------------------- programs

    /// Brings the programs to the documents and the files on disk after `changed` changed: each program takes its
    /// changed files and follows its imports, a program whose root closed ends, an open file no program holds loads its
    /// own, and a program whose open files others hold ends, so opening an importer takes its imports over. Returns the
    /// roots of the programs that changed or whose open documents did, and of those that were refused memory, whose
    /// queries then run again. A file of `read_again`, which was refused before, keeps saying so where it is once more.
    fn programs_update(&mut self, changed: &BTreeSet<PathBuf>, read_again: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
        let _span = harness::probe!("lsp.update");
        let platform = self.platform_overlaid();
        let mut paths_refused = BTreeSet::new();
        let texts: Texts = changed
            .iter()
            .filter_map(|path| {
                // By itself, so that a file whose room is refused says so until the next message, and the others are
                // read.
                let text = match self.shared.catch(|| loader::file_read(platform.files.as_ref(), path)) {
                    Ok(Ok(bytes)) => Some(SourceText::read(bytes)),
                    Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => None,
                    Ok(Err(error)) => Some(SourceText::Failed(error.to_string())),
                    Err(stop) => {
                        let is_refused = matches!(stop, Stop::OutOfMemory(_));
                        paths_refused.extend(is_refused.then(|| path.clone()));
                        if is_refused && read_again.contains(path) {
                            return None;
                        }
                        Some(SourceText::Failed(stop_error(stop).1))
                    }
                };
                Some((path.clone(), text))
            })
            .collect();
        if !paths_refused.is_empty() {
            self.changes_left = Some(paths_refused);
        }
        // Before the writes below, which wait for the jobs queued behind an outdated one.
        if texts.iter().any(|(path, text)| !self.programs.values().any(|program| program.read(path, text))) {
            self.shared.projects_outdate();
        }
        let is_library_relisted = self.library_relist();
        let mut updated = BTreeSet::new();
        for (root, mut program) in std::mem::take(&mut self.programs) {
            // One loaded over a `lib/` that did not list, or before its project came or went, loads again below.
            let is_moved = self.file_places.get(&root).is_none_or(|place| place.directory != program.directory());
            if is_library_relisted || is_moved || !self.documents.contains_key(&root) {
                program.close();
                continue;
            }
            let has_refused = program.has_refused.get();
            if has_refused {
                program.loaded.database.revision_begin();
                program.has_refused.clear();
                updated.insert(root.clone());
            }
            if has_refused || !changed.is_empty() && program.changed_by(changed) {
                let edited = program.edit(&self.shared, &platform, self.executor.as_ref(), &texts);
                // A document's version is published whether its text changed or not.
                let has_new_version =
                    changed.iter().any(|path| self.documents.contains_key(path) && program.holds(path));
                if has_new_version && !edited {
                    // What failed in this revision would name no cause again.
                    program.loaded.database.revision_begin();
                }
                if edited || has_new_version {
                    updated.insert(root.clone());
                }
            }
            self.programs.insert(root, program);
        }
        let open: Vec<PathBuf> = self.documents.keys().cloned().collect();
        for (path, place) in &self.file_places {
            if !self.programs.values().any(|program| self.answers_for(program, path)) {
                let program = Program::load(&self.shared, &platform, self.executor.as_ref(), &self.library, place);
                self.programs.insert(path.clone(), program);
                updated.insert(path.clone());
            }
        }
        let roots: Vec<PathBuf> = self.programs.keys().rev().cloned().collect();
        for root in roots {
            let held_elsewhere = |path: &PathBuf| {
                self.programs.iter().any(|(other, program)| *other != root && self.answers_for(program, path))
            };
            let superseded = self
                .programs
                .get(&root)
                .is_some_and(|program| open.iter().filter(|path| self.answers_for(program, path)).all(held_elsewhere));
            if superseded && let Some(mut program) = self.programs.remove(&root) {
                program.close();
            }
        }
        updated
    }

    /// Brings `file_places` to what the notification told; whether a document's project moved.
    fn file_places_follow(&mut self, method: &str, changed: &BTreeSet<PathBuf>) -> bool {
        let has_mark = changed.iter().any(|path| is_project_mark(path));
        match method {
            "textDocument/didOpen" | "textDocument/didClose" if !has_mark => self.file_places_of_documents(),
            "textDocument/didOpen" | "textDocument/didClose" | "workspace/didChangeWatchedFiles" => {
                return self.file_places_find(has_mark);
            }
            "textDocument/didSave" if !self.client.watch_registration => return self.file_places_find(has_mark),
            // An edit moves no file.
            _ => {}
        }
        false
    }

    /// Finds the project of a document that opened, which moves no other, and forgets that of one that closed.
    fn file_places_of_documents(&mut self) {
        self.file_places.retain(|path, _| self.documents.contains_key(path));
        let files = self.platform_overlaid().files;
        let projects = Projects::new(files.as_ref(), &self.library.root);
        for path in self.documents.keys() {
            if !self.file_places.contains_key(path) {
                self.file_places.insert(path.clone(), projects.file_place(path, Path::new("/")));
            }
        }
    }

    /// Finds the project of every open document again and has the index list its directories again where one of them
    /// moved or a `build.nl` came or went, `has_mark`. Whether a document moved.
    fn file_places_find(&mut self, has_mark: bool) -> bool {
        let before = std::mem::take(&mut self.file_places);
        self.file_places_of_documents();
        let is_moved = |(path, place): (&PathBuf, &FilePlace)| before.get(path).is_some_and(|before| before != place);
        let has_moved = self.file_places.iter().any(is_moved);
        if has_moved || has_mark {
            self.shared.public_names.directories_forget();
        }
        has_moved
    }

    /// Whether `program` answers for the file at `path`. An open one is answered over its own program, as `nya check`
    /// of it is, R-442: a program of its project, or the one it is the root of where it stands alone. What imports it
    /// from elsewhere has no say.
    fn answers_for(&self, program: &Program, path: &Path) -> bool {
        program.holds(path) && self.is_answered_by(program, path)
    }

    /// `answers_for` of a file that `program` holds.
    fn is_answered_by(&self, program: &Program, path: &Path) -> bool {
        let Some(place) = self.file_places.get(path) else { return true };
        if !place.is_in_project {
            return program.root == path;
        }
        place.directory == program.directory()
    }

    /// Lists `lib/` again where a folder of it did not list before; whether it does now.
    fn library_relist(&mut self) -> bool {
        if self.library.unread.is_none() {
            return false;
        }
        self.library = Library::listed(self.shared.platform.files.as_ref(), self.library.root.clone());
        self.library.unread.is_none()
    }

    /// The platform whose files hold the open documents' texts.
    fn platform_overlaid(&self) -> Platform {
        let files = Arc::new(Overlay::new(self.shared.platform.files.clone(), &self.documents));
        Platform { files, ..self.shared.platform.clone() }
    }

    /// Starts the checks an update asks for: a job for each open document, and in the background, COMPILER_SPEC, LSP
    /// and the tool surface, each program's other files, spread over as many checks as threads: those of the `updated`
    /// programs and the files another program checked before. Those of its outlined files, an open one too, start once
    /// `OutlinedChecks` found what they share. A file two programs hold is the first one's. What the client shows of a
    /// file no program holds any more is cleared.
    ///
    /// A document's opening or change, `is_of_document`, ends with every open document published at its version, so a
    /// client sees that the revision is checked: one whose program did not change has its answer sent again, or its
    /// check still runs.
    fn checks_start(&mut self, updated: &BTreeSet<PathBuf>, is_of_document: bool) -> Vec<Job> {
        self.generation += 1;
        let shared = self.shared.clone();
        for (_, program) in self.programs.iter_mut().filter(|(root, _)| updated.contains(*root)) {
            program.round_begin(self.generation);
        }
        let mut checked = lock(&shared.checked);
        let mut before = std::mem::take(&mut *checked);
        let mut jobs: Vec<Job> = Vec::new();
        let mut background: Vec<Check> = Vec::new();
        let mut background_outlined: Vec<OutlinedChecks> = Vec::new();
        for program in self.programs.values() {
            let mut imported = Vec::new();
            let mut imported_outlined = Vec::new();
            let mut documents_outlined = Vec::new();
            for path in program.files() {
                let is_skipped = self.documents_skipped.contains_key(&path);
                if is_skipped || checked.contains_key(&path) || !self.is_answered_by(program, &path) {
                    continue;
                }
                let mut earlier = before.remove(&path);
                let document = self.documents.get(&path);
                let version = document.map(|document| document.version);
                if let Some(mut file) = earlier.take_if(|file| Arc::ptr_eq(&file.round, &program.round)) {
                    file.version = version;
                    if let Some(diagnostics) = &file.published
                        && is_of_document
                        && document.is_some()
                    {
                        shared.publish_send(file.uri.clone(), version, diagnostics.clone());
                    }
                    checked.insert(path, file);
                    continue;
                }
                let Some(uri) = document.map(|document| document.uri.clone()).or_else(|| path_uri(&path)) else {
                    continue;
                };
                let shown = earlier.as_ref().is_some_and(|file| file.shown && file.uri == uri);
                // A client may show what it was sent under the URI it spelled itself, which is not `path_uri`'s.
                if let Some(file) = earlier.filter(|file| file.shown && file.uri != uri) {
                    shared.publish_send(file.uri, None, Vec::new());
                }
                let round = program.round.clone();
                checked.insert(path.clone(), Checked { uri: uri.clone(), version, round, published: None, shown });
                let is_outlined = program.is_outlined(&shared, &path);
                let target = Target { path, uri };
                if document.is_some() {
                    let check = self.check(program, vec![target]);
                    if is_outlined {
                        documents_outlined.push(check);
                    } else {
                        jobs.push(Box::new(move |spawner| check.step(spawner)));
                    }
                } else if is_outlined {
                    imported_outlined.push(target);
                } else {
                    imported.push(target);
                }
            }
            background.extend(self.checks_spread(program, imported));
            let outlined = OutlinedChecks {
                shared: shared.clone(),
                reader: program.reader(),
                documents: documents_outlined,
                imported: self.checks_spread(program, imported_outlined),
            };
            if !outlined.documents.is_empty() {
                jobs.push(Box::new(move |spawner| outlined.start(spawner)));
            } else if !outlined.imported.is_empty() {
                background_outlined.push(outlined);
            }
        }
        for file in before.into_values().filter(|file| file.shown) {
            shared.publish_send(file.uri, None, Vec::new());
        }
        if !background.is_empty() || !background_outlined.is_empty() {
            jobs.push(Box::new(move |spawner| {
                for outlined in background_outlined {
                    spawner.spawn_background(Box::new(move |spawner| outlined.start(spawner)));
                }
                for check in background {
                    spawner.spawn_background(Box::new(move |spawner| check.step(spawner)));
                }
            }));
        }
        jobs
    }

    /// The checks of `targets` over `program`, spread over as many as there are threads.
    fn checks_spread(&self, program: &Program, targets: Vec<Target>) -> Vec<Check> {
        let mut spread: Vec<Vec<Target>> = Vec::new();
        spread.resize_with(self.executor.thread_count().min(targets.len()), Vec::new);
        let count = spread.len();
        for (index, target) in targets.into_iter().enumerate() {
            spread[index % count].push(target);
        }
        spread.into_iter().map(|targets| self.check(program, targets)).collect()
    }

    /// The check of `targets` over `program`.
    fn check(&self, program: &Program, targets: Vec<Target>) -> Check {
        program.round.checks_running.fetch_add(1, Ordering::AcqRel);
        Check {
            shared: self.shared.clone(),
            client: self.client,
            round: program.round.clone(),
            reader: program.reader(),
            targets: targets.into_iter(),
            failure: None,
            is_settled: false,
        }
    }

    // ---------------------------------------------------------------------------------------------------- requests

    /// The open document a request names, and the reader of the first program that holds it.
    fn document_reader(&self, uri: &Uri) -> Result<(PathBuf, Reader), (ErrorCode, String)> {
        uri_path(uri)
            .filter(|path| self.documents.contains_key(path))
            .and_then(|path| {
                let program = self.programs.values().find(|program| self.answers_for(program, &path))?;
                Some((path, program.reader()))
            })
            .ok_or_else(|| (ErrorCode::InvalidParams, format!("`{}` is not open", uri.as_str())))
    }

    /// The job that answers one request over `reader`, cancelled by `$/cancelRequest` and by the next edit.
    fn request_job<Answer>(&self, id: RequestId, reader: Reader, answer: Answer) -> Job
    where
        Answer: FnOnce(&Arc<Shared>, Reader) -> Result<Value, Stop> + Send + 'static,
    {
        let shared = self.shared.clone();
        let has_refused = reader.has_refused.clone();
        if let ReaderSource::Loaded(loaded) = &reader.source {
            let running = Running { token: loaded.database.read_token(), project: false };
            lock(&shared.requests).insert(id.clone(), running);
        }
        Box::new(move |_| {
            let _span = harness::probe!("lsp.request");
            let answer = shared.catch_job(|| answer(&shared, reader)).map_err(|stop| {
                has_refused.note(&stop);
                stop_error(stop)
            });
            lock(&shared.requests).remove(&id);
            shared.respond(id, answer);
        })
    }

    /// Whole-document formatting, R-004: one edit replacing the text, none when it is formatted already or refused.
    fn formatting(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::Formatting>(params)?;
        let (path, reader) = self.document_reader(&params.text_document.uri)?;
        let encoding = self.client.encoding;
        Ok(self.request_job(id, reader, move |shared, reader| {
            let formatted = reader.tree(shared, &path, |tree, text| match tree_format(tree, text, &stem(&path)) {
                Ok(formatted) if formatted != text => {
                    let lines = Lines::new(text);
                    let range = lines.range(text, [0, text.len() as u32], encoding);
                    vec![TextEdit::new(range, String::from_utf8_lossy(&formatted).into_owned())]
                }
                Ok(_) => Vec::new(),
                Err(refusal) => {
                    harness::log!(Level::Warn, "lsp.format_refused", text = &refusal.to_string());
                    Vec::new()
                }
            })?;
            Ok(json!(formatted))
        }))
    }

    fn document_symbols(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::DocumentSymbolRequest>(params)?;
        let uri = params.text_document.uri;
        let (path, reader) = self.document_reader(&uri)?;
        let client = self.client;
        Ok(self.request_job(id, reader, move |shared, reader| {
            let answer = reader.tree(shared, &path, |tree, text| {
                let symbols = symbols(tree);
                if client.hierarchical_symbols {
                    DocumentSymbolResponse::Nested(symbols_nested(&symbols, text, client.encoding))
                } else {
                    DocumentSymbolResponse::Flat(symbols_flat(&symbols, text, client.encoding, &uri))
                }
            })?;
            Ok(json!(answer))
        }))
    }

    /// The edits of the diagnostics in the range, every certain fix first, R-141, then the imports of the unknown
    /// names there, R-438. The diagnostics are the server's own, whatever the client sends back.
    fn code_actions(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::CodeActionRequest>(params)?;
        let uri = params.text_document.uri;
        let (path, reader) = self.document_reader(&uri)?;
        let client = self.client;
        let reading = self.names_reading();
        let wanted = params.context.only.is_none_or(|kinds| {
            kinds.iter().any(|kind| [CodeActionKind::EMPTY, CodeActionKind::QUICKFIX].contains(kind))
        });
        let answer = self.request_job(id, reader, move |shared, reader| {
            if !wanted {
                return Ok(json!([]));
            }
            let report = reader.report(shared, &path, None)?;
            let mut actions = report.actions(&uri, params.range, client);
            let unknown_names = report.unknown_names(&uri, params.range, client);
            if let ReaderSource::Loaded(loaded) = &reader.source
                && !unknown_names.is_empty()
            {
                actions.extend(shared.read(&loaded.database, |database| {
                    let file = file_held(database, &path);
                    let outside = reading.scopes(database);
                    let imports = unknown_names.iter().flat_map(|unknown| {
                        completion::import_actions(database, file, unknown, &outside, &uri, client.encoding)
                    });
                    imports.collect::<Vec<CodeAction>>()
                })?);
            }
            Ok(json!(actions))
        });
        Ok(self.names_filled_after(answer))
    }

    /// The job that answers a request about an open document from its program, `null` for a program that did not load
    /// and for an answer that waits for a later phase, whose diagnostics say why.
    fn document_job<Answer>(&self, id: RequestId, uri: &Uri, answer: Answer) -> Result<Job, (ErrorCode, String)>
    where
        Answer: Fn(&Database, SourceFile) -> Value + Send + 'static,
    {
        let (path, reader) = self.document_reader(uri)?;
        Ok(self.request_job(id, reader, move |shared, reader| {
            let ReaderSource::Loaded(loaded) = reader.source else { return Ok(Value::Null) };
            match shared.read(&loaded.database, |database| answer(database, file_held(database, &path))) {
                // The diagnostic at the declaration says so; a place is asked for at every move of the cursor.
                Err(Stop::Later(_)) => Ok(Value::Null),
                answered => answered,
            }
        }))
    }

    /// `document_job` for a request about one place, given as a byte offset.
    fn place_job<Answer>(
        &self,
        id: RequestId,
        place: TextDocumentPositionParams,
        answer: Answer,
    ) -> Result<Job, (ErrorCode, String)>
    where
        Answer: Fn(&Database, SourceFile, u32) -> Value + Send + 'static,
    {
        let encoding = self.client.encoding;
        self.document_job(id, &place.text_document.uri, move |database, file| {
            answer(database, file, answers::offset(database, file, place.position, encoding))
        })
    }

    fn inlay_hints(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::InlayHintRequest>(params)?;
        let places = self.places();
        let kinds = self.hint_kinds;
        self.document_job(id, &params.text_document.uri, move |database, file| {
            json!(hints::hints(database, file, params.range, kinds, &places))
        })
    }

    fn hover(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::HoverRequest>(params)?;
        let client = self.client;
        self.place_job(id, params.text_document_position_params, move |database, file, offset| {
            json!(answers::hover(database, file, offset, client.encoding, client.hover_markdown))
        })
    }

    fn completion(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::Completion>(params)?;
        let encoding = self.client.encoding;
        let reading = self.names_reading();
        let answer = self.place_job(id, params.text_document_position, move |database, file, offset| {
            let outside =
                Outside { paths_list: &|| reading.paths(database), scopes_read: &|| reading.scopes(database) };
            json!(completion::completion(database, file, offset, outside, encoding))
        })?;
        Ok(self.names_filled_after(answer))
    }

    fn signature_help(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::SignatureHelpRequest>(params)?;
        self.place_job(id, params.text_document_position_params, |database, file, offset| {
            json!(completion::signature_help(database, file, offset))
        })
    }

    fn names_reading(&self) -> NamesReading {
        NamesReading { shared: self.shared.clone(), platform: self.platform_overlaid() }
    }

    /// `answer`, then the reading of the public names it had no time for, in the background.
    fn names_filled_after(&self, answer: Job) -> Job {
        let NamesReading { shared, platform } = self.names_reading();
        let library = self.library.clone();
        Box::new(move |spawner| {
            answer(spawner);
            let names = shared.public_names.clone();
            let files = platform.files;
            let scope_read = move |path: &Path, text| shared.scope_read(&library, path, text);
            let filling = Filling { names, files, scope_read };
            filling.start(spawner);
        })
    }

    fn definition(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::GotoDefinition>(params)?;
        let places = self.places();
        self.place_job(id, params.text_document_position_params, move |database, file, offset| {
            json!(answers::definition(database, file, offset, &places))
        })
    }

    /// Every use in the project the document's program is checked in, as `nya query references` finds them there, and
    /// for a file outside any project in that program alone, R-442. The importers of the document need not be open, so
    /// the project's files load into a database of this request's own. The job lets go of the server's database first,
    /// and an edit or a cancel ends its search at once and its load when that is done.
    fn references(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::References>(params)?;
        let include_declaration = params.context.include_declaration;
        self.project_job(id, params.text_document_position, move |database, file, offset, places| {
            let found = answers::references(database, file, offset, include_declaration, places)?;
            Ok(ProjectAnswer { value: json!(found), renamed: None })
        })
    }

    /// The edits that rename a name in the whole project, found as `references` finds its uses.
    fn rename(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::Rename>(params)?;
        let is_versioned = self.client.versioned_edits;
        self.project_job(id, params.text_document_position, move |database, file, offset, places| {
            let Some(renamed) = rename::name_renamable(database, file, offset)? else {
                return Ok(ProjectAnswer { value: Value::Null, renamed: None });
            };
            let replacements = rename::rename_replacements(database, &renamed, &params.new_name)?;
            let origin = replacements.first().map(|declared| database.path(declared.location.file).to_path_buf());
            let changed: BTreeSet<PathBuf> =
                replacements.iter().map(|replacement| database.path(replacement.location.file).to_path_buf()).collect();
            let edits = answers::rename_edits(database, replacements, places)?;
            let origin = origin.filter(|_| !rename::is_of_local(database, file, offset));
            let renamed = origin.map(|origin| {
                let mut program: Vec<PathBuf> =
                    database.files().iter().map(|&file| database.path(file).to_path_buf()).collect();
                program.sort();
                Renamed { name: renamed.name.clone(), origin, changed, program, layout: database.layout().clone() }
            });
            Ok(ProjectAnswer { value: answers::workspace_edit(edits, is_versioned), renamed })
        })
    }

    fn rename_range(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::PrepareRenameRequest>(params)?;
        let encoding = self.client.encoding;
        self.place_job(id, params, move |database, file, offset| {
            let renamed = rename::name_renamable(database, file, offset).ok().flatten();
            json!(renamed.map(|renamed| answers::location_range(database, renamed.location, encoding)))
        })
    }

    fn semantic_tokens(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::SemanticTokensFullRequest>(params)?;
        let encoding = self.client.encoding;
        self.document_job(id, &params.text_document.uri, move |database, file| {
            json!(answers::semantic_tokens(database, query::Location { file, start: 0, end: u32::MAX }, encoding))
        })
    }

    fn semantic_tokens_of_range(&self, id: RequestId, params: Value) -> Result<Job, (ErrorCode, String)> {
        let params = request_params::<request::SemanticTokensRangeRequest>(params)?;
        let encoding = self.client.encoding;
        self.document_job(id, &params.text_document.uri, move |database, file| {
            let start = answers::offset(database, file, params.range.start, encoding);
            let end = answers::offset(database, file, params.range.end, encoding);
            json!(answers::semantic_tokens(database, query::Location { file, start, end }, encoding))
        })
    }

    /// The job that answers a question about the whole project, asked at one place of an open document. An `answer` in
    /// error is refused with its reason.
    fn project_job<Answer>(
        &self,
        id: RequestId,
        place: TextDocumentPositionParams,
        answer: Answer,
    ) -> Result<Job, (ErrorCode, String)>
    where
        Answer: Fn(&Database, SourceFile, u32, &Places) -> Result<ProjectAnswer, String> + Send + 'static,
    {
        let (path, mut reader) = self.document_reader(&place.text_document.uri)?;
        // What it is refused is of the search's own database, and leaves nothing undone in the program.
        reader.has_refused = RefusalFlag::default();
        let search = ProjectSearch {
            request: id.clone(),
            path,
            position: place.position,
            places: self.places(),
            platform: self.platform_overlaid(),
            executor: self.executor.clone(),
            revision: self.shared.revision.load(Ordering::Acquire),
        };
        Ok(self.request_job(id, reader, move |shared, reader| {
            let ReaderSource::Loaded(Loaded { database, .. }) = reader.source else { return Ok(Value::Null) };
            let layout = database.layout().clone();
            drop(database);
            let place_answer = |database: &Database, file, offset| answer(database, file, offset, &search.places);
            let found = search.run(shared, layout, place_answer)?.map_err(Stop::Refused)?;
            let checked = found.renamed.map_or(Ok(()), |renamed| search.rename_check(shared, &renamed));
            // It read files, and an edit or a cancel since then comes before what it says.
            search.wanted(shared)?;
            checked.map(|()| found.value)
        }))
    }

    fn places(&self) -> Places {
        let open = self.documents.iter().map(|(path, document)| {
            (path.clone(), OpenDocument { uri: document.uri.clone(), version: document.version })
        });
        Places { open: open.collect(), encoding: self.client.encoding }
    }
}

/// The public names a request offers to import, read as it needs them.
struct NamesReading {
    shared: Arc<Shared>,
    /// Its files hold the open documents' texts.
    platform: Platform,
}

impl NamesReading {
    /// Every file of the project and of the toolchain that an import may name.
    fn paths(&self, database: &Database) -> Vec<PathBuf> {
        let layout = database.layout();
        let mut paths = self.directories_listed(layout, |directories| self.shared.public_names.paths(directories));
        let clashing = loader::scopes_clashing(self.platform.files.as_ref(), layout);
        paths.retain(|path| !clashing.iter().any(|place| path.starts_with(place)));
        paths
    }

    /// The names of those files that are read, after reading as many of the others as a request has time for.
    fn scopes(&self, database: &Database) -> Vec<Arc<OutsideScope>> {
        let layout = database.layout();
        let names = &self.shared.public_names;
        let mut scopes = self.directories_listed(layout, |directories| {
            let scope_read = |path: &Path, text| self.shared.scope_read(&layout.library, path, text);
            names.files_read(self.platform.files.as_ref(), scope_read, public_names::REQUEST_BYTES_MAX);
            names.scopes(directories)
        });
        let clashing = loader::scopes_clashing(self.platform.files.as_ref(), layout);
        scopes.retain(|scope| !clashing.iter().any(|place| scope.path.starts_with(place)));
        scopes
    }

    /// What `read` gives of the directories whose files are offered, listed, in the order their names are read: the
    /// project's, none for a file outside any, R-442, then those of the toolchain's `lib/`, `std/`, `language/` and
    /// `bindings/` before its other scopes.
    fn directories_listed<Answer>(&self, layout: &Layout, read: impl FnOnce(&[&Path]) -> Answer) -> Answer {
        let library = &layout.library;
        let projects = Projects::new(self.platform.files.as_ref(), &library.root);
        let mut project = layout.project.clone();
        let is_project = projects.is_project(&mut project);
        let mut directories: Vec<PathBuf> = is_project.then_some(project).into_iter().collect();
        directories.extend([library.std(), library.language(), library.bindings()]);
        let is_other = |scope: &&String| ![loader::STD_DIRECTORY, loader::LANGUAGE_DIRECTORY].contains(&scope.as_str());
        let others = library.scopes.iter().filter(is_other);
        directories.extend(others.map(|scope| library.root.join(scope)));
        let directories: Vec<&Path> = directories.iter().map(PathBuf::as_path).collect();
        self.shared.public_names.directories_list(projects, &directories);
        read(&directories)
    }
}

/// An answer about the whole project; `renamed` for a rename of a name that another file can use.
struct ProjectAnswer {
    value: Value,
    renamed: Option<Renamed>,
}

/// A rename of `name` that other files could use: the file that declares it, `origin`, the files it edits, `changed`,
/// and those it looked for uses in, `program`, sorted, loaded with `layout`.
struct Renamed {
    name: String,
    origin: PathBuf,
    changed: BTreeSet<PathBuf>,
    program: Vec<PathBuf>,
    layout: Layout,
}

/// The files of a rename's program and those of them that it edits, each sorted, and the one that declares the name,
/// all by `canonical`; `edited` are the paths of those it edits, without links.
struct RenamedFiles<'renamed, 'files> {
    canonical: &'renamed mut CanonicalFiles<'files>,
    program: &'renamed [CanonicalFile<'renamed>],
    targets: &'renamed [CanonicalFile<'renamed>],
    origin: &'renamed CanonicalFile<'renamed>,
    edited: BTreeSet<Cow<'renamed, Path>>,
}

const _: () = assert!(size_of::<RenamedFiles<'static, 'static>>() == 72);

/// A question about the whole project, asked at one place of an open document.
struct ProjectSearch {
    request: RequestId,
    path: PathBuf,
    position: lsp_types::Position,
    places: Places,
    /// Its files hold the open documents' texts.
    platform: Platform,
    executor: Arc<dyn Executor>,
    /// `Shared::revision` when it was asked.
    revision: u64,
}

impl ProjectSearch {
    /// `answer` over a database of every file of the project, whatever is open, R-442. One that cannot be read could
    /// hold a use, so it refuses.
    fn run<Answer>(
        &self,
        shared: &Shared,
        layout: Layout,
        answer: impl Fn(&Database, SourceFile, u32) -> Answer,
    ) -> Result<Answer, Stop> {
        let found = shared.catch_job(|| {
            self.wanted(shared)?;
            let mut roots = self.project_files(&layout)?;
            roots.push(self.path.clone());
            self.wanted(shared)?;
            let library = layout.library.root.clone();
            let mut loaded = loaded_empty(shared, layout, self.executor.as_ref(), &roots);
            let refreshed = shared.catch(|| loaded.refresh(&self.platform, self.executor.as_ref()));
            if let Some(import) = loaded.import_later {
                return Err(Stop::Refused(import.reason(&loaded.database)));
            }
            refreshed?;
            let project = loaded.database;
            for &file in project.files() {
                let path = project.path(file);
                if let SourceText::Failed(error) = project.text(file)
                    && (!path.starts_with(&library) || roots.iter().any(|root| root == path))
                {
                    return Err(Stop::Failed(format!("`{}` cannot be read: {error}", path.display())));
                }
            }
            if let Some(running) = lock(&shared.requests).get_mut(&self.request) {
                *running = Running { token: project.read_token(), project: true };
            }
            self.wanted(shared)?;
            shared.read(&project, |database| {
                let file = file_held(database, &self.path);
                answer(database, file, answers::offset(database, file, self.position, self.places.encoding))
            })
        });
        // Why the client no longer wants the answer comes before what the job met.
        self.wanted(shared)?;
        found
    }

    /// Refuses a rename that would be done in part, R-005. Every file is taken where its links lead.
    ///
    /// 1. `project_left` finds a link by which the document or a file it edits is written in a project that is not its
    ///    own.
    /// 2. `OwnProject::refusal` finds a file it edits that is no file of the document's project, whose importers were
    ///    not read.
    /// 3. `file_named_twice` finds a file it edits that the program has under two paths, whose uses it cannot join.
    /// 4. `importer_outside` finds a file that was not read and could use the name, or a link to a file it edits.
    fn rename_check(&self, shared: &Arc<Shared>, renamed: &Renamed) -> Result<(), Stop> {
        let files = self.platform.files.as_ref();
        let library = canonical_or_written(files, &renamed.layout.library.root);
        let projects = Projects::new(files, &library);
        let mut canonical = CanonicalFiles::new(files);
        let own = canonical.file(&self.path);
        let own_project = projects.project_above(canonical.directory_of(&own));
        let mut program: Vec<CanonicalFile<'_>> = renamed.program.iter().map(|path| canonical.file(path)).collect();
        let changed = || renamed.changed.iter().filter_map(|path| renamed.program.binary_search(path).ok());
        let mut edited = BTreeSet::new();
        let mut left = project_left(projects, &self.path, &canonical.path_from(&self.path, &own));
        for place in changed() {
            let written = &renamed.program[place];
            let stands = canonical.path_from(written, &program[place]);
            left = left.or_else(|| project_left(projects, written, &stands));
            edited.insert(stands);
        }
        if let Some(followed) = left {
            return Err(Stop::Refused(link_message(&followed)));
        }
        let mut targets: Vec<CanonicalFile<'_>> = changed().map(|place| program[place].clone()).collect();
        targets.sort();
        targets.dedup();
        let project = OwnProject { projects, directory: own_project.as_deref() };
        if let Some(reason) = project.refusal(&canonical, &targets) {
            return Err(Stop::Refused(reason));
        }
        if let Some(named) = file_named_twice(&renamed.program, &program, &targets) {
            let (first, second) = (named.first.display(), named.second.display());
            let reason = format!("`{first}` and `{second}` are one file, and no rename follows the uses of both paths");
            return Err(Stop::Refused(reason));
        }
        program.sort();
        let origin = canonical.file(&renamed.origin);
        let known =
            RenamedFiles { canonical: &mut canonical, program: &program, targets: &targets, origin: &origin, edited };
        let importer = match self.importer_outside(shared, renamed, known) {
            Ok(Some(importer)) => importer,
            Ok(None) => return Ok(()),
            Err(SearchEnd::Stopped) => return self.wanted(shared).and(Err(Stop::Cancelled)),
            Err(SearchEnd::Linked(followed)) => return Err(Stop::Refused(link_message(&followed))),
            Err(SearchEnd::Unread(UnreadPlace { path, link, error })) => {
                let path = path.display();
                let by_link =
                    link.map_or(String::new(), |link| format!(", which the link `{}` leads to,", link.display()));
                let reason =
                    format!("`{path}`{by_link} cannot be read, and it could lead to a use of the name: {error}");
                return Err(Stop::Refused(reason));
            }
        };
        let path = importer.path.display();
        let stands = canonical.file(&importer.path);
        let stands = canonical.path(&stands);
        let shown = match stands == importer.path {
            true => format!("`{path}`"),
            false => format!("`{path}`, which leads to `{}`,", stands.display()),
        };
        Err(Stop::Refused(match own_project {
            _ if importer.of_program => {
                format!("{shown} finds its imports from a second directory, where the name could mean something else")
            }
            Some(own) => format!("{shown} could use the name and is no file of the project `{}`", own.display()),
            None => format!(
                "{shown} could use the name and is not read with this file: a `build.nl` beside it makes them one \
                 project"
            ),
        }))
    }

    /// A file that the rename leaves behind: one that is not in its `program` and could use the name as one of the
    /// `targets` has it. An import names nothing above the directory it resolves from, so `import_roots` gives where
    /// such a file may be. The error names what is there and cannot be read.
    fn importer_outside(
        &self,
        shared: &Arc<Shared>,
        renamed: &Renamed,
        RenamedFiles { canonical, program, targets, origin, edited }: RenamedFiles<'_, '_>,
    ) -> Result<Option<Importer>, SearchEnd> {
        let files = self.platform.files.as_ref();
        let shipped = &renamed.layout.library;
        let library = canonical_or_written(files, &shipped.root);
        let home = self.platform.environment.variable(HOME_VARIABLE);
        // A link and what it leads to stand below other directories each.
        let written = renamed.changed.iter().filter_map(|path| path.parent());
        let written: BTreeSet<&Path> = written.collect();
        let mut declaring: BTreeSet<PathBuf> =
            written.into_iter().map(|directory| canonical_or_written(files, directory)).collect();
        declaring.extend(targets.iter().map(|target| canonical.directory_of(target).to_path_buf()));
        let is_shipped = declaring.iter().any(|directory| directory.starts_with(&library));
        let folder = |scope: &String| canonical_or_written(files, &library.join(scope));
        let asked = RootsAsked {
            projects: Projects::new(files, &library),
            edited,
            declaring,
            home: home.map(|home| canonical_or_written(files, Path::new(&home))),
            folders: if is_shipped { shipped.scopes.iter().map(folder).collect() } else { Vec::new() },
            is_stopped: self.stop_check(shared),
        };
        let own = canonical_or_written(files, &renamed.layout.project);
        for ImportRoot { directory, mut starts } in import_roots(&asked)? {
            let is_own = directory == own;
            if is_own {
                starts.retain(|path| program.binary_search(&canonical.file_unlinked(path)).is_err());
            }
            if starts.is_empty() {
                continue;
            }
            let layout = Layout { project: directory, ..renamed.layout.clone() };
            let search = ImporterSearch {
                layout: &layout,
                starts,
                program,
                targets,
                origin,
                is_own,
                name: &renamed.name,
                canonical,
                is_stopped: asked.is_stopped.clone(),
            };
            let importer = importer_find(&self.platform, self.executor.as_ref(), search)?;
            if importer.is_some() {
                return Ok(importer);
            }
        }
        Ok(None)
    }

    /// Whether `wanted` ends the request, for the threads that search for it.
    fn stop_check(&self, shared: &Arc<Shared>) -> StopCheck {
        let (shared, request, revision) = (shared.clone(), self.request.clone(), self.revision);
        Arc::new(move || shared.request_stop(&request, revision).is_some())
    }

    /// Whether the client still waits and no text changed since it asked.
    fn wanted(&self, shared: &Shared) -> Result<(), Stop> {
        shared.request_stop(&self.request, self.revision).map_or(Ok(()), Err)
    }

    /// The project's files, among them the documents of it never saved, since `platform` lists them; none outside a
    /// project. A document behind a symbolic link has a second path, by which the project's files name it, so its uses
    /// are not looked for.
    fn project_files(&self, layout: &Layout) -> Result<Vec<PathBuf>, Stop> {
        let projects = Projects::new(self.platform.files.as_ref(), &layout.library.root);
        let own = projects.file_place(&self.path, Path::new("/"));
        if own.is_in_project
            && own.directory == layout.project
            && let Some(stands) = projects.place_behind_link(&layout.project, &self.path)
        {
            let (path, stands) = (self.path.display(), stands.display());
            return Err(Stop::Failed(format!("`{path}` is reached through a symbolic link: open `{stands}` instead")));
        }
        projects.sources(&layout.project, &self.path).map_err(|unread| match unread {
            SourcesUnread::Unlisted(path, error) => {
                Stop::Failed(format!("`{}` cannot be read: {error}", path.display()))
            }
            SourcesUnread::Later(path, phase) => {
                Stop::Refused(format!("{}, which `{}` needs", later_message(phase), path.display()))
            }
        })
    }
}

/// The link by which the path `written` lies in a project that the file is not in, which `stands` without links.
fn project_left(projects: Projects<'_>, written: &Path, stands: &Path) -> Option<LinkFollowed> {
    if written == stands {
        return None;
    }
    let files = projects.files;
    let is_left = |around: &&Path| {
        projects.is_project(&mut around.to_path_buf()) && !stands.starts_with(canonical_or_written(files, around))
    };
    let left = written.ancestors().skip(1).find(is_left)?;
    let below = written.ancestors().take_while(|&path| path != left);
    let link = below.filter(|path| files.is_symlink(path)).last()?;
    Some(LinkFollowed { link: link.to_path_buf(), target: canonical_or_written(files, link) })
}

fn link_message(LinkFollowed { link, target }: &LinkFollowed) -> String {
    let (link, target) = (link.display(), target.display());
    format!(
        "`{link}` is a symbolic link to `{target}`, and a use of the name that goes through it could be left behind"
    )
}

/// The project of the document that a rename is asked in, `None` for one in none.
struct OwnProject<'files> {
    projects: Projects<'files>,
    directory: Option<&'files Path>,
}

const _: () = assert!(size_of::<OwnProject<'static>>() == 48);

impl OwnProject<'_> {
    /// Why no rename edits one of the sorted `targets` that is not in this project: other files could import it.
    fn refusal(&self, canonical: &CanonicalFiles<'_>, targets: &[CanonicalFile<'_>]) -> Option<String> {
        let same_directory = |left: &CanonicalFile<'_>, right: &CanonicalFile<'_>| {
            canonical.directory_of(left) == canonical.directory_of(right)
        };
        for of_directory in targets.chunk_by(same_directory) {
            let project = self.projects.project_above(canonical.directory_of(&of_directory[0]));
            if project.as_deref() == self.directory {
                continue;
            }
            let path = canonical.path(&of_directory[0]);
            let path = path.display();
            if let Some(project) = project {
                let project = project.display();
                return Some(format!("`{path}` is of the project `{project}`, whose files could use the name too"));
            }
            let own = self.directory?.display();
            return Some(format!("`{path}` is outside the project `{own}`, where other files could use the name"));
        }
        None
    }
}

/// What `nya check` says of something `phase` brings.
fn later_message(phase: &str) -> String {
    format!("not supported yet: {phase}")
}

/// A request's error for why its job stopped.
fn stop_error(stop: Stop) -> (ErrorCode, String) {
    match stop {
        Stop::Cancelled => (ErrorCode::RequestCanceled, "cancelled by the client".to_owned()),
        Stop::Edited => (ErrorCode::ContentModified, "the document changed".to_owned()),
        Stop::Later(phase) => (ErrorCode::InternalError, later_message(phase)),
        Stop::Failed(message) | Stop::OutOfMemory(message) => (ErrorCode::InternalError, message),
        Stop::Refused(reason) => (ErrorCode::RequestFailed, reason),
    }
}

fn request_params<Method: request::Request>(params: Value) -> Result<Method::Params, (ErrorCode, String)> {
    serde_json::from_value(params).map_err(|error| (ErrorCode::InvalidParams, error.to_string()))
}

fn notification_params<Method: notification::Notification>(
    params: Value,
) -> Result<Method::Params, (ErrorCode, String)> {
    serde_json::from_value(params).map_err(|error| (ErrorCode::InvalidParams, error.to_string()))
}

/// The name a file's scope line states, its file's stem, R-238.
fn stem(path: &Path) -> String {
    path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

// --------------------------------------------------------------------------------------------------------- programs

/// What the server's live invariants read between two messages, COMPILER_SPEC, Live invariants; it is idle while no job
/// runs.
pub struct ServerState<'run> {
    server: &'run LanguageServer,
    is_idle: bool,
}

impl<'run> ServerState<'run> {
    pub const LAWS: &'run [Law<Self>] = &[
        Law { name: "lsp.requests_answered_once", check: LawCheck::Always(requests_answered) },
        Law { name: "lsp.documents_held_by_a_program", check: LawCheck::Always(documents_held) },
        Law { name: "lsp.checks_of_this_revision", check: LawCheck::Always(checks_current) },
        Law { name: "lsp.document_open", check: LawCheck::Sometimes(document_open) },
        Law { name: "lsp.request_answered", check: LawCheck::Sometimes(request_answered) },
    ];
}

/// No request is answered twice, and once no job runs none is left unanswered.
fn requests_answered(state: &ServerState<'_>, _: &Sample, broken: &mut Broken) {
    let shared = &state.server.shared;
    // The answers first: a job may answer in between, never read a request.
    let answered = shared.requests_answered.load(Ordering::Acquire);
    let read = shared.requests_read.load(Ordering::Acquire);
    let running = lock(&shared.requests).len();
    if answered > read || state.is_idle && (answered < read || running > 0) {
        broken.item(|| format!("{read} requests read, {answered} answered, {running} noted as running"));
    }
}

/// Every open document belongs to a program, but after an update that stopped, which ended them all.
fn documents_held(state: &ServerState<'_>, sample: &Sample, broken: &mut Broken) {
    if state.server.is_dropped() {
        return;
    }
    sample.each(&state.server.documents, |_, (path, _)| {
        if !state.server.programs.values().any(|program| program.holds(path)) {
            broken.item(|| path.display().to_string());
        }
    });
}

/// Each file the server gives diagnostics of belongs to a program it holds, or to an open document after an update that
/// stopped, and no check is of a later revision.
fn checks_current(state: &ServerState<'_>, sample: &Sample, broken: &mut Broken) {
    sample.each(&*lock(&state.server.shared.checked), |_, (path, file)| {
        let server = state.server;
        let CheckRound { root, generation, .. } = &*file.round;
        let is_held = server.programs.contains_key(root) || server.is_dropped();
        if !is_held || *generation > server.generation {
            broken
                .item(|| format!("{} of {} at {generation} of {}", path.display(), root.display(), server.generation));
        }
    });
}

fn document_open(state: &ServerState<'_>) -> bool {
    !state.server.documents.is_empty()
}

fn request_answered(state: &ServerState<'_>) -> bool {
    state.server.shared.requests_answered.load(Ordering::Acquire) > 0
}

/// The changed files' texts, `None` for a file that does not exist.
type Texts = BTreeMap<PathBuf, Option<SourceText>>;

/// The program of one open file.
struct Program {
    root: PathBuf,
    loaded: Loaded,
    /// Where its imports name a file that does not stand there: the directory beside it is the scope, or neither is
    /// there and the import is missing.
    unfiled: BTreeSet<ImportPath>,
    /// Why following its imports failed, something a later phase brings, a panic or refused memory: the root alone is
    /// shown then, and the next update follows them again.
    failure: Option<Failed>,
    has_refused: RefusalFlag,
    round: Arc<CheckRound>,
}

/// Whether work of one program was refused memory since `LanguageServer::programs_update` last ran it: its database may
/// hold what that left undone, and the client shows the refusal, until it begins a revision and is checked again.
#[derive(Clone, Default)]
struct RefusalFlag(Arc<AtomicBool>);

impl RefusalFlag {
    fn note(&self, stop: &Stop) {
        if matches!(stop, Stop::OutOfMemory(_)) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn get(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    fn clear(&self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A load's failure and the root's text.
#[derive(Clone)]
struct Failed {
    message: String,
    text: Arc<Vec<u8>>,
}

impl Program {
    /// The program `nya check` loads for the file at `place`.
    fn load(
        shared: &Shared,
        platform: &Platform,
        executor: &dyn Executor,
        library: &Library,
        place: &FilePlace,
    ) -> Self {
        let root = place.file.clone();
        let layout = Layout { library: library.clone(), project: place.directory.clone() };
        let loaded = loaded_empty(shared, layout, executor, std::slice::from_ref(&root));
        let round = CheckRound::new(root.clone(), 0, Arc::default());
        let has_refused = RefusalFlag::default();
        let mut program = Self { root, loaded, unfiled: BTreeSet::new(), failure: None, has_refused, round };
        program.follow(shared, platform, executor);
        program
    }

    /// Begins the checks of its inputs as they stand, which outdates those before.
    fn round_begin(&mut self, generation: u64) {
        self.round.outdate();
        let before = &self.round.files;
        let files = if **before == *self.loaded.files { before.clone() } else { self.loaded.files.as_slice().into() };
        self.round = CheckRound::new(self.root.clone(), generation, files);
    }

    /// Brings its files to what its imports name, `Loaded::refresh`, which reads only those it does not hold, and holds
    /// what each declares of precedence, so that an edit of a body asks no other file for it.
    fn follow(&mut self, shared: &Shared, platform: &Platform, executor: &dyn Executor) {
        let _span = harness::probe!("lsp.load");
        let unfiled = shared.catch(|| {
            self.loaded.refresh(platform, executor);
            self.loaded.database.precedence_hold();
            imports_unfiled(&self.loaded.database)
        });
        self.failure = match unfiled {
            Ok(unfiled) => {
                self.unfiled = unfiled;
                None
            }
            Err(stop) => {
                self.has_refused.note(&stop);
                let text = Arc::new(platform.files.read(&self.root).unwrap_or_default());
                Some(Failed { message: stop_error(stop).1, text })
            }
        };
        harness::log!(Level::Debug, "lsp.program", text = &self.root.to_string_lossy());
        harness::log!(
            Level::Debug,
            "lsp.program_files",
            self.loaded.database.files().len() as u64,
            self.unfiled.len() as u64
        );
    }

    /// The directory its imports resolve from.
    fn directory(&self) -> &Path {
        &self.loaded.database.layout().project
    }

    /// Whether it shows the file at `path`.
    fn holds(&self, path: &Path) -> bool {
        match self.failure {
            None => self.loaded.database.file(path).is_some(),
            Some(_) => self.root == path,
        }
    }

    /// Whether it reads the file at `path` declaration by declaration, `Database::is_outlined`.
    fn is_outlined(&self, shared: &Shared, path: &Path) -> bool {
        let is_outlined = |database: &Database| database.file(path).is_some_and(|file| database.is_outlined(file));
        let read = || shared.read(&self.loaded.database, is_outlined).inspect_err(|stop| self.has_refused.note(stop));
        self.failure.is_none() && read().unwrap_or(false)
    }

    /// The files it shows, by path.
    fn files(&self) -> Vec<PathBuf> {
        match self.failure {
            None => self.paths_read().cloned().collect(),
            Some(_) => vec![self.root.clone()],
        }
    }

    /// Whether it read exactly this of the file at `path`.
    fn read(&self, path: &Path, text: &Option<SourceText>) -> bool {
        match self.loaded.database.file(path) {
            Some(file) => text.as_ref() == Some(self.loaded.database.text(file)),
            None => text.is_none() && self.may_name(path),
        }
    }

    fn paths_read(&self) -> impl Iterator<Item = &PathBuf> {
        self.loaded.database.files().iter().map(|file| file.path(&self.loaded.database))
    }

    /// Whether a change of these files can change it; what a failed load did not reach is not known, so any can.
    fn changed_by(&self, changed: &BTreeSet<PathBuf>) -> bool {
        self.failure.is_some() || changed.iter().any(|path| self.holds(path) || self.may_name(path))
    }

    /// Whether a file at `path` can be one that an import without a file of its own names, R-021, or the prelude, which
    /// no import names, where it was not found.
    fn may_name(&self, path: &Path) -> bool {
        self.unfiled_naming(path).next().is_some()
            || self.prelude() == path && self.loaded.database.file(path).is_none()
    }

    fn prelude(&self) -> PathBuf {
        self.loaded.database.layout().library.language_file(PRELUDE_FILE)
    }

    fn unfiled_naming(&self, path: &Path) -> impl Iterator<Item = &ImportPath> {
        self.unfiled.iter().filter(move |import| import.file == path || path.starts_with(&import.directory))
    }

    /// Whether a load would read the file at `path`, which it does not hold: one its imports missed, or one added to a
    /// directory whose scope they name. A file such a scope leaves out, as beside an `index.nl`, is none.
    fn would_read(&self, files: &dyn FileSystem, path: &PathBuf) -> bool {
        let is_imported = || {
            let mut unfiled = self.unfiled_naming(path);
            unfiled.any(|import| loader::import_files(self.projects(files), import.clone()).contains(path))
        };
        self.loaded.database.file(path).is_none() && (is_imported() || self.prelude() == *path && files.exists(path))
    }

    fn projects<'files>(&'files self, files: &'files dyn FileSystem) -> Projects<'files> {
        Projects::new(files, &self.loaded.database.layout().library.root)
    }

    /// The directories that stand as scopes in the scope of another, R-021.
    fn directories_inner(&self) -> impl Iterator<Item = &PathBuf> {
        let database = &self.loaded.database;
        let held = database.directories().iter().flat_map(|directory| directory.held(database));
        held.filter_map(|target| match target {
            ScopeTarget::Directory(inner) => Some(inner.path(database)),
            ScopeTarget::File(_) => None,
        })
    }

    /// Whether the file at `path`, whose text is given, is a `build.nl` that came to a directory whose files stand in
    /// the scope of one above it, or one that went from below such a scope: the project it makes takes its files out of
    /// the scope, R-442. An edit of its text moves none.
    fn scope_moves(&self, path: &Path, text: Option<&SourceText>) -> bool {
        if !is_project_mark(path) {
            return false;
        }
        match text {
            Some(_) => self.directories_inner().any(|directory| path.parent() == Some(directory)),
            None => self.may_name(path),
        }
    }

    /// Every path whose change on disk changes it: the files it read, those a load would read now, and each `build.nl`
    /// that takes a directory out of a scope it read.
    fn paths(&self, files: &dyn FileSystem) -> BTreeSet<PathBuf> {
        let mut paths: BTreeSet<PathBuf> =
            self.paths_read().chain([&self.root]).cloned().chain([self.prelude()]).collect();
        let projects = self.projects(files);
        paths.extend(self.unfiled.iter().flat_map(|import| loader::import_files(projects, import.clone())));
        let inner_projects = self.directories_inner().filter(|&directory| projects.is_project(&mut directory.clone()));
        paths.extend(inner_projects.map(|directory| directory.join(BUILD_FILE)));
        paths
    }

    /// Writes the changed files it holds into its database, which ends the readers of the revision before, and
    /// follows its imports again when a file names others, one it missed or of its directories appeared, one it held
    /// went or a project in its directories came or went, COMPILER_SPEC, Packages and the loader. False when no text it
    /// holds changed.
    fn edit(&mut self, shared: &Shared, platform: &Platform, executor: &dyn Executor, changed: &Texts) -> bool {
        let is_new = |path: &PathBuf| self.would_read(platform.files.as_ref(), path);
        let has_scope_moved = changed.iter().any(|(path, text)| self.scope_moves(path, text.as_ref()));
        let mut follow = self.failure.is_some() || has_scope_moved || changed.keys().any(is_new);
        let database = &mut self.loaded.database;
        let mut files = Vec::new();
        let mut paths = Vec::new();
        let mut texts = Vec::new();
        for (path, text) in changed {
            let Some(file) = database.file(path) else { continue };
            let Some(text) = text else {
                follow = true;
                continue;
            };
            if database.text(file) != text {
                files.push(file);
                paths.push(path.clone());
                texts.push(text.clone());
            }
        }
        if !follow && paths.is_empty() {
            return false;
        }
        self.round.outdate();
        let loaded = &mut self.loaded;
        let moved = shared.catch(|| {
            let before: Vec<FileHead> = files.iter().map(|&file| loaded.database.file_head(file)).collect();
            loaded.database.apply_edit(&paths, texts);
            let is_moved = files.iter().zip(before).all(|(&file, before)| imports_move(loaded, file, &before));
            let trees_before = loaded.database.trees_cap();
            let state = FrontendState { database: &loaded.database, files: &files, trees_before, instances: &[] };
            platform.invariants.laws_check("lsp.revision", &state, FrontendState::LAWS);
            is_moved
        });
        follow |= !matches!(moved, Ok(true));
        if moved.is_err() {
            // The parser crashed over the text before or the one after, and an edit compares both: a new database.
            let layout = self.loaded.database.layout().clone();
            self.close();
            self.loaded = loaded_empty(shared, layout, executor, std::slice::from_ref(&self.root));
        }
        if follow {
            self.follow(shared, platform, executor);
        }
        true
    }

    /// Ends its readers and waits for them, before it is dropped.
    fn close(&mut self) {
        self.round.outdate();
        let database = &mut self.loaded.database;
        database.readers_cancel();
        harness::counter!("lsp.cache_hits", database.cache_hits());
        harness::counter!("lsp.tree_bytes_peak", database.trees_peak().bytes);
    }

    /// A job's own handle on it.
    fn reader(&self) -> Reader {
        let source = match &self.failure {
            None => ReaderSource::Loaded(Loaded {
                database: self.loaded.database.clone(),
                files: Vec::new(),
                imports_refused: self.loaded.imports_refused.clone(),
                import_later: None,
                roots: Arc::default(),
            }),
            Some(failed) => ReaderSource::Failed(failed.clone()),
        };
        Reader { source, has_refused: self.has_refused.clone() }
    }
}

/// The program of `roots` before its first load, which knows the C libraries the toolchain ships and compiles shaders.
fn loaded_empty(shared: &Shared, layout: Layout, executor: &dyn Executor, roots: &[PathBuf]) -> Loaded {
    let mut loaded = Loaded::new(layout, executor.thread_count(), roots, shared.shader_compiler);
    loaded.database.libraries_install(shared.libraries.clone());
    loaded
}

/// The imports of a program that name no file it holds, `Program::unfiled`.
fn imports_unfiled(database: &Database) -> BTreeSet<ImportPath> {
    let mut unfiled = BTreeSet::new();
    for &file in database.files() {
        for (import, _) in &database.file_head(file).imports {
            if let Ok(path) = loader::import_resolve(database.layout(), import)
                && database.file(&path.file).is_none()
            {
                unfiled.insert(path);
            }
        }
    }
    unfiled
}

/// Moves the loader's diagnostics of `file`'s imports to where the edit left them; false when the file no longer names
/// the same imports and the same files to embed, R-105, in the same order, or names `context` in a program without it.
fn imports_move(loaded: &mut Loaded, file: SourceFile, before: &FileHead) -> bool {
    let after = loaded.database.file_head(file);
    let before_paths = before.imports.iter().map(|(path, _)| path);
    if !before_paths.eq(after.imports.iter().map(|(path, _)| path)) || before.embeds != after.embeds {
        return false;
    }
    if loader::context_is_awaited(&loaded.database, file) {
        return false;
    }
    let refused = loaded.imports_refused.iter_mut().filter(|import| import.file == file);
    for label in refused.flat_map(|import| &mut import.diagnostic.labels) {
        let moved = before.imports.iter().position(|(_, span)| *span == [label.span.start, label.span.end]);
        if let Some(index) = moved {
            [label.span.start, label.span.end] = after.imports[index].1;
        }
    }
    true
}

/// A job's view of a program.
struct Reader {
    source: ReaderSource,
    has_refused: RefusalFlag,
}

#[expect(clippy::large_enum_variant, reason = "a job holds one, and a box would be a call to the allocator each")]
enum ReaderSource {
    Loaded(Loaded),
    /// The program failed to load: its root's text alone.
    Failed(Failed),
}

impl Reader {
    /// Runs `read` over the tree and the text of the file at `path`.
    fn tree<Answer>(
        &self,
        shared: &Shared,
        path: &Path,
        read: impl Fn(&SyntaxTree, &[u8]) -> Answer,
    ) -> Result<Answer, Stop> {
        match &self.source {
            ReaderSource::Loaded(loaded) => shared.read(&loaded.database, |database| {
                let file = file_held(database, path);
                database.syntax_tree(file, |tree| read(tree, database.text(file).bytes()))
            }),
            ReaderSource::Failed(Failed { text, .. }) => {
                shared.catch(|| read(&parse(text, FileId(0), &stem(path)), text))
            }
        }
    }

    /// What `nya check` reports in the file at `path`, `Loaded::file_check_by`, and what the checker could not check.
    /// `failure_before` is one met before the file's check, which any of the whole file after it repeats, `Report::fail`.
    fn report(&self, shared: &Shared, path: &Path, failure_before: Option<String>) -> Result<Report, Stop> {
        let loaded = match &self.source {
            ReaderSource::Loaded(loaded) => loaded,
            ReaderSource::Failed(Failed { message, text }) => {
                let mut report = Report::new(text.clone());
                match self.tree(shared, path, |tree, _| tree.diagnostics.clone()) {
                    Ok(diagnostics) => report.diagnostics = diagnostics,
                    // The parser's own crash, which ended the load too: `message` names it.
                    Err(stop) if stop.failure().is_some() && !matches!(stop, Stop::OutOfMemory(_)) => {}
                    Err(stop) => return Err(stop),
                }
                report.fail(0, message.clone());
                return Ok(report);
            }
        };
        let database = &loaded.database;
        let file = shared.read(database, |database| file_held(database, path))?;
        let mut report = Report::new(match loaded.database.text(file) {
            SourceText::Read(text) => text.clone(),
            SourceText::Failed(_) => Arc::default(),
        });
        if let Some(message) = failure_before {
            report.fail(0, message);
        }
        report.diagnostics = loaded.file_check_by(file, &mut |at, step| match shared.read(&loaded.database, step) {
            Ok(found) => {
                // `nya check` refuses the program for the first of these, R-081.
                if let Some(phase) = found.waits_for {
                    report.fail(at, later_message(phase));
                }
                Ok(Some(found))
            }
            Err(stop @ Stop::OutOfMemory(_)) => Err(stop),
            Err(stop) => {
                let Some(message) = stop.failure() else { return Err(stop) };
                report.fail(at, message);
                Ok(None)
            }
        })?;
        for diagnostic in &mut report.diagnostics {
            diagnostic.spans_map(|span| match database.diagnostic_file(file, span.file) {
                named if named == file => diagnostic::Span { file: FileId(0), ..span },
                named => {
                    report.named.entry(span.file).or_insert_with(|| NamedFile::new(database, named));
                    span
                }
            });
        }
        Ok(report)
    }
}

/// The file at `path` of a program the server found to hold it; no edit removes a file.
fn file_held(database: &Database, path: &Path) -> SourceFile {
    match database.file(path) {
        Some(file) => file,
        None => panic!("a program lost its file `{}`", path.display()),
    }
}

// ---------------------------------------------------------------------------------------------------------- reports

/// A place the server could not check: its bytes and why.
struct Failure {
    bytes: [u32; 2],
    message: String,
}

const _: () = assert!(size_of::<Failure>() == 32);

fn failure_published(range: lsp_types::Range, message: String) -> lsp_types::Diagnostic {
    lsp_types::Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some(DIAGNOSTIC_SOURCE.to_owned()),
        message,
        ..lsp_types::Diagnostic::default()
    }
}

/// One file's diagnostics over the text they were found in.
struct Report {
    text: Arc<Vec<u8>>,
    /// `text`'s, built once something is placed in it: most files report nothing.
    lines: OnceLock<Lines>,
    diagnostics: Vec<Diagnostic>,
    failures: Vec<Failure>,
    /// The other files the diagnostics point into; the report's own is `FileId(0)`.
    named: BTreeMap<FileId, NamedFile>,
}

/// What each report is held to before it is published.
const REPORT_LAWS: &[Law<Report>] =
    &[Law { name: "lsp.diagnostics_inside_their_files", check: LawCheck::Always(report_inside) }];

fn report_inside(report: &Report, sample: &Sample, broken: &mut Broken) {
    let length_of = |file| Some(report.named.get(&file).map_or(&report.text, |named| &named.text).len());
    labels_check(&report.diagnostics, length_of, LawRead { shown: &"the report", sample, broken });
}

/// Another file a report's diagnostics point into.
struct NamedFile {
    uri: Uri,
    text: Arc<Vec<u8>>,
    lines: Lines,
}

impl NamedFile {
    fn new(database: &Database, file: SourceFile) -> Self {
        let path = database.path(file);
        let Some(uri) = path_uri(path) else { panic!("`{}` is no path of a file URI", path.display()) };
        let text = Arc::new(database.text(file).bytes().to_vec());
        Self { uri, lines: Lines::new(&text), text }
    }
}

impl Report {
    fn new(text: Arc<Vec<u8>>) -> Self {
        Self { text, lines: OnceLock::new(), diagnostics: Vec::new(), failures: Vec::new(), named: BTreeMap::new() }
    }

    fn lines(&self) -> &Lines {
        self.lines.get_or_init(|| Lines::new(&self.text))
    }

    /// Records a failure on the rest of the line at `start`, the first of its line alone: a declaration that failed in
    /// one step of its check fails in the next ones too. One of the whole file, at its first byte, is told only when no
    /// declaration's was before it.
    fn fail(&mut self, start: u32, message: String) {
        let is_told = self.failures.iter().any(|failure| start == 0 || failure.bytes[0] == start);
        if is_told {
            return;
        }
        let line = self.lines().position(&self.text, start, Encoding::Utf8).line;
        let end = self.lines().content(&self.text, line).end.max(start);
        self.failures.push(Failure { bytes: [start, end], message });
    }

    fn published(&self, uri: &Uri, client: Client) -> Vec<lsp_types::Diagnostic> {
        let failures = self.failures.iter().map(|failure| {
            failure_published(self.lines().range(&self.text, failure.bytes, client.encoding), failure.message.clone())
        });
        self.diagnostics.iter().map(|diagnostic| self.diagnostic(diagnostic, uri, client)).chain(failures).collect()
    }

    /// A diagnostic as the protocol holds it: its message is `nya check`'s, its other labels and its notes the related
    /// information of a client that shows it.
    fn diagnostic(&self, diagnostic: &Diagnostic, uri: &Uri, client: Client) -> lsp_types::Diagnostic {
        let place = |span: diagnostic::Span| {
            let bytes = [span.start, span.end];
            match self.named.get(&span.file) {
                Some(named) => Location::new(named.uri.clone(), named.lines.range(&named.text, bytes, client.encoding)),
                None => Location::new(uri.clone(), self.lines().range(&self.text, bytes, client.encoding)),
            }
        };
        // An error of this file may stand in another one, whose lines are none of this file's.
        let mut labels = diagnostic.primary().into_iter().chain(&diagnostic.labels);
        let own = labels.find(|label| !self.named.contains_key(&label.span.file));
        let primary = own.map(|label| place(label.span).range).unwrap_or_default();
        let labels = diagnostic.labels.iter().map(|label| (place(label.span), &label.text));
        let notes = diagnostic.notes.iter().map(|note| (Location::new(uri.clone(), primary), &note.text));
        let related: Vec<DiagnosticRelatedInformation> = labels
            .chain(notes)
            .filter(|(_, text)| client.related_information && !text.is_empty())
            .map(|(location, text)| DiagnosticRelatedInformation { location, message: text.clone() })
            .collect();
        lsp_types::Diagnostic {
            range: primary,
            severity: Some(match diagnostic.severity {
                Severity::Error => DiagnosticSeverity::ERROR,
                Severity::Warning => DiagnosticSeverity::WARNING,
            }),
            code: Some(NumberOrString::String(diagnostic.code.to_string())),
            source: Some(DIAGNOSTIC_SOURCE.to_owned()),
            message: diagnostic.message.clone(),
            related_information: (!related.is_empty()).then_some(related),
            ..lsp_types::Diagnostic::default()
        }
    }

    /// The names on the lines of `range` that nothing declares; one behind a `.` belongs to what stands before it.
    fn unknown_names(&self, uri: &Uri, range: lsp_types::Range, client: Client) -> Vec<UnknownName> {
        let start = self.lines().content(&self.text, range.start.line).start;
        let end = self.lines().content(&self.text, range.end.line).end.max(start);
        let mut names = Vec::new();
        for diagnostic in self.diagnostics.iter().filter(|diagnostic| diagnostic.code == Code::NameUnknown) {
            let Some(span) = diagnostic.primary().map(|label| label.span) else { continue };
            let is_member = self.text[..span.start as usize].ends_with(b".");
            if span.start <= end && start <= span.end && !is_member {
                let diagnostic = self.diagnostic(diagnostic, uri, client);
                names.push(UnknownName { bytes: [span.start, span.end], diagnostic });
            }
        }
        names
    }

    /// The fixes of the diagnostics that lie on a line of `range`, or have an edit there, so a cursor anywhere on the
    /// line finds them, a missing `;` being reported at the line after its edit. A diagnostic's certain edits are one
    /// action, since `nya fix` applies them together and one alone can break the file; each suggested edit is its own.
    fn actions(&self, uri: &Uri, range: lsp_types::Range, client: Client) -> Vec<CodeAction> {
        let start = self.lines().content(&self.text, range.start.line).start;
        let end = self.lines().content(&self.text, range.end.line).end.max(start);
        let touched = |span: diagnostic::Span| span.start <= end && start <= span.end;
        let mut certain = Vec::new();
        let mut suggested = Vec::new();
        for diagnostic in &self.diagnostics {
            let reported = diagnostic.primary().is_some_and(|label| touched(label.span));
            let action = |edits: &[&diagnostic::Edit], preferred: bool| {
                let offered = reported || edits.iter().any(|edit| touched(edit.span));
                (offered && !edits.is_empty()).then(|| CodeAction {
                    title: self.action_title(edits),
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: Some(vec![self.diagnostic(diagnostic, uri, client)]),
                    edit: Some(WorkspaceEdit::new(
                        [(uri.clone(), edits.iter().map(|edit| self.text_edit(edit, client)).collect())]
                            .into_iter()
                            .collect(),
                    )),
                    is_preferred: preferred.then_some(true),
                    ..CodeAction::default()
                })
            };
            let (together, alone): (Vec<_>, Vec<_>) =
                diagnostic.edits.iter().partition(|edit| edit.applicability == Applicability::Certain);
            certain.extend(action(&together, true));
            suggested.extend(alone.iter().filter_map(|&edit| action(&[edit], false)));
        }
        certain.extend(suggested);
        certain
    }

    fn text_edit(&self, edit: &diagnostic::Edit, client: Client) -> TextEdit {
        let bytes = [edit.span.start, edit.span.end];
        TextEdit::new(self.lines().range(&self.text, bytes, client.encoding), edit.text.clone())
    }

    /// What a fix does: its edits' titles, each once, those past the second counted.
    fn action_title(&self, edits: &[&diagnostic::Edit]) -> String {
        let mut titles: Vec<String> = Vec::new();
        for edit in edits {
            let title = self.edit_title([edit.span.start, edit.span.end], &edit.text);
            if !titles.contains(&title) {
                titles.push(title);
            }
        }
        match titles.len() {
            0..=2 => titles.join(" and "),
            count => format!("{} and {} more edits", titles[0], count - 1),
        }
    }

    /// What an edit does: "insert `;`", "remove `x`" or "replace `totla` with `total`".
    fn edit_title(&self, bytes: [u32; 2], text: &str) -> String {
        let written = name_joined(&self.text[bytes[0] as usize..bytes[1] as usize]);
        let old = String::from_utf8_lossy(&written);
        match (old.is_empty(), text.is_empty()) {
            (true, _) => format!("insert `{}`", title_text(text)),
            (false, true) => format!("remove `{}`", title_text(&old)),
            (false, false) => format!("replace `{}` with `{}`", title_text(&old), title_text(text)),
        }
    }
}

/// A source text on one line of a title, cut past `TITLE_TEXT_CHARACTERS_MAX`.
fn title_text(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(TITLE_TEXT_CHARACTERS_MAX) {
        Some((end, _)) => format!("{}...", &words[..end]),
        None => words,
    }
}

// ---------------------------------------------------------------------------------------------------------- symbols

/// What a document symbol is, by its declaration's syntax.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SymbolClass {
    Constant,
    Function,
    /// A function attached to a type, `Entity.damage`.
    Method,
    /// An operator's or a word form's function, `Price.(_ + _)`.
    Operator,
    Struct,
    Enum,
    Import,
    Field,
    EnumMember,
}

impl SymbolClass {
    fn name(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Function => "function",
            Self::Method => "method",
            Self::Operator => "operator",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Import => "import",
            Self::Field => "field",
            Self::EnumMember => "enum_member",
        }
    }

    fn kind(self) -> SymbolKind {
        match self {
            Self::Constant => SymbolKind::CONSTANT,
            Self::Function => SymbolKind::FUNCTION,
            Self::Method => SymbolKind::METHOD,
            Self::Operator => SymbolKind::OPERATOR,
            Self::Struct => SymbolKind::STRUCT,
            Self::Enum => SymbolKind::ENUM,
            Self::Import => SymbolKind::MODULE,
            Self::Field => SymbolKind::FIELD,
            Self::EnumMember => SymbolKind::ENUM_MEMBER,
        }
    }
}

/// A named declaration or member of a file, in bytes: all of it, its marks included, and its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Symbol {
    bytes: [u32; 2],
    name: [u32; 2],
    /// The symbol it is a member of, by its index, `u32::MAX` at the top level.
    parent: u32,
    class: SymbolClass,
}

const _: () = assert!(size_of::<Symbol>() == 24);

impl Symbol {
    /// Its name on one line, without padding.
    fn name(&self, text: &[u8]) -> String {
        let written = name_joined(&text[self.name[0] as usize..self.name[1] as usize]);
        let name = String::from_utf8_lossy(&written);
        name.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// The file's declarations and their members, each parent before its members, in source order.
fn symbols(tree: &SyntaxTree) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    let mut pending: Vec<(NodeIndex, u32, NodeKind)> =
        tree.children(SyntaxTree::ROOT).rev().map(|item| (item, u32::MAX, NodeKind::File)).collect();
    while let Some((item, parent, parent_kind)) = pending.pop() {
        let declaration = match tree.kind(item) {
            NodeKind::Annotated => tree.slot(item, 1),
            _ => Some(item),
        };
        let named = declaration
            .filter(|&node| matches!(tree.kind(node), NodeKind::Declaration | NodeKind::Field))
            .and_then(|node| Some((node, tree.slot(node, 0)?)));
        let Some((declaration, name)) = named else { continue };
        let value = tree.slot(declaration, 2).or(tree.slot(declaration, 1));
        let value_kind = value.map_or(NodeKind::Error, |value| tree.kind(value));
        let index = symbols.len() as u32;
        let (bytes, name_bytes) = (tree.byte_range(item), tree.byte_range(name));
        if name_bytes.is_empty() {
            continue;
        }
        symbols.push(Symbol {
            bytes: [bytes.start, bytes.end],
            name: [name_bytes.start, name_bytes.end],
            parent,
            class: match (tree.kind(declaration), tree.kind(name), value_kind) {
                (NodeKind::Field, _, _) if parent_kind == NodeKind::Enum => SymbolClass::EnumMember,
                (NodeKind::Field, _, _) => SymbolClass::Field,
                (_, NodeKind::OperatorName | NodeKind::MemberOperator, _) => SymbolClass::Operator,
                (_, NodeKind::Member, NodeKind::Function) => SymbolClass::Method,
                (_, _, NodeKind::Function) => SymbolClass::Function,
                (_, _, NodeKind::Struct | NodeKind::Union | NodeKind::Distinct) => SymbolClass::Struct,
                (_, _, NodeKind::Enum) => SymbolClass::Enum,
                (_, _, NodeKind::ScopeImport) => SymbolClass::Import,
                _ => SymbolClass::Constant,
            },
        });
        let members = value
            .filter(|_| matches!(value_kind, NodeKind::Struct | NodeKind::Union | NodeKind::Enum))
            .and_then(|value| tree.slot(value, 2));
        if let Some(members) = members {
            pending.extend(tree.children(members).rev().map(|member| (member, index, value_kind)));
        }
    }
    symbols
}

#[allow(deprecated, reason = "the protocol's `deprecated` field has no default to leave out")]
fn symbols_nested(symbols: &[Symbol], text: &[u8], encoding: Encoding) -> Vec<DocumentSymbol> {
    let lines = Lines::new(text);
    let mut roots = Vec::new();
    let mut children: Vec<Vec<DocumentSymbol>> = symbols.iter().map(|_| Vec::new()).collect();
    // Members follow their parent, so from the last to the first each symbol's own are complete, in reverse.
    for symbol in symbols.iter().rev() {
        let mut members: Vec<DocumentSymbol> = children.pop().unwrap_or_default();
        members.reverse();
        let nested = DocumentSymbol {
            name: symbol.name(text),
            detail: None,
            kind: symbol.class.kind(),
            tags: None,
            deprecated: None,
            range: lines.range(text, symbol.bytes, encoding),
            selection_range: lines.range(text, symbol.name, encoding),
            children: (!members.is_empty()).then_some(members),
        };
        children.get_mut(symbol.parent as usize).unwrap_or(&mut roots).push(nested);
    }
    roots.reverse();
    roots
}

#[allow(deprecated, reason = "the protocol's `deprecated` field has no default to leave out")]
fn symbols_flat(symbols: &[Symbol], text: &[u8], encoding: Encoding, uri: &Uri) -> Vec<SymbolInformation> {
    let lines = Lines::new(text);
    symbols
        .iter()
        .map(|symbol| SymbolInformation {
            name: symbol.name(text),
            kind: symbol.class.kind(),
            tags: None,
            deprecated: None,
            // The protocol's range to reveal, which for a flat answer is the name.
            location: Location::new(uri.clone(), lines.range(text, symbol.name, encoding)),
            container_name: symbols.get(symbol.parent as usize).map(|parent| parent.name(text)),
        })
        .collect()
}

/// `-compiler_dump language_server`: one item per document symbol of every loaded file, in load order, its fields and
/// its line.
pub fn symbols_dump(loaded: &Loaded) -> Vec<(Map<String, Value>, String)> {
    let mut items = Vec::new();
    for loaded_file in &loaded.files {
        let text = loaded.database.text(loaded_file.file).bytes();
        let path = loaded.database.path(loaded_file.file).to_string_lossy();
        let lines = Lines::new(text);
        for symbol in loaded.database.syntax_tree(loaded_file.file, symbols) {
            let (name, kind) = (symbol.name(text), symbol.class.name());
            let position = lines.position(text, symbol.name[0], Encoding::Utf8);
            let (line, column) = (position.line + 1, position.character + 1);
            let mut fields = Map::new();
            fields.insert("file".to_owned(), path.as_ref().into());
            fields.insert("line".to_owned(), line.into());
            fields.insert("column".to_owned(), column.into());
            fields.insert("kind".to_owned(), kind.into());
            fields.insert("name".to_owned(), name.as_str().into());
            items.push((fields, format!("{path}:{line}:{column} {kind} {name}")));
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use harness::jobs::{SimulatedExecutor, ThreadExecutor};
    use harness::memory::OutOfMemory;
    use harness::sim::{DirectoryEntry, EntryKind, Faults, RealFileSystem, Seed, directory_files};
    use harness::trace::{EventKind, FaultProbe, SessionOptions, session_begin};

    use frontend::database::shaders_refused;

    use super::*;

    const MAIN: &str = "file:///project/main.nl";
    const OTHER: &str = "file:///project/other.nl";
    const CLEAN: &str = "scope main;\n\nconst one := fn() -> u8 {\n    return 1;\n};\n";
    const WRONG: &str = "scope main;\n\nconst one := fn() -> u8 {\n    return 300;\n};\n";
    const PUBLIC: &str = "scope main;\n\npub const one := fn() -> u8 {\n    return 1;\n};\n";
    const USER: &str = "/project/user.nl";
    const IMPORTER: &str = "scope main;\n\nconst other := scope \"other\";\n";

    fn platform(files: &[(&str, &str)]) -> Platform {
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        for (path, text) in files {
            platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
        }
        platform
    }

    fn settings() -> Settings {
        let root = PathBuf::from("/project");
        let context = CrashContext { compiler_version: String::new(), command: Vec::new(), seed: Seed(0), root };
        Settings {
            library_checkout: PathBuf::from("/toolchain"),
            libraries: BTreeSet::new(),
            shader_compiler: shaders_refused,
            context,
            version: "test".to_owned(),
        }
    }

    fn notify(method: &str, params: Value) -> Message {
        Notification { method: method.to_owned(), params }.into()
    }

    fn ask(id: i32, method: &str, params: Value) -> Message {
        Request { id: id.into(), method: method.to_owned(), params }.into()
    }

    fn initialize(capabilities: Value) -> Vec<Message> {
        vec![ask(0, "initialize", json!({ "capabilities": capabilities })), notify("initialized", json!({}))]
    }

    fn open(uri: &str, text: &str) -> Message {
        let document = json!({ "uri": uri, "languageId": "nya", "version": 1, "text": text });
        notify("textDocument/didOpen", json!({ "textDocument": document }))
    }

    fn replace(uri: &str, version: i32, text: &str) -> Message {
        let params =
            json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] });
        notify("textDocument/didChange", params)
    }

    fn end() -> Vec<Message> {
        vec![ask(99, "shutdown", Value::Null), notify("exit", Value::Null)]
    }

    /// Sends `messages`, serves them on `executor` and gives the exit code and every message sent back.
    fn session(platform: &Platform, executor: Arc<dyn Executor>, messages: Vec<Message>) -> (u8, Vec<Message>) {
        session_with(settings(), platform, executor, messages)
    }

    /// `session` of a server started with `settings`.
    fn session_with(
        settings: Settings,
        platform: &Platform,
        executor: Arc<dyn Executor>,
        messages: Vec<Message>,
    ) -> (u8, Vec<Message>) {
        let (server, client) = Connection::memory();
        for message in messages {
            client.sender.send(message).expect("the server's end is open");
        }
        let Connection { sender, receiver } = client;
        drop(sender);
        (serve(server, platform, &executor, settings), receiver.iter().collect())
    }

    fn simulated(platform: &Platform, parts: Vec<Vec<Message>>) -> (u8, Vec<Message>) {
        session(platform, Arc::new(SimulatedExecutor::new(Seed(0))), parts.concat())
    }

    /// Each publish as its URI, its version and its messages.
    fn publishes(sent: &[Message]) -> Vec<(String, Option<i64>, Vec<String>)> {
        let params = sent.iter().filter_map(|message| match message {
            Message::Notification(sent) => Some(&sent.params),
            _ => None,
        });
        params
            .map(|params| {
                let messages = params["diagnostics"].as_array().expect("a list").iter();
                let messages = messages.map(|each| each["message"].as_str().expect("a message").to_owned()).collect();
                (params["uri"].as_str().expect("a URI").to_owned(), params["version"].as_i64(), messages)
            })
            .collect()
    }

    fn response(sent: &[Message], id: i32) -> Result<Value, i32> {
        let id = RequestId::from(id);
        let found = sent.iter().find_map(|message| match message {
            Message::Response(response) if response.id == id => Some(response.response_result.clone()),
            _ => None,
        });
        found.expect("every request is answered").map_err(|error| error.code)
    }

    /// Whatever a client's bytes are, reading them allocates no more than they hold and panics never; a content that
    /// is no message is answered, and the frame after it read.
    #[test]
    fn a_frame_is_bounded_and_a_bad_content_answered() {
        let framed =
            |content: &[u8]| [format!("Content-Length: {}\r\n\r\n", content.len()).as_bytes(), content].concat();
        let good = framed(br#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
        for (content, id, code) in [
            (&b"{"[..], Value::Null, ErrorCode::ParseError),
            (b"\"\xff\"", Value::Null, ErrorCode::ParseError),
            (b"", Value::Null, ErrorCode::ParseError),
            (b"[1]", Value::Null, ErrorCode::InvalidRequest),
            (br#"{"id":7,"method":1}"#, json!(7), ErrorCode::InvalidRequest),
        ] {
            let bytes = [framed(content), good.clone()].concat();
            let mut input = &bytes[..];
            let Ok(Frame::Refused { answer, .. }) = frame_read(&mut input) else { panic!("{content:?} is no message") };
            let answer = String::from_utf8(answer).expect("the answer is UTF-8");
            let (header, answer) = answer.split_once("\r\n\r\n").expect("a header");
            assert_eq!(header, format!("Content-Length: {}", answer.len()));
            let answer: Value = serde_json::from_str(answer).expect("the answer is JSON");
            assert_eq!((&answer["id"], &answer["error"]["code"]), (&id, &json!(code as i32)));
            assert!(matches!(frame_read(&mut input), Ok(Frame::Message(Message::Notification(_)))));
            assert!(matches!(frame_read(&mut input), Ok(Frame::End)));
        }
        let long = [b"Content-Length: ".to_vec(), vec![b'1'; 10_000], b"\r\n\r\n".to_vec()].concat();
        for refused in [
            &b"Content-Length: 99999999999999\r\n\r\n{}"[..],
            b"Content-Length: 18446744073709551615\r\n\r\n{}",
            b"Content-Length: 99999999999999999999\r\n\r\n{}",
            b"Content-Length: -1\r\n\r\n{}",
            b"Content-Length: 100\r\n\r\n{}",
            b"Content-Type: x\r\n\r\n{}",
            b"nothing\r\n\r\n",
            b"Content-Length: 2",
            &long,
        ] {
            let mut input = refused;
            assert!(frame_read(&mut input).is_err(), "{:?}", String::from_utf8_lossy(refused));
        }
    }

    /// A client that watches its files is never read behind: a save reads nothing, an import that comes and goes
    /// takes the file it named again and reads none of the others.
    #[test]
    fn an_edit_of_the_imports_keeps_the_files_held() {
        let broken = "scope other;\n\nconst x := ;\n";
        let platform = platform(&[("/project/other.nl", "scope other;\n"), ("/project/more.nl", broken)]);
        let (server, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        let mut step = |message| {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            publishes(&client.receiver.try_iter().collect::<Vec<_>>())
        };
        let watch = json!({ "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } } });
        for message in initialize(watch) {
            step(message);
        }
        step(open(MAIN, IMPORTER));
        platform.files.write(Path::new("/project/other.nl"), broken.as_bytes()).expect("the file writes");
        assert_eq!(step(notify("textDocument/didSave", json!({ "textDocument": { "uri": MAIN } }))), []);

        let more = "file:///project/more.nl";
        let both = format!("{IMPORTER}const more := scope \"more\";\n");
        for version in [2, 4] {
            let shown = step(replace(MAIN, version, &both));
            assert_eq!(shown.iter().filter(|(uri, ..)| uri == more).count(), 1, "the new import is read: {shown:?}");
            assert!(shown.iter().all(|(uri, ..)| uri != OTHER), "the held one is not read again: {shown:?}");
            let shown = step(replace(MAIN, version + 1, IMPORTER));
            assert!(shown.contains(&(more.to_owned(), None, Vec::new())), "it left the program: {shown:?}");
        }
        let changed = json!({ "changes": [{ "uri": OTHER, "type": 2 }] });
        let shown = step(notify("workspace/didChangeWatchedFiles", changed.clone()));
        assert!(shown.iter().any(|(uri, _, found)| uri == OTHER && found.len() == 1), "{shown:?}");
        assert_eq!(step(notify("workspace/didChangeWatchedFiles", changed)), [], "no text changed");

        platform.files.write(Path::new("/project/other.nl"), b"scope other;\n").expect("the file writes");
        let refused = Response::new_err(RequestId::from(WATCH_REGISTRATION_ID.to_owned()), -32601, String::new());
        step(refused.into());
        let shown = step(notify("textDocument/didSave", json!({ "textDocument": { "uri": MAIN } })));
        assert!(shown.contains(&(OTHER.to_owned(), None, Vec::new())), "no watcher, so the save reads: {shown:?}");
    }

    /// Each law of the server over the state a session leaves, then over the same state with the fault it is there for.
    #[test]
    fn each_law_of_the_server_names_what_breaks_it() {
        type Check = fn(&ServerState<'_>, &Sample, &mut Broken);
        type Plant = fn(&mut LanguageServer);
        let rows: [(&str, Check, Plant); 6] = [
            ("a request read and never answered", requests_answered, |server| {
                server.shared.requests_read.fetch_add(1, Ordering::AcqRel);
            }),
            ("a request answered twice", requests_answered, |server| {
                server.shared.requests_answered.fetch_add(1, Ordering::AcqRel);
            }),
            ("an answered request noted as running", requests_answered, |server| {
                let program = server.programs.values().next().expect("the open document has a program");
                let running = Running { token: program.loaded.database.read_token(), project: false };
                lock(&server.shared.requests).insert(1.into(), running);
            }),
            ("an open document of no program", documents_held, |server| server.programs.clear()),
            ("a check of no program", checks_current, |server| server.programs.clear()),
            ("a check of a later revision", checks_current, |server| server.generation = 0),
        ];
        for (fault, check, plant) in rows {
            let platform = platform(&[]);
            let (server, client) = Connection::memory();
            let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
            let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
            for message in [initialize(json!({})), vec![open(MAIN, WRONG)]].concat() {
                let jobs = server.handle(message);
                executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            }
            let count = |server: &LanguageServer| {
                let mut broken = Broken::default();
                check(&ServerState { server, is_idle: true }, &Sample::WHOLE, &mut broken);
                broken.count
            };
            assert_eq!(count(&server), 0, "before {fault}");
            plant(&mut server);
            assert_eq!(count(&server), 1, "{fault}");
            drop(client);
        }
    }

    /// A client that watches no files tells of a `build.nl` that went by its next save alone. Until then an open file
    /// stays in its project, though the program that answered for it ends, and from then on it stands alone.
    #[test]
    fn a_build_file_gone_from_the_disk_moves_the_open_files_at_the_next_save() {
        let importing = |name: &str, scope: &str| format!("scope {name};\n\nconst found := scope \"{scope}\";\n");
        let (a, b) = (importing("a", "src/b"), importing("b", "helper"));
        let build = Path::new("/p/build.nl");
        let platform = platform(&[
            ("/p/build.nl", "scope build;\n"),
            ("/p/a.nl", &a),
            ("/p/src/b.nl", &b),
            ("/p/helper.nl", "scope helper;\n"),
        ]);
        let (server, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        let mut step = |message| {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            client.receiver.try_iter().collect::<Vec<_>>()
        };
        let (a_uri, b_uri) = ("file:///p/a.nl", "file:///p/src/b.nl");
        for message in initialize(json!({})).into_iter().chain([open(a_uri, &a), open(b_uri, &b)]) {
            step(message);
        }
        let hover = json!({ "textDocument": { "uri": b_uri }, "position": { "line": 2, "character": 7 } });
        let found_of_b = |sent: &[Message]| {
            let shown = publishes(sent).into_iter().rfind(|(uri, ..)| uri == b_uri);
            shown.map(|(.., found)| found.len())
        };
        let saved = || notify("textDocument/didSave", json!({ "textDocument": { "uri": b_uri } }));

        platform.files.remove_file(build).expect("the file is removed");
        step(notify("textDocument/didClose", json!({ "textDocument": { "uri": a_uri } })));
        let answered = response(&step(ask(1, "textDocument/hover", hover.clone())), 1).expect("`b.nl` is open");
        assert!(!answered.is_null(), "`found` has a hover");
        assert_eq!(found_of_b(&step(replace(b_uri, 2, &format!("{b}\n")))), Some(0), "an edit is published");
        assert_eq!(found_of_b(&step(saved())), Some(1), "alone, `b.nl` has no `helper.nl` beside it");
        let answered = response(&step(ask(2, "textDocument/hover", hover)), 2).expect("`b.nl` is open");
        assert!(!answered.is_null(), "`found` has a hover");
        // Of a program with one file, itself open, a save finds nothing on disk that changed.
        platform.files.write(build, b"scope build;\n").expect("the file writes");
        assert_eq!(found_of_b(&step(saved())), Some(0), "the project is back and `helper` in it");
    }

    /// A `lib/` that did not list when the server started is listed again, and the programs over it load again.
    #[test]
    fn a_library_that_did_not_list_is_listed_again() {
        let main = "scope main;\n\nconst window := scope \"engine/window\";\n";
        let platform = platform(&[
            ("/toolchain/std/part.nl", "scope part;\n"),
            ("/toolchain/engine/window.nl", "scope window;\n"),
        ]);
        let (server, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        platform.faults.paths_fail(vec![PathBuf::from("/toolchain/engine")]);
        let unread = Library::listed(platform.files.as_ref(), PathBuf::from("/toolchain"));
        platform.faults.paths_fail(Vec::new());
        let root = PathBuf::from("/project/main.nl");
        platform.files.write(&root, main.as_bytes()).expect("the file writes");
        let place = Projects::new(platform.files.as_ref(), Path::new("/toolchain")).file_place(&root, Path::new("/"));
        let program = Program::load(&server.shared, &platform, executor.as_ref(), &unread, &place);
        assert_eq!(program.loaded.imports_refused.len(), 1, "what `engine` names is not known");
        server.programs.insert(root, program);
        server.library = unread;
        let mut shown = Vec::new();
        for message in initialize(json!({})).into_iter().chain([open(MAIN, main)]) {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            shown = publishes(&client.receiver.try_iter().collect::<Vec<_>>());
        }
        assert!(shown.contains(&(MAIN.to_owned(), Some(1), Vec::new())), "the import resolves: {shown:?}");
    }

    /// How often each query that an edit of one body may run ran while `work` did, and how often a program loaded.
    fn queries_executed(work: impl FnOnce()) -> BTreeMap<&'static str, usize> {
        let session = session_begin(SessionOptions {
            clock: Platform::simulated(Seed(0), Faults::NONE).clock,
            fault_probe: None,
            log_level: Level::Error,
        });
        work();
        let trace = session.end();
        let began = |name: &str| {
            let events = trace.events.iter().filter(|event| event.kind == EventKind::SpanBegin);
            events.filter(|event| trace.name(event) == name).count()
        };
        [
            "lsp.load",
            "precedence_hold",
            "file_parse",
            "file_summary",
            "file_precedence",
            "precedence_table",
            "signature_syntax",
            "declaration_syntax",
            "body_check",
            "names_find",
        ]
        .map(|name| (name, began(name)))
        .into()
    }

    /// The files of `std/` that a program imports are checked on many threads, and what it reads of them is found on one
    /// of these, once for each revision, also where one of the files is open itself.
    #[test]
    fn what_a_program_reads_of_std_is_found_once_for_a_revision() {
        let names: Vec<String> = (0..16).map(|index| format!("part_{index}")).collect();
        let platform = platform(&[]);
        for name in &names {
            let path = PathBuf::from(format!("/toolchain/std/{name}.nl"));
            let text = format!("scope {name};\n\npub const one := fn() -> u8 {{\n    return 1;\n}};\n");
            platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
        }
        let imports = names.iter().map(|name| format!("const {name} := scope \"std/{name}\";\n"));
        let uses = names.iter().map(|name| format!("const {name}_one := fn() -> u8 {{ return {name}.one(); }};\n"));
        let text: String = ["scope main;\n\n".to_owned()].into_iter().chain(imports).chain(uses).collect();
        let part = "file:///toolchain/std/part_3.nl";
        let part_text = "scope part_3;\n\npub const one := fn() -> u8 {\n    return 300;\n};\n";

        let (server, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(ThreadExecutor::new(8));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        let mut step = |message| {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            publishes(&client.receiver.try_iter().collect::<Vec<_>>())
        };
        for message in initialize(json!({})) {
            step(message);
        }
        let edited = format!("{text}const two := fn() -> u8 {{ return 300; }};\n");
        for (message, wrong) in
            [(open(MAIN, &text), None), (replace(MAIN, 2, &edited), Some(MAIN)), (open(part, part_text), Some(part))]
        {
            let mut shown = Vec::new();
            let executed = queries_executed(|| shown = step(message));
            assert_eq!(executed["names_find"], 1, "{shown:?}");
            let faulty: BTreeSet<&str> =
                shown.iter().filter(|(.., found)| !found.is_empty()).map(|(uri, ..)| uri.as_str()).collect();
            assert!(wrong.is_none_or(|wrong| faulty.contains(wrong)), "{shown:?}");
        }
    }

    /// An open file of `std/` that another open file imports is checked before the files that are not open, as every
    /// open file is.
    #[test]
    fn an_open_outlined_file_is_checked_before_the_files_in_the_background() {
        let part = "file:///toolchain/std/part.nl";
        let wrong = "scope part;\n\npub const one := fn() -> u8 {\n    return 300;\n};\n";
        let main = format!(
            "{IMPORTER}const part := scope \"std/part\";\n\nconst one := fn() -> u8 {{\n    return part.one();\n}};\n"
        );
        for seed in 0..16 {
            let broken = "scope other;\n\nconst x := ;\n";
            let platform = platform(&[("/project/other.nl", broken), ("/toolchain/std/part.nl", "scope part;\n")]);
            let (server, client) = Connection::memory();
            let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(seed)));
            let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
            let mut shown = Vec::new();
            for message in initialize(json!({})).into_iter().chain([open(MAIN, &main), open(part, wrong)]) {
                let jobs = server.handle(message);
                executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
                shown = publishes(&client.receiver.try_iter().collect::<Vec<_>>());
            }
            let place = |wanted: &str| shown.iter().position(|(uri, ..)| uri == wanted).expect("the file is published");
            assert!(place(part) < place(OTHER), "seed {seed}: {shown:?}");
        }
    }

    /// A crash while that is found reaches the client with its report's path, though the query that crashed answers each
    /// later reader with an echo of it alone.
    #[test]
    fn a_crash_in_what_the_outlined_files_share_is_published_once() {
        let text = "scope part;\n\npub const one := fn() -> u8 {\n    return 1;\n};\n";
        let platform = platform(&[("/toolchain/std/part.nl", text)]);
        let main = "scope main;\n\nconst part := scope \"std/part\";\n\nconst two := fn() -> u8 {\n    return part.one();\n};\n";
        let (server, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        for message in initialize(json!({})).into_iter().chain([open(MAIN, main)]) {
            drop(server.handle(message));
        }
        let (_, program) = server.programs.first_key_value().expect("the open file has a program");
        let path = PathBuf::from("/toolchain/std/part.nl");
        assert!(program.is_outlined(&server.shared, &path));
        let uri = path_uri(&path).expect("the path is absolute");
        let outlined = OutlinedChecks {
            shared: server.shared.clone(),
            reader: program.reader(),
            documents: Vec::new(),
            imported: vec![server.check(program, vec![Target { path, uri }])],
        };
        let session = session_begin(SessionOptions {
            clock: platform.clock.clone(),
            fault_probe: Some(FaultProbe::Panic("declaration_signature".to_owned())),
            log_level: Level::Error,
        });
        executor.run(Box::new(move |spawner| outlined.start(spawner)));
        drop(session.end());
        let shown = publishes(&client.receiver.try_iter().collect::<Vec<_>>());
        let [(_, _, messages)] = &shown[..] else { panic!("the one file is published once: {shown:?}") };
        assert!(
            matches!(&messages[..], [message] if message.starts_with("internal error: fault injected")),
            "{shown:?}"
        );
    }

    /// A body edit runs the queries of the edited file and checks that body alone, however many files the program has,
    /// also after an import left it. It loads nothing again, as it would after a crash.
    #[test]
    fn a_body_edit_after_a_removed_import_runs_the_queries_of_its_file_alone() {
        let edit_executes = |others: usize| {
            let names: Vec<String> = (0..others).map(|index| format!("part_{index}")).collect();
            let platform = platform(&[("/project/gone.nl", "scope gone;\n")]);
            for name in &names {
                let path = PathBuf::from(format!("/project/{name}.nl"));
                platform.files.write(&path, format!("scope {name};\n").as_bytes()).expect("the file writes");
            }
            let imports: String = names.iter().map(|name| format!("const {name} := scope \"{name}\";\n")).collect();
            let parts = format!("scope parts;\n\n{imports}");
            platform.files.write(Path::new("/project/parts.nl"), parts.as_bytes()).expect("the file writes");
            let kept = "const parts := scope \"parts\";\n";
            let body = "\nconst one := fn() -> u8 {\n    return 1;\n};\n";
            let without = format!("scope main;\n\n{kept}{body}");
            let with = format!("scope main;\n\nconst gone := scope \"gone\";\n{kept}{body}");

            let (server, client) = Connection::memory();
            let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
            let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
            let mut step = |message| {
                let jobs = server.handle(message);
                executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
                publishes(&client.receiver.try_iter().collect::<Vec<_>>())
            };
            for message in initialize(json!({})) {
                step(message);
            }
            let opened = queries_executed(|| drop(step(open(MAIN, &with))));
            assert_eq!((opened["lsp.load"], opened["precedence_hold"]), (1, 1), "the program is held once loaded");
            step(replace(MAIN, 2, &without));
            let mut shown = Vec::new();
            let edited = without.replace("return 1", "return 300");
            let executed = queries_executed(|| shown = step(replace(MAIN, 3, &edited)));
            assert_eq!(shown.len(), 1, "main.nl alone is published: {shown:?}");
            assert_eq!((shown[0].1, shown[0].2.len()), (Some(3), 1), "its new error is found: {shown:?}");
            executed
        };
        let expected = BTreeMap::from([
            ("lsp.load", 0),
            ("precedence_hold", 0),
            ("file_parse", 1),
            ("file_summary", 1),
            // The file's summary is what it was.
            ("file_precedence", 0),
            ("precedence_table", 0),
            ("signature_syntax", 1),
            // The import's and the function's: each is a copy of the edited text.
            ("declaration_syntax", 2),
            ("body_check", 1),
            // No file of `std/` is read.
            ("names_find", 0),
        ]);
        assert_eq!(edit_executes(1), expected);
        assert_eq!(edit_executes(20), expected);
    }

    #[test]
    fn a_session_answers_by_its_phase() {
        let document = json!({ "textDocument": { "uri": MAIN } });
        let early = vec![ask(5, "textDocument/documentSymbol", document.clone())];
        let running = vec![
            ask(6, "initialize", json!({ "capabilities": {} })),
            ask(7, "textDocument/implementation", document.clone()),
            ask(8, "textDocument/documentSymbol", document),
            ask(9, "textDocument/documentSymbol", json!({})),
        ];
        let late = vec![ask(98, "shutdown", Value::Null), ask(10, "textDocument/documentSymbol", json!({}))];
        let (code, sent) = simulated(&platform(&[]), vec![early, initialize(json!({})), running, late, end()]);
        assert_eq!(code, 0);
        assert_eq!(response(&sent, 5), Err(ErrorCode::ServerNotInitialized as i32));
        assert_eq!(response(&sent, 6), Err(ErrorCode::InvalidRequest as i32));
        assert_eq!(response(&sent, 7), Err(ErrorCode::MethodNotFound as i32));
        assert_eq!(response(&sent, 8), Err(ErrorCode::InvalidParams as i32), "a document that is not open");
        assert_eq!(response(&sent, 9), Err(ErrorCode::InvalidParams as i32));
        assert_eq!(response(&sent, 10), Err(ErrorCode::InvalidRequest as i32));
        let exit = || vec![notify("exit", Value::Null)];
        assert_eq!(simulated(&platform(&[]), vec![initialize(json!({})), exit()]).0, EXIT_WITHOUT_SHUTDOWN);
        assert_eq!(simulated(&platform(&[]), vec![]).0, EXIT_SUCCESS, "a client that asked for nothing");
    }

    #[test]
    fn capabilities_name_what_the_server_answers() {
        let general = json!({ "general": { "positionEncodings": ["utf-16", "utf-8"] } });
        let (_, sent) = simulated(&platform(&[]), vec![initialize(general), end()]);
        let capabilities = response(&sent, 0).expect("initialize answers")["capabilities"].clone();
        let names: Vec<&String> = capabilities.as_object().expect("an object").keys().collect();
        let expected = [
            "codeActionProvider",
            "completionProvider",
            "definitionProvider",
            "documentFormattingProvider",
            "documentSymbolProvider",
            "hoverProvider",
            "inlayHintProvider",
            "positionEncoding",
            "referencesProvider",
            "renameProvider",
            "semanticTokensProvider",
            "signatureHelpProvider",
            "textDocumentSync",
        ];
        assert_eq!(names, expected);
        assert_eq!(capabilities["positionEncoding"], "utf-8");
        let watch = json!({ "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } } });
        let (_, sent) = simulated(&platform(&[]), vec![initialize(watch), end()]);
        let asked =
            |message: &Message| matches!(message, Message::Request(sent) if sent.method == "client/registerCapability");
        assert!(sent.iter().any(asked), "a client that registers watchers is asked for one");
        assert_eq!(response(&sent, 0).expect("initialize answers")["capabilities"]["positionEncoding"], "utf-16");
    }

    #[test]
    fn an_edit_moves_the_diagnostics_of_the_open_text() {
        let platform = platform(&[("/project/main.nl", CLEAN)]);
        let edits = vec![open(MAIN, WRONG), replace(MAIN, 2, CLEAN), replace(MAIN, 3, WRONG)];
        let (_, sent) = simulated(&platform, vec![initialize(json!({})), edits, end()]);
        let counts: Vec<_> = publishes(&sent).into_iter().map(|(_, version, found)| (version, found.len())).collect();
        assert_eq!(counts, [(Some(1), 1), (Some(2), 0), (Some(3), 1)]);
    }

    #[test]
    fn an_import_that_appears_is_loaded_and_one_that_closes_is_read_from_disk() {
        let platform = platform(&[]);
        let broken = "scope other;\n\nconst x := ;\n";
        let close = notify("textDocument/didClose", json!({ "textDocument": { "uri": OTHER } }));
        let messages = vec![open(MAIN, IMPORTER), open(OTHER, broken), close];
        let (_, sent) = simulated(&platform, vec![initialize(json!({})), messages, end()]);
        let shown = publishes(&sent);
        let of = |uri: &str| shown.iter().filter(|(shown, ..)| shown == uri).collect::<Vec<_>>();
        let main: Vec<usize> = of(MAIN).iter().map(|(.., found)| found.len()).collect();
        assert_eq!(main, [1, 0, 1], "the import is missing, open, then missing again: {shown:?}");
        let other: Vec<(Option<i64>, bool)> =
            of(OTHER).iter().map(|(_, version, found)| (*version, found.is_empty())).collect();
        assert_eq!(other, [(Some(1), false), (None, true)], "a file no program holds is cleared: {shown:?}");
    }

    /// An edit that changes nothing but the path of an embed reads the file it names now, R-105, also in a document
    /// that was never saved.
    #[test]
    fn an_edited_embed_reads_its_new_file() {
        let core = include_str!("../../../lib/language/core.nl");
        let meta = include_str!("../../../lib/std/meta.nl");
        let file = "scope file;\n\n@intrinsic(\"file.embed\")\npub const embed := fn(path: String) -> Slice(*u8);\n";
        let platform = platform(&[
            ("/toolchain/language/core.nl", core),
            ("/toolchain/std/meta.nl", meta),
            ("/toolchain/std/file.nl", file),
            ("/project/a.txt", "a"),
            ("/project/b.txt", "b"),
        ]);
        let embedding = |path: &str| {
            format!("scope main;\n\nconst file := scope \"std/file\";\n\npub const HELD := file.embed(\"{path}\");\n")
        };
        let edits = vec![
            open(MAIN, &embedding("a.txt")),
            replace(MAIN, 2, &embedding("missing.txt")),
            replace(MAIN, 3, &embedding("b.txt")),
        ];
        let (_, sent) = simulated(&platform, vec![initialize(json!({})), edits, end()]);
        let shown = publishes(&sent);
        let main: Vec<&Vec<String>> = shown.iter().filter(|(uri, ..)| uri == MAIN).map(|(.., found)| found).collect();
        let [first, second, third] = main[..] else { panic!("one publish for each text: {shown:?}") };
        assert_eq!((first.len(), third.len()), (0, 0), "{shown:?}");
        assert!(matches!(&second[..], [message] if message.starts_with("`missing.txt` does not read")), "{shown:?}");
    }

    /// A server that is handed one message at a time and runs its jobs to their end.
    struct Steps {
        server: LanguageServer,
        executor: Arc<dyn Executor>,
        client: Connection,
    }

    impl Steps {
        fn start(platform: &Platform, capabilities: Value) -> Self {
            Self::start_on(platform, Arc::new(SimulatedExecutor::new(Seed(0))), capabilities)
        }

        fn start_on(platform: &Platform, executor: Arc<dyn Executor>, capabilities: Value) -> Self {
            let (server, client) = Connection::memory();
            let server = LanguageServer::new(Arc::new(server), platform, executor.clone(), settings());
            let mut steps = Self { server, executor, client };
            for message in initialize(capabilities) {
                steps.step(message);
            }
            steps
        }

        /// What `message` made the server publish.
        fn step(&mut self, message: Message) -> Vec<(String, Option<i64>, Vec<String>)> {
            publishes(&self.sent(message))
        }

        /// Everything the server sent for `message`.
        fn sent(&mut self, message: Message) -> Vec<Message> {
            let jobs = self.server.handle(message);
            self.jobs_run(jobs)
        }

        fn run(&mut self, jobs: Vec<Job>) -> Vec<(String, Option<i64>, Vec<String>)> {
            publishes(&self.jobs_run(jobs))
        }

        fn jobs_run(&mut self, jobs: Vec<Job>) -> Vec<Message> {
            self.executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            self.client.receiver.try_iter().collect()
        }

        /// The roots of the programs the server holds.
        fn roots(&self) -> Vec<String> {
            self.server.programs.keys().map(|root| root.display().to_string()).collect()
        }
    }

    const DIRECTORY_IMPORTER: &str = "scope main;\n\nconst game := scope \"game\";\n";
    const ENEMY: &str = "file:///project/game/enemy.nl";
    const ENEMY_WRONG: &str = "scope enemy;\n\nconst x := ;\n";

    fn watches() -> Value {
        json!({ "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } } })
    }

    fn created(uri: &str) -> Message {
        notify("workspace/didChangeWatchedFiles", json!({ "changes": [{ "uri": uri, "type": 1 }] }))
    }

    fn saved(uri: &str) -> Message {
        notify("textDocument/didSave", json!({ "textDocument": { "uri": uri } }))
    }

    fn enemy_write(platform: &Platform) {
        let path = Path::new("/project/game/enemy.nl");
        platform.files.write(path, ENEMY_WRONG.as_bytes()).expect("the file writes");
    }

    #[test]
    fn a_file_added_to_an_imported_directory_is_checked() {
        let platform = platform(&[("/project/game/world.nl", "scope world;\n")]);
        let mut steps = Steps::start(&platform, watches());
        steps.step(open(MAIN, DIRECTORY_IMPORTER));
        enemy_write(&platform);
        let shown = steps.step(created(ENEMY));
        assert!(shown.iter().any(|(uri, _, found)| uri == ENEMY && found.len() == 1), "{shown:?}");
    }

    /// A client that watches no files says so by its save alone.
    #[test]
    fn a_save_finds_a_file_added_to_an_imported_directory() {
        let platform = platform(&[("/project/game/world.nl", "scope world;\n")]);
        let mut steps = Steps::start(&platform, json!({}));
        steps.step(open(MAIN, DIRECTORY_IMPORTER));
        enemy_write(&platform);
        let shown = steps.step(saved(MAIN));
        assert!(shown.iter().any(|(uri, _, found)| uri == ENEMY && found.len() == 1), "{shown:?}");
    }

    /// A `build.nl` below an imported directory takes its directory out of the scope as it comes and gives it back as
    /// it goes, R-442, for a client that watches files and for one that only saves. Typing in it loads nothing again.
    #[test]
    fn a_build_file_below_an_imported_directory_moves_its_files_out_of_the_scope_and_back() {
        let main = "scope main;\n\nconst game := scope \"game\";\n\nconst two := fn() -> u8 {\n    return game.tool.maker.one();\n};\n";
        let maker = "scope maker;\n\npub const one := fn() -> u8 {\n    return 1;\n};\n";
        let build = "file:///project/game/tool/build.nl";
        let build_path = Path::new("/project/game/tool/build.nl");
        for (capabilities, told) in [(watches(), created(build)), (json!({}), saved(MAIN))] {
            let platform =
                platform(&[("/project/game/world.nl", "scope world;\n"), ("/project/game/tool/maker.nl", maker)]);
            let mut steps = Steps::start(&platform, capabilities);
            let found_of_main = |shown: &[(String, Option<i64>, Vec<String>)]| {
                let main = shown.iter().rfind(|(uri, ..)| uri == MAIN);
                main.map(|(.., found)| found.len())
            };
            assert_eq!(found_of_main(&steps.step(open(MAIN, main))), Some(0));
            for _ in 0..2 {
                platform.files.write(build_path, b"scope build;\n").expect("the file writes");
                assert_eq!(found_of_main(&steps.step(told.clone())), Some(1), "`tool` left the scope");
                platform.files.remove_file(build_path).expect("the file is removed");
                assert_eq!(found_of_main(&steps.step(told.clone())), Some(0), "`tool` is back");
            }
            assert_eq!(
                found_of_main(&steps.step(open(build, "scope build;\n"))),
                Some(1),
                "one never saved counts too"
            );
            let executed = queries_executed(|| drop(steps.step(replace(build, 2, "scope build;\n\n"))));
            assert_eq!(executed["lsp.load"], 0, "typing moves no file");
        }
    }

    #[test]
    fn a_directory_created_after_its_import_is_found() {
        let platform = platform(&[]);
        let mut steps = Steps::start(&platform, watches());
        let shown = steps.step(open(MAIN, DIRECTORY_IMPORTER));
        assert!(shown.iter().any(|(uri, _, found)| uri == MAIN && found.len() == 1), "{shown:?}");
        enemy_write(&platform);
        let shown = steps.step(created(ENEMY));
        assert!(shown.iter().any(|(uri, _, found)| uri == MAIN && found.is_empty()), "{shown:?}");
        assert!(shown.iter().any(|(uri, _, found)| uri == ENEMY && found.len() == 1), "{shown:?}");
    }

    /// A file made in the editor joins the program that names its directory before it is on disk, and stays once saved.
    #[test]
    fn a_file_not_saved_yet_joins_the_directory_it_is_made_in() {
        let platform =
            platform(&[("/project/build.nl", "scope build;\n"), ("/project/game/world.nl", "scope world;\n")]);
        let mut steps = Steps::start(&platform, watches());
        steps.step(open(MAIN, DIRECTORY_IMPORTER));
        let shown = steps.step(open(ENEMY, ENEMY_WRONG));
        assert_eq!(steps.roots(), ["/project/main.nl"]);
        assert!(shown.iter().any(|(uri, _, found)| uri == ENEMY && found.len() == 1), "{shown:?}");

        enemy_write(&platform);
        steps.step(created(ENEMY));
        steps.step(saved(ENEMY));
        assert_eq!(steps.roots(), ["/project/main.nl"]);
        let shown = steps.step(replace(ENEMY, 2, "scope enemy;\n"));
        assert!(
            shown.iter().any(|(uri, version, found)| uri == ENEMY && *version == Some(2) && found.is_empty()),
            "{shown:?}"
        );
    }

    /// A file closed without a save leaves the program again.
    #[test]
    fn a_file_closed_without_a_save_leaves_its_directory() {
        let platform = platform(&[("/project/game/world.nl", "scope world;\n")]);
        let mut steps = Steps::start(&platform, watches());
        steps.step(open(MAIN, DIRECTORY_IMPORTER));
        steps.step(open(ENEMY, ENEMY_WRONG));
        let shown = steps.step(notify("textDocument/didClose", json!({ "textDocument": { "uri": ENEMY } })));
        assert!(shown.iter().any(|(uri, _, found)| uri == ENEMY && found.is_empty()), "{shown:?}");
    }

    /// `index.nl` is the whole scope of its directory, so typing in a file beside it checks nothing of the importer.
    #[test]
    fn typing_beside_an_index_leaves_the_importer_alone() {
        let platform = platform(&[("/project/game/index.nl", "scope game;\n")]);
        let mut steps = Steps::start(&platform, watches());
        steps.step(open(MAIN, DIRECTORY_IMPORTER));
        steps.step(open(ENEMY, ENEMY_WRONG));
        assert_eq!(steps.roots(), ["/project/game/enemy.nl", "/project/main.nl"]);
        let shown = steps.step(replace(ENEMY, 2, "scope enemy;\n"));
        let importer = (MAIN.to_owned(), Some(1), Vec::new());
        assert!(shown.contains(&importer), "the importer is published again, its checks memoized: {shown:?}");
        assert!(shown.iter().all(|(uri, ..)| uri == ENEMY || uri == MAIN), "{shown:?}");
    }

    #[test]
    fn an_imported_file_is_published_only_while_it_has_diagnostics() {
        let platform = platform(&[("/project/other.nl", "scope other;\n\nconst x := ;\n")]);
        let changed = notify("textDocument/didSave", json!({ "textDocument": { "uri": MAIN } }));
        let (server, client) = Connection::memory();
        for message in [initialize(json!({})), vec![open(MAIN, IMPORTER)]].concat() {
            client.sender.send(message).expect("the server's end is open");
        }
        let connection = Arc::new(server);
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(connection.clone(), &platform, executor.clone(), settings());
        let mut step = |message| {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            let sent: Vec<Message> = client.receiver.try_iter().collect();
            publishes(&sent.into_iter().filter(|sent| matches!(sent, Message::Notification(_))).collect::<Vec<_>>())
        };
        let opened: Vec<_> =
            connection.receiver.try_iter().collect::<Vec<_>>().into_iter().flat_map(&mut step).collect();
        assert!(
            opened.iter().any(|(uri, version, found)| uri == OTHER && version.is_none() && found.len() == 1),
            "{opened:?}"
        );
        platform.files.write(Path::new("/project/other.nl"), b"scope other;\n").expect("the file writes");
        let saved = step(changed.clone());
        assert!(saved.contains(&(OTHER.to_owned(), None, Vec::new())), "the fixed file is cleared: {saved:?}");
        assert!(step(changed).iter().all(|(uri, ..)| uri == MAIN), "a clean file is published no more");
    }

    /// A new version of the same text is checked again, and its errors name their causes as before.
    #[test]
    fn a_version_without_a_change_names_the_same_causes() {
        let source = "scope main;\n\nconst B := union u8 { a; };\nconst A := struct { x: B; };\n\
                      const C := struct { x: A; };\n";
        let messages = vec![open(MAIN, source), replace(MAIN, 2, source)];
        let (code, sent) = simulated(&platform(&[]), vec![initialize(json!({})), messages, end()]);
        let shown = publishes(&sent);
        assert_eq!(code, 0);
        assert_eq!((shown[0].1, shown[1].1), (Some(1), Some(2)), "{shown:?}");
        assert!(!shown[0].2.is_empty(), "{shown:?}");
        assert_eq!(shown[0].2, shown[1].2);
    }

    /// A file named as changed whose text is the same ends no check still queued: none would start it again.
    #[test]
    fn an_unchanged_file_leaves_the_queued_checks_alone() {
        let platform = platform(&[("/project/other.nl", "scope other;\n\nconst x := ;\n")]);
        let mut steps = Steps::start(&platform, watches());
        let waiting = "scope main;\n\nconst other := scope \"other\";\nconst B := union u8 { a; };\n\
                       const A := struct { x: B; };\n";
        let mut jobs = steps.server.handle(open(MAIN, waiting));
        let queued = jobs.split_off(1);
        let shown = steps.run(jobs);
        assert!(shown.iter().any(|(uri, _, found)| uri == MAIN && !found.is_empty()), "{shown:?}");
        assert_eq!(steps.step(created(OTHER)), []);
        let shown = steps.run(queued);
        assert!(shown.iter().any(|(uri, _, found)| uri == OTHER && found.len() == 1), "{shown:?}");
    }

    /// Every declaration behind `B` reads its layout, which a later phase brings: each names the phase, not the first
    /// one alone.
    #[test]
    fn a_later_phase_behind_a_layout_is_named_by_every_declaration_that_reads_it() {
        let platform = platform(&[]);
        let source = "scope main;\n\nconst B := union u8 { a; };\nconst A := struct { x: B; };\n\
                      const C := struct { x: A; };\nconst D := struct { x: A; };\nconst E := struct { x: C; y: D; };\n";
        let (code, sent) = simulated(&platform, vec![initialize(json!({})), vec![open(MAIN, source)], end()]);
        let shown = publishes(&sent);
        assert_eq!(code, 0);
        assert_eq!(shown[0].2, ["not supported yet: P6"; 5], "{shown:?}");
    }

    #[test]
    fn a_later_phases_construct_is_one_error_and_the_server_lives() {
        let platform = platform(&[]);
        let unsupported = "scope main;\n\nconst git := scope \"example.com/one\";\nconst x := ;\n";
        let symbols = ask(1, "textDocument/documentSymbol", json!({ "textDocument": { "uri": MAIN } }));
        let messages = vec![open(MAIN, unsupported), symbols, replace(MAIN, 2, CLEAN)];
        let (code, sent) = simulated(&platform, vec![initialize(json!({})), messages, end()]);
        let shown = publishes(&sent);
        assert!(shown[0].2.contains(&"not supported yet: P5".to_owned()), "{shown:?}");
        assert_eq!(shown[0].2.len(), 2, "the syntax error is reported beside it: {shown:?}");
        assert_eq!(response(&sent, 1).expect("symbols answer").as_array().map(Vec::len), Some(2));
        assert_eq!((code, shown[1].2.len()), (0, 0), "{shown:?}");
    }

    /// Checks start for the programs a message changed alone, a save loads a failed program again, and a check still
    /// queued when its document closes publishes nothing.
    #[test]
    fn checks_follow_what_changed() {
        let unsupported = "scope other;\n\nconst git := scope \"example.com/one\";\n";
        let platform = platform(&[("/project/other.nl", unsupported), ("/project/alone.nl", "scope alone;\n")]);
        let (server, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        let run = |jobs: Vec<Job>| {
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            publishes(&client.receiver.try_iter().collect::<Vec<_>>())
        };
        for message in initialize(json!({})) {
            run(server.handle(message));
        }
        let alone = "file:///project/alone.nl";
        run(server.handle(open(alone, "scope alone;\n")));
        let failed = run(server.handle(open(MAIN, IMPORTER)));
        let unsupported_main = (MAIN.to_owned(), Some(1), vec!["not supported yet: P5".to_owned()]);
        let alone_again = (alone.to_owned(), Some(1), Vec::new());
        assert_eq!(failed, [alone_again.clone(), unsupported_main], "every open document again");

        platform.files.write(Path::new("/project/other.nl"), b"scope other;\n").expect("the file writes");
        let saved = run(server.handle(notify("textDocument/didSave", json!({ "textDocument": { "uri": MAIN } }))));
        assert!(saved.contains(&(MAIN.to_owned(), Some(1), Vec::new())), "the save loads it again: {saved:?}");
        let edited = run(server.handle(replace(MAIN, 2, IMPORTER)));
        assert_eq!(
            edited,
            [alone_again.clone(), (MAIN.to_owned(), Some(2), Vec::new())],
            "the other program only published"
        );

        run(server.handle(replace(MAIN, 3, "scope main;\n\nconst git := scope \"example.com/one\";\n")));
        let queued = server.handle(replace(MAIN, 4, "scope main;\n\nconst git := scope \"example.com/one\";\n"));
        let close = notify("textDocument/didClose", json!({ "textDocument": { "uri": MAIN } }));
        let cleared = (MAIN.to_owned(), None, Vec::new());
        assert_eq!(run(server.handle(close)), [alone_again, cleared], "the closed file is cleared");
        assert_eq!(run(queued), [], "its queued check publishes no more");

        run(server.handle(open(MAIN, IMPORTER)));
        let spelled = "file:///project/%6Fther.nl";
        run(server.handle(open(spelled, "scope other;\n\nconst x := ;\n")));
        let closed = run(server.handle(notify("textDocument/didClose", json!({ "textDocument": { "uri": spelled } }))));
        assert!(
            closed.contains(&(spelled.to_owned(), None, Vec::new())),
            "the client's own URI is cleared: {closed:?}"
        );
    }

    #[test]
    fn files_importing_each_other_are_one_program() {
        let other = "scope other;\n\nconst main := scope \"main\";\n\nconst one := fn() -> u8 {\n    return 300;\n};\n";
        let (_, sent) = simulated(
            &platform(&[("/project/build.nl", "scope build;\n")]),
            vec![initialize(json!({})), vec![open(MAIN, IMPORTER), open(OTHER, other)], end()],
        );
        let shown = publishes(&sent);
        let last = |uri: &str| shown.iter().rfind(|(shown, ..)| shown == uri).map(|(.., found)| found.len());
        assert_eq!((last(MAIN), last(OTHER)), (Some(0), Some(1)), "{shown:?}");
        assert_eq!(shown.len(), 3, "one publish a document each time: {shown:?}");
    }

    #[test]
    fn code_actions_put_the_certain_edits_first() {
        let platform = platform(&[]);
        // `scope` is missing, a certain insert, and so is the `;` after `1`.
        let text = "// \u{1d11e}\nconst x := 1\nconst y := 2;\n";
        let range = |start: u32, end: u32| json!({ "start": { "line": start, "character": 0 }, "end": { "line": end, "character": 0 } });
        let actions = |id, range, context| {
            let params = json!({ "textDocument": { "uri": MAIN }, "range": range, "context": context });
            ask(id, "textDocument/codeAction", params)
        };
        let messages = vec![
            open(MAIN, text),
            actions(1, range(0, 9), json!({ "diagnostics": [] })),
            actions(2, range(0, 9), json!({ "diagnostics": [], "only": ["refactor"] })),
            actions(3, range(1, 1), json!({ "diagnostics": [] })),
        ];
        let (_, sent) = simulated(&platform, vec![initialize(json!({})), messages, end()]);
        let offered = response(&sent, 1).expect("code actions answer");
        let offered = offered.as_array().expect("a list");
        assert!(offered.len() >= 2, "{offered:?}");
        for action in offered {
            let edits = action["edit"]["changes"][MAIN].as_array().expect("its edits");
            assert_eq!(edits.len(), 1, "each of these fixes is one edit: {action}");
            assert_eq!(action["diagnostics"].as_array().map(Vec::len), Some(1));
        }
        let preferred: Vec<bool> = offered.iter().map(|action| action["isPreferred"] == true).collect();
        assert!(preferred.is_sorted_by(|left, right| left >= right), "certain first: {offered:?}");
        assert_eq!(response(&sent, 2), Ok(json!([])), "no refactoring is offered");
        let on_line = response(&sent, 3).expect("code actions answer");
        let titles: Vec<&Value> = on_line.as_array().expect("a list").iter().map(|action| &action["title"]).collect();
        assert!(
            titles.contains(&&json!("insert `;`")),
            "the `;` missing at the line's end is offered on it: {titles:?}"
        );
    }

    #[test]
    fn a_fix_of_several_edits_is_one_action() {
        let text = "const x := 1;\nscope main;\n";
        let whole = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } });
        let params = json!({ "textDocument": { "uri": MAIN }, "range": whole, "context": { "diagnostics": [] } });
        let messages = vec![open(MAIN, text), ask(1, "textDocument/codeAction", params)];
        let (_, sent) = simulated(&platform(&[]), vec![initialize(json!({})), messages, end()]);
        let offered = response(&sent, 1).expect("code actions answer");
        let offered = offered.as_array().expect("a list");
        assert_eq!(offered.len(), 1, "the insert and the removal go together: {offered:?}");
        assert_eq!(offered[0]["edit"]["changes"][MAIN].as_array().map(Vec::len), Some(2), "{offered:?}");
        assert_eq!(offered[0]["title"], "insert `scope main;` and remove `scope main;`");
    }

    #[test]
    fn symbols_nest_members_under_their_declaration() {
        let text = "scope main;\n\npub const Entity := struct {\n    health: u32;\n    armor: u32;\n};\n\n\
            const Color := enum {\n    red;\n};\n\nconst Entity.damage := fn(entity: *mut Entity) {};\n\n\
            const Entity.(_ + _) := fn(a: Entity, b: Entity) -> Entity {\n    return a;\n};\n";
        let tree = parse(text.as_bytes(), FileId(0), "main");
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        let symbols = symbols(&tree);
        let nested = symbols_nested(&symbols, text.as_bytes(), Encoding::Utf16);
        let shape = |symbol: &DocumentSymbol| {
            let children: Vec<String> = symbol.children.iter().flatten().map(|child| child.name.clone()).collect();
            (symbol.name.clone(), symbol.kind, children)
        };
        let shapes: Vec<_> = nested.iter().map(shape).collect();
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            shapes,
            [
                ("Entity".to_owned(), SymbolKind::STRUCT, names(&["health", "armor"])),
                ("Color".to_owned(), SymbolKind::ENUM, names(&["red"])),
                ("Entity.damage".to_owned(), SymbolKind::METHOD, names(&[])),
                ("Entity.(_ + _)".to_owned(), SymbolKind::OPERATOR, names(&[])),
            ]
        );
    }

    /// Files that run `at_read` when `watched` is read, or listed where it is a directory.
    struct WatchedFiles {
        files: Arc<dyn FileSystem>,
        watched: &'static str,
        at_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl WatchedFiles {
        fn met(&self, path: &Path) {
            if path == Path::new(self.watched)
                && let Some(act) = lock(&self.at_read).take()
            {
                act();
            }
        }

        /// Has the machine refuse `REFUSED_BYTES` where `watched` is met next.
        fn refuse(&self) {
            let refusal = OutOfMemory { wanted_bytes: REFUSED_BYTES, taken_bytes: 0 };
            *lock(&self.at_read) = Some(Box::new(move || std::panic::panic_any(refusal)));
        }
    }

    const REFUSED_BYTES: usize = 4_242;

    fn is_refusal(message: &str) -> bool {
        message.contains(&format!("internal error: no memory for {REFUSED_BYTES} bytes"))
    }

    /// Of two files that changed on disk, one whose read is refused memory says so and the other takes its new text.
    #[test]
    fn a_refused_read_of_one_changed_file_leaves_the_others_their_change() {
        const THIRD: &str = "file:///project/third.nl";
        let importer = "scope main;\n\nconst other := scope \"other\";\nconst third := scope \"third\";\n";
        let plain = platform(&[("/project/other.nl", "scope other;\n"), ("/project/third.nl", "scope third;\n")]);
        let files =
            WatchedFiles { files: plain.files.clone(), watched: "/project/other.nl", at_read: Mutex::new(None) };
        let files = Arc::new(files);
        let mut steps = Steps::start(&Platform { files: files.clone(), ..plain }, watches());
        steps.step(open(MAIN, importer));
        for path in ["/project/other.nl", "/project/third.nl"] {
            files.write(Path::new(path), b"scope third;\n\nconst x := ;\n").expect("the file writes");
        }
        files.refuse();
        let changes = json!([{ "uri": OTHER, "type": 2 }, { "uri": THIRD, "type": 2 }]);
        let shown = steps.step(notify("workspace/didChangeWatchedFiles", json!({ "changes": changes })));
        let found = |wanted: &str| shown.iter().find(|(uri, ..)| uri == wanted).map(|(.., found)| found.clone());
        assert!(found(OTHER).is_some_and(|found| found.iter().any(|message| is_refusal(message))), "{shown:?}");
        let third = found(THIRD).unwrap_or_default();
        assert!(!third.is_empty(), "{shown:?}");
        assert!(!third.iter().any(|message| is_refusal(message)), "{shown:?}");
        // The next message, a request, reads it again.
        let place = json!({ "textDocument": { "uri": MAIN }, "position": { "line": 2, "character": 7 } });
        let shown = steps.step(ask(1, "textDocument/hover", place));
        let other = shown.iter().find(|(uri, ..)| uri == OTHER).map(|(.., found)| found.clone()).unwrap_or_default();
        assert!(!other.is_empty(), "{shown:?}");
        assert!(!other.iter().any(|message| is_refusal(message)), "{shown:?}");
    }

    /// Why a change was skipped stands at its document, whatever is checked meanwhile, until the client opens the
    /// document again or closes it.
    #[test]
    fn a_skipped_change_says_why_at_its_document_until_it_opens_again_or_closes() {
        const WHY: &str = "the machine refuses memory";
        let mut steps = Steps::start(&platform(&[("/project/other.nl", "scope other;\n")]), watches());
        let importer = "scope main;\n\nconst other := scope \"other\";\n";
        steps.step(open(MAIN, importer));
        steps.step(open(OTHER, WRONG));
        let skip = || notify(DOCUMENT_SKIPPED, json!({ "uri": OTHER, "message": WHY }));
        let of_other = |shown: Vec<(String, Option<i64>, Vec<String>)>| -> Vec<Vec<String>> {
            shown.into_iter().filter(|(uri, ..)| uri == OTHER).map(|(.., found)| found).collect()
        };
        assert_eq!(of_other(steps.step(skip())), [[WHY.to_owned()]]);
        let edited = of_other(steps.step(replace(MAIN, 2, &format!("{importer}\n"))));
        assert!(edited.is_empty(), "{edited:?}");
        let opened = of_other(steps.step(open(OTHER, WRONG)));
        assert!(matches!(&opened[..], [found] if !found.is_empty() && found[0] != WHY), "{opened:?}");
        steps.step(skip());
        let close = notify("textDocument/didClose", json!({ "textDocument": { "uri": OTHER } }));
        assert_eq!(of_other(steps.step(close)).last(), Some(&Vec::new()));
    }

    /// An edit whose update is refused memory says so at the document, and the next request answers from its text.
    #[test]
    fn an_edit_whose_update_is_refused_is_taken_with_the_next_message() {
        let plain = platform(&[("/toolchain/engine/window.nl", "scope window;\n")]);
        // A folder that does not list has every update list them all again.
        plain.faults.paths_fail(vec![PathBuf::from("/toolchain/engine")]);
        let files = WatchedFiles { files: plain.files.clone(), watched: "/toolchain", at_read: Mutex::new(None) };
        let files = Arc::new(files);
        let mut steps = Steps::start(&Platform { files: files.clone(), ..plain }, watches());
        steps.step(open(MAIN, PUBLIC));
        let hover = |id: i32| {
            let place = json!({ "textDocument": { "uri": MAIN }, "position": { "line": 2, "character": 11 } });
            ask(id, "textDocument/hover", place)
        };
        files.refuse();
        let edited = PUBLIC.replace("u8", "u32");
        let shown = steps.step(replace(MAIN, 2, &edited));
        assert!(lock(&files.at_read).is_none(), "the update lists the toolchain's scopes");
        // Of the update that is refused again the request says so itself.
        files.refuse();
        assert_eq!(response(&steps.sent(hover(1)), 1), Err(-32603));
        let sent = steps.sent(hover(2));
        let answer = response(&sent, 2).expect("the hover answers").to_string();
        assert!(answer.contains("u32"), "{answer}");
        assert_eq!(publishes(&sent), [(MAIN.to_owned(), Some(2), Vec::new())]);
        let [(uri, version, found)] = &shown[..] else { panic!("the document says so: {shown:?}") };
        assert_eq!((uri.as_str(), *version, found.len()), (MAIN, Some(2), 1));
        assert!(is_refusal(&found[0]), "{found:?}");
    }

    /// The refusal a document shows ends with the document, also where it closes before its new check has published, and
    /// a skipped change shows its own reason in its place.
    #[test]
    fn a_refused_update_shows_nothing_at_a_document_that_ends_before_its_check() {
        let ends = [
            notify("textDocument/didClose", json!({ "textDocument": { "uri": MAIN } })),
            notify(DOCUMENT_SKIPPED, json!({ "uri": MAIN, "message": "skipped" })),
        ];
        for (end, last) in ends.into_iter().zip([Vec::new(), vec!["skipped".to_owned()]]) {
            for is_taken_again in [false, true] {
                let plain = platform(&[("/toolchain/engine/window.nl", "scope window;\n")]);
                plain.faults.paths_fail(vec![PathBuf::from("/toolchain/engine")]);
                let files =
                    WatchedFiles { files: plain.files.clone(), watched: "/toolchain", at_read: Mutex::new(None) };
                let files = Arc::new(files);
                let mut steps = Steps::start(&Platform { files: files.clone(), ..plain }, watches());
                steps.step(open(MAIN, PUBLIC));
                files.refuse();
                let shown = steps.step(replace(MAIN, 2, WRONG));
                assert!(shown.iter().any(|(.., found)| found.iter().any(|message| is_refusal(message))), "{shown:?}");
                if is_taken_again {
                    // Its checks end unrun, as those that the next message is faster than.
                    let document = json!({ "textDocument": { "uri": MAIN } });
                    drop(steps.server.handle(ask(1, "textDocument/documentSymbol", document)));
                }
                let shown = steps.step(end.clone());
                assert_eq!(shown.last().map(|(uri, _, found)| (uri.as_str(), found)), Some((MAIN, &last)), "{shown:?}");
            }
        }
    }

    /// A program that the machine refuses its memory at every message ends no request of another: one asked before the
    /// next message is answered with its result, and the other program is not checked again.
    #[test]
    fn a_program_that_stays_refused_ends_no_request_of_another() {
        let plain = platform(&[("/project/huge.nl", "scope huge;\n")]);
        let files = WatchedFiles { files: plain.files.clone(), watched: "/project/huge.nl", at_read: Mutex::new(None) };
        let files = Arc::new(files);
        let mut steps = Steps::start(&Platform { files: files.clone(), ..plain }, watches());
        steps.step(open(MAIN, PUBLIC));
        files.refuse();
        let shown = steps.step(open(OTHER, "scope other;\n\nconst huge := scope \"huge\";\n"));
        assert!(shown.iter().any(|(uri, _, found)| uri == OTHER && is_refusal(&found[0])), "{shown:?}");
        let place = json!({ "textDocument": { "uri": MAIN }, "position": { "line": 2, "character": 11 } });
        files.refuse();
        let asked = steps.server.handle(ask(1, "textDocument/hover", place.clone()));
        let (next_ended, next_waits) = std::sync::mpsc::channel();
        let (handled, handles) = std::sync::mpsc::channel();
        files.refuse();
        ThreadExecutor::new(2).run(Box::new(move |spawner| {
            // The next message must not wait for it; where it does, the request runs after a moment, and has been ended.
            spawner.spawn(Box::new(move |spawner| {
                let _ended: Result<(), _> = next_waits.recv_timeout(std::time::Duration::from_secs(1));
                asked.into_iter().for_each(|job| spawner.spawn(job));
            }));
            let next = steps.server.handle(ask(2, "textDocument/hover", place));
            drop(next_ended);
            assert!(handled.send((steps, next)).is_ok(), "the test waits for it");
        }));
        let (mut steps, next) = handles.recv().expect("the message is handled");
        let sent = steps.jobs_run(next);
        for id in [1, 2] {
            let answer = response(&sent, id).expect("the hover answers").to_string();
            assert!(answer.contains("u8"), "{answer}");
        }
        assert!(publishes(&sent).iter().all(|(uri, ..)| uri == OTHER), "{sent:?}");
    }

    /// What only `frame_skip` says is not taken from a client.
    #[test]
    fn a_skipped_document_that_a_client_names_is_dropped() {
        let framed = |message: Message| {
            let mut frame = Vec::new();
            message.write(&mut frame).expect("a vector takes every byte");
            frame
        };
        let skipped = framed(notify(DOCUMENT_SKIPPED, json!({ "uri": MAIN, "message": "skipped" })));
        let input = [skipped, framed(notify("exit", Value::Null))].concat();
        let read = frame_read(&mut &input[..]).expect("the frames read");
        assert!(matches!(&read, Frame::Message(Message::Notification(sent)) if sent.method == "exit"), "{read:?}");
    }

    /// A document whose text was skipped as it opened says why until it closes.
    #[test]
    fn a_skipped_opening_says_why_at_its_document_until_it_closes() {
        let mut steps = Steps::start(&platform(&[]), watches());
        let shown = steps.step(notify(DOCUMENT_SKIPPED, json!({ "uri": MAIN, "message": "skipped" })));
        assert_eq!(shown, [(MAIN.to_owned(), None, vec!["skipped".to_owned()])]);
        let shown = steps.step(notify("textDocument/didClose", json!({ "textDocument": { "uri": MAIN } })));
        assert_eq!(shown, [(MAIN.to_owned(), None, Vec::new())]);
    }

    /// A directory whose listing is refused memory is listed again when it is next asked for.
    #[test]
    fn a_refused_listing_of_public_names_is_made_again() {
        let plain = platform(&[("/project/a.nl", "scope a;\n")]);
        let files = WatchedFiles { files: plain.files.clone(), watched: "/project", at_read: Mutex::new(None) };
        let names = PublicNames::default();
        let list = || names.directories_list(Projects::new(&files, Path::new("/toolchain")), &[Path::new("/project")]);
        list();
        files.write(Path::new("/project/b.nl"), b"scope b;\n").expect("the file writes");
        names.directories_forget();
        files.refuse();
        assert!(std::panic::catch_unwind(AssertUnwindSafe(list)).is_err(), "the listing meets the refusal");
        list();
        assert_eq!(names.paths(&[Path::new("/project")]), ["/project/a.nl", "/project/b.nl"].map(PathBuf::from));
    }

    /// Why a change was skipped goes with its document, also where that opens again and closes before its check.
    #[test]
    fn a_skipped_change_shows_nothing_once_its_document_opened_again_and_closed() {
        let mut steps = Steps::start(&platform(&[]), watches());
        steps.step(open(MAIN, WRONG));
        steps.step(notify(DOCUMENT_SKIPPED, json!({ "uri": MAIN, "message": "skipped" })));
        // Its check ends unrun, as one that the next message is faster than.
        drop(steps.server.handle(open(MAIN, WRONG)));
        let mut shown = publishes(&steps.client.receiver.try_iter().collect::<Vec<_>>());
        shown.extend(steps.step(notify("textDocument/didClose", json!({ "textDocument": { "uri": MAIN } }))));
        assert_eq!(shown.last(), Some(&(MAIN.to_owned(), None, Vec::new())), "{shown:?}");
    }

    /// An update that panics halfway says so at the document and is taken with the next message.
    #[test]
    fn an_edit_whose_update_panics_is_taken_with_the_next_message() {
        let platform = platform(&[]);
        let mut steps = Steps::start(&platform, watches());
        steps.step(open(MAIN, PUBLIC));
        let session = session_begin(SessionOptions {
            clock: platform.clock.clone(),
            fault_probe: Some(FaultProbe::Panic("lsp.update".to_owned())),
            log_level: Level::Error,
        });
        let shown = steps.step(replace(MAIN, 2, &PUBLIC.replace("u8", "u32")));
        drop(session.end());
        assert!(matches!(&shown[..], [(_, Some(2), found)] if found.len() == 1), "{shown:?}");
        let place = json!({ "textDocument": { "uri": MAIN }, "position": { "line": 2, "character": 11 } });
        let sent = steps.sent(ask(1, "textDocument/hover", place));
        let answer = response(&sent, 1).expect("the hover answers").to_string();
        assert!(answer.contains("u32"), "{answer}");
        assert_eq!(publishes(&sent), [(MAIN.to_owned(), Some(2), Vec::new())]);
    }

    /// What is skipped is told by its head and its end alone, in any order of its keys.
    #[test]
    fn a_skipped_message_is_answered_under_its_id_and_closes_the_document_it_would_have_changed() {
        let long = "x \\\"textDocument\\\": ".repeat(2_000);
        let change = r#""method":"textDocument/didChange""#;
        let document = r#""textDocument": {"uri":"file:///project/main.nl","version":2}"#;
        let changes = format!(r#""contentChanges":[{{"text":"{long}"}}]"#);
        let closes = |content: &str| {
            let (read, frame) = frame_skip(&mut content.as_bytes(), content.len() as u64).expect("the content reads");
            assert_eq!(read, content.len() as u64);
            let Frame::Refused { answer, closes } = frame else { panic!("the content is refused") };
            let answer = String::from_utf8(answer).expect("the answer is UTF-8");
            let (_, answer) = answer.split_once("\r\n\r\n").expect("a header");
            let id = serde_json::from_str::<Value>(answer).expect("the answer is JSON")["id"].clone();
            let closes = closes.map(|message| {
                let Message::Notification(sent) = message else { panic!("a notification closes a document") };
                (sent.method, sent.params["uri"].clone())
            });
            (id, closes)
        };
        let closed = Some((DOCUMENT_SKIPPED.to_owned(), json!(MAIN)));
        let opened = format!(r#""textDocument":{{"uri":"file:///project/main.nl","text":"{long}"}}"#);
        let opened = format!(r#"{{"method":"textDocument/didOpen","params":{{{opened}}}}}"#);
        assert_eq!(closes(&opened), (Value::Null, closed.clone()));
        for params in [format!("{document},{changes}"), format!("{changes},{document}")] {
            for content in
                [format!(r#"{{{change},"params":{{{params}}}}}"#), format!(r#"{{"params":{{{params}}},{change}}}"#)]
            {
                assert_eq!(closes(&content), (Value::Null, closed.clone()), "{}", &content[..80]);
            }
        }
        let asked =
            format!(r#"{{"id":7,"method":"textDocument/hover","params":{{{document},"id":8,"data":"{long}"}}}}"#);
        assert_eq!(closes(&asked), (json!(7), None));
        // A value that reads as a key is none.
        let named = format!(r#"{{"about":["id","uri"],"id":7,{change},"params":{{{document},{changes}}}}}"#);
        assert_eq!(closes(&named), (json!(7), closed.clone()));
        // An id inside the parameters is not the request's.
        let asked = format!(r#"{{"method":"m","params":{{"id":8,"data":"{long}"}},"id":7}}"#);
        assert_eq!(closes(&asked), (Value::Null, None));
    }

    impl FileSystem for WatchedFiles {
        fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
            self.met(path);
            self.files.read_into(path, bytes)
        }

        fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.files.write(path, bytes)
        }

        fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
            self.met(path);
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

        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.files.rename(from, to)
        }
    }

    /// A file that only a rename reads, after the load, to see whether it uses the name.
    const MADE: &str = "/project/vendor/made.nl";

    /// The answer to a request on `one` when `act` runs in the middle of the read of `watched`, the last of the job for
    /// `MADE` and one of its load for `USER`.
    fn answer_during(
        method: &str,
        watched: &'static str,
        act: impl FnOnce(&Arc<Shared>) + Send + 'static,
    ) -> Result<Value, i32> {
        let user =
            "scope user;\n\nconst main := scope \"main\";\n\nconst two := fn() -> u8 {\n    return main.one();\n};\n";
        let build = ("/project/build.nl", "scope build;\n");
        let plain = platform(&[("/project/main.nl", PUBLIC), (USER, user), build, (MADE, "scope made;\n")]);
        let files = Arc::new(WatchedFiles { files: plain.files.clone(), watched, at_read: Mutex::new(None) });
        let watched = Platform { files: files.clone(), ..plain };
        let (connection, client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(connection), &watched, executor.clone(), settings());
        let place = json!({
            "textDocument": { "uri": MAIN }, "position": { "line": 2, "character": 11 },
            "context": { "includeDeclaration": false }, "newName": "renamed",
        });
        for message in [initialize(json!({})), vec![open(MAIN, PUBLIC)]].concat() {
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
        }
        let jobs = server.handle(ask(1, method, place));
        let shared = server.shared.clone();
        *lock(&files.at_read) = Some(Box::new(move || act(&shared)));
        executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
        assert!(lock(&files.at_read).is_none(), "the job reads the file that is not open");
        watched.invariants.laws_check(
            "test.answered",
            &ServerState { server: &server, is_idle: true },
            ServerState::LAWS,
        );
        response(&client.receiver.try_iter().collect::<Vec<_>>(), 1)
    }

    #[test]
    fn a_project_request_ends_with_the_cancel_or_the_edit_that_came_during_any_of_its_reads() {
        let asked = [("textDocument/references", USER), ("textDocument/rename", USER), ("textDocument/rename", MADE)];
        for (method, watched) in asked {
            let found = answer_during(method, watched, |_| {}).expect("nothing stops it");
            assert_ne!(found, Value::Null, "{method} finds the use in the file that is not open");
            let cancelled = answer_during(method, watched, |shared| shared.request_cancel(&1.into()));
            assert_eq!(cancelled, Err(ErrorCode::RequestCanceled as i32), "{method}, {watched}");
            let edited = answer_during(method, watched, |shared| shared.projects_outdate());
            assert_eq!(edited, Err(ErrorCode::ContentModified as i32), "{method}, {watched}");
        }
    }

    /// The call of a function whose C library is not known has no type, so the field read from its result is found only
    /// where the project of the search knows the libraries that the toolchain ships.
    #[test]
    fn references_reach_through_the_calls_of_a_shipped_c_library() {
        let text = "scope main;\n\nconst Entry := struct {\n    size: u32;\n};\n\n\
                    @c_import(.{ library = \"zip\" })\nconst entry_first: fn() -> *Entry;\n\n\
                    const size_first := fn() -> u32 {\n    return entry_first().size;\n};\n";
        let field = json!({
            "textDocument": { "uri": MAIN }, "position": { "line": 3, "character": 5 },
            "context": { "includeDeclaration": false },
        });
        let messages = vec![open(MAIN, text), ask(1, "textDocument/references", field)];
        let shipped = Settings { libraries: BTreeSet::from(["zip".to_owned()]), ..settings() };
        let executor = Arc::new(SimulatedExecutor::new(Seed(0)));
        let parts = [initialize(json!({})), messages, end()];
        let (_, sent) = session_with(shipped, &platform(&[("/project/main.nl", text)]), executor, parts.concat());
        assert_eq!(publishes(&sent), [(MAIN.to_owned(), Some(1), Vec::new())], "the open program knows the library");
        let found = response(&sent, 1).expect("the references are answered");
        let read = json!({ "start": { "line": 10, "character": 25 }, "end": { "line": 10, "character": 29 } });
        assert_eq!(found, json!([{ "uri": MAIN, "range": read }]));
    }

    /// A save and an open that change no text leave the project's answers current; an edit, and a change on disk of a
    /// file no program holds, do not.
    #[test]
    fn only_a_changed_text_outdates_a_projects_answers() {
        let platform = platform(&[("/project/main.nl", IMPORTER), ("/project/alone.nl", "scope alone;\n")]);
        let (server, _client) = Connection::memory();
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(Seed(0)));
        let mut server = LanguageServer::new(Arc::new(server), &platform, executor.clone(), settings());
        let mut outdates = |message| {
            let before = server.shared.revision.load(Ordering::Acquire);
            let jobs = server.handle(message);
            executor.run(Box::new(move |spawner| jobs.into_iter().for_each(|job| spawner.spawn(job))));
            server.shared.revision.load(Ordering::Acquire) != before
        };
        for message in [initialize(json!({})), vec![open(MAIN, IMPORTER)]].concat() {
            outdates(message);
        }
        let saved = || notify("textDocument/didSave", json!({ "textDocument": { "uri": MAIN } }));
        assert!(!outdates(saved()), "the import that is missing still is");
        assert!(!outdates(open(MAIN, IMPORTER)));
        assert!(outdates(replace(MAIN, 2, CLEAN)));
        let changes = json!([{ "uri": "file:///project/alone.nl", "type": 2 }]);
        assert!(outdates(notify("workspace/didChangeWatchedFiles", json!({ "changes": changes }))));
    }

    /// The messages of each file that has any, sorted, by its URI.
    type Reported = BTreeMap<String, Vec<String>>;

    /// A server that checks `std/` on many threads publishes what it does on one, each time, and beside the forms of
    /// later phases the errors `nya check` reports: neither depends on which thread met such a form first. The errors
    /// of `build.nl` and `context.nl`, 2026-12-24, stand beside a form that most files read, and were lost with it.
    #[test]
    fn a_server_of_many_threads_publishes_of_std_what_nya_check_reports() {
        const THREADS: usize = 8;
        const RUNS: usize = 5;
        const FORM: &str = "not supported yet: ";
        // Of `std/` a program checks what it names: here a type with errors in what it reaches and one with a form.
        let importer = "scope main;\n\nconst list := scope \"std/list\";\n\
                        const clock := scope \"std/clock\";\n\n\
                        const grown := fn() {\n    let growth := list.Growth.{};\n};\n\n\
                        const held := fn() {\n    let table := clock.Table;\n};\n";
        let platform = platform(&[("/project/main.nl", importer)]);
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib");
        let real = RealFileSystem::new();
        for scope in [loader::STD_DIRECTORY, loader::LANGUAGE_DIRECTORY] {
            for path in directory_files(&real, &checkout.join(scope)).expect("the checkout's folder lists") {
                let relative = path.strip_prefix(&checkout).expect("it stands under `lib/`");
                let held = settings().library_checkout.join(relative);
                platform.files.write(&held, &real.read(&path).expect("a file of it reads")).expect("the file writes");
            }
        }

        let published = |executor: Arc<dyn Executor>| -> Reported {
            let mut steps = Steps::start_on(&platform, executor, json!({}));
            let mut reported = Reported::new();
            for (uri, _, mut messages) in steps.step(open(MAIN, importer)) {
                messages.sort();
                reported.insert(uri, messages);
            }
            reported.retain(|_, messages| !messages.is_empty());
            reported
        };
        let on_one = published(Arc::new(SimulatedExecutor::new(Seed(0))));
        let (forms, others): (Vec<&String>, Vec<&String>) =
            on_one.values().flatten().partition(|message| message.starts_with(FORM));
        assert!(
            !forms.is_empty() && !others.is_empty(),
            "what the program names checks clean, so it has to name something else of std with errors and forms"
        );

        let layout = Layout {
            library: Library::of_scopes(settings().library_checkout, &["std"]),
            project: PathBuf::from("/project"),
        };
        let main = Path::new("/project/main.nl");
        let loaded = loader::load(&platform, &SimulatedExecutor::new(Seed(0)), layout, main, shaders_refused);
        let mut checked = Reported::new();
        for held in &loaded.files {
            let (diagnostics, _) = loaded.file_check(held.file);
            let mut messages: Vec<String> = diagnostics.into_iter().map(|diagnostic| diagnostic.message).collect();
            messages.sort();
            checked.insert(format!("file://{}", loaded.database.path(held.file).display()), messages);
        }
        checked.retain(|_, messages| !messages.is_empty());
        let mut errors = on_one.clone();
        errors.values_mut().for_each(|messages| messages.retain(|message| !message.starts_with(FORM)));
        errors.retain(|_, messages| !messages.is_empty());
        assert_eq!(errors, checked);

        for run in 0..RUNS {
            assert_eq!(published(Arc::new(ThreadExecutor::new(THREADS))), on_one, "run {run}");
        }
    }

    /// Edits sent faster than their checks end, on threads: the versions published never go back, the last one is the
    /// last text's, and each request is answered once, by a result, its cancellation or a newer edit.
    #[test]
    fn edits_on_threads_end_the_checks_before_them() {
        const EDITS: i32 = 200;
        let platform = platform(&[("/project/other.nl", "scope other;\n")]);
        let mut messages = vec![open(MAIN, WRONG)];
        for version in 2..=EDITS {
            let text = match version % 4 {
                0 => IMPORTER,
                1 | 3 => WRONG,
                _ => CLEAN,
            };
            messages.push(replace(MAIN, version, text));
            messages.push(ask(
                1000 + version,
                "textDocument/documentSymbol",
                json!({ "textDocument": { "uri": MAIN } }),
            ));
            messages.push(ask(
                2000 + version,
                "textDocument/references",
                json!({
                    "textDocument": { "uri": MAIN }, "position": { "line": 2, "character": 7 },
                    "context": { "includeDeclaration": true },
                }),
            ));
            if version % 5 == 0 {
                messages.push(notify("$/cancelRequest", json!({ "id": 2000 + version })));
            }
            if version % 3 == 0 {
                messages.push(notify("$/cancelRequest", json!({ "id": 1000 + version })));
            }
        }
        messages.push(replace(MAIN, EDITS + 1, WRONG));
        let (server, client) = Connection::memory();
        let (sent, code) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicU8::new(EXIT_INTERNAL)));
        let (received, ended) = (sent.clone(), code.clone());
        ThreadExecutor::new(2).run(Box::new(move |spawner| {
            spawner.spawn(Box::new(move |_| {
                for message in [initialize(json!({})), messages].concat() {
                    client.sender.send(message).expect("the server's end is open");
                }
                for message in &client.receiver {
                    let last = publishes(std::slice::from_ref(&message))
                        .iter()
                        .any(|(_, version, _)| *version == Some(i64::from(EDITS + 1)));
                    lock(&received).push(message);
                    if last {
                        break;
                    }
                }
                for message in end() {
                    client.sender.send(message).expect("the server's end is open");
                }
                lock(&received).extend(&client.receiver);
            }));
            let executor: Arc<dyn Executor> = Arc::new(ThreadExecutor::new(4));
            ended.store(serve(server, &platform, &executor, settings()), Ordering::Release);
        }));
        let sent = std::mem::take(&mut *lock(&sent));
        assert_eq!(code.load(Ordering::Acquire), 0);
        let last = publishes(&sent).pop().expect("the last text is published");
        assert_eq!((last.1, last.2.len()), (Some(i64::from(EDITS + 1)), 1), "the last text's one error");
        let versions: Vec<Option<i64>> = publishes(&sent).iter().map(|(_, version, _)| *version).collect();
        assert!(versions.is_sorted(), "{versions:?}");
        for version in 2..=EDITS {
            let answered = response(&sent, 1000 + version);
            let stopped = [ErrorCode::ContentModified as i32, ErrorCode::RequestCanceled as i32];
            assert!(answered.as_ref().map_or_else(|code| stopped.contains(code), Value::is_array), "{answered:?}");
            let answered = response(&sent, 2000 + version);
            assert!(answered.as_ref().map_or_else(|code| stopped.contains(code), Value::is_array), "{answered:?}");
        }
        let count = sent.iter().filter(|message| matches!(message, Message::Response(_))).count();
        assert_eq!(count, 2 * (EDITS as usize - 1) + 2, "each request is answered once");
    }
}
