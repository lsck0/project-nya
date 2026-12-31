//! The check that follows one whose answers may follow from the order of its queries, COMPILER_SPEC, LSP and the tool
//! surface: what stands published once it has ended is what `nya check` says of the same texts, R-081, whatever was
//! asked before the edit, in which program and while it ran.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fuzz::checkout::SHADER_COMPILER;
use fuzz::session::{SESSION_LIBRARY_PATH, Script, Transcript, crash_absent_assert};
use harness::crash::CrashContext;
use harness::jobs::{Executor, Spawner, ThreadExecutor};
use harness::sim::{Platform, Seed, SimulatedEnvironment};
use lsp::language_server::{Settings, serve};
use lsp_server::{Connection, Message};
use serde_json::{Value, json};

use crate::{LIBRARY_PATH, cli_events, script_platform};

/// `run` with the stack that `nya lsp` checks on.
fn deep_run<Written>(script: Written, platform: &Platform) -> Transcript
where
    Written: Fn() -> Script + Sync,
{
    harness::jobs::deep_stack_run(|| script().run(platform, Seed(0)))
}

/// An error of a file that stands in another one is shown there at the file's own label, never at the lines of the other.
#[test]
fn r081_an_error_that_stands_in_another_file_is_shown_at_the_files_own_place() {
    let main = "scope main;\nconst o := scope \"other\";\n\n\npub const a: u64 = o.b;
pub const c := fn(value: u64) -> u64 requires a < 9 { return value; };\n";
    let other = "scope other;\nconst m := scope \"main\";\npub const b: u64 = m.c(1);\n";
    let platform = script_platform(&[]);
    let uris = ["file:///project/other.nl", "file:///project/main.nl"];
    let opened = || {
        let mut script = Script::new();
        script.open(uris[0], 1, other);
        script.open(uris[1], 1, main);
        script
    };
    let transcript = deep_run(opened, &platform);
    let mut shown = 0;
    for (uri, line) in uris.into_iter().zip([2, 4]) {
        for diagnostic in transcript.diagnostics(uri) {
            assert_eq!(diagnostic["range"]["start"]["line"], line, "{uri}: {diagnostic}");
            shown += 1;
        }
    }
    assert!(shown > 0, "the circle is an error");
}

/// The codes and the lines of what stands published after the file at place `edited` has the text `after`. The requests
/// before the edit have the check of the first texts end first.
fn edited_shown(files: [(&str, &str); 3], edited: usize, after: &str) -> [Vec<(Value, Value)>; 3] {
    let (edited_uri, before) = files[edited];
    let written = || {
        let mut script = Script::new();
        files.into_iter().for_each(|(uri, text)| script.open(uri, 1, text));
        for (uri, _) in files {
            script.hints(uri);
        }
        script.edit(edited_uri, 2, before, after);
        script
    };
    let transcript = deep_run(written, &script_platform(&[]));
    let place = |found: &Value| (found["code"].clone(), found["range"]["start"]["line"].clone());
    files.map(|(uri, _)| transcript.diagnostics(uri).iter().map(place).collect())
}

/// An edit that makes a circle through clauses has the errors of `nya check`, R-081: which of its members are in error
/// follows from the file that is checked first.
#[test]
fn r081_an_edit_that_makes_a_circle_has_the_errors_of_a_new_check() {
    let main = "scope main;\nconst arc := scope \"arc\";\nconst bow := scope \"bow\";\n";
    let arc = "scope arc;
const bow := scope \"bow\";
pub const f := fn() -> u64 { return g(2); };
pub const g := fn(value: u64) -> u64 requires bow.a() < 9 { return value; };
";
    let before = "scope bow;\nconst arc := scope \"arc\";\npub const a := fn() -> u64 { return 1; };\n";
    let after = "scope bow;
const arc := scope \"arc\";
pub const a := fn() -> u64 { return b(); };
pub const b := fn() -> u64 { return c(2); };
pub const c := fn(value: u64) -> u64 requires arc.f() < 9 { return value; };
";
    let files =
        [("file:///project/arc.nl", arc), ("file:///project/bow.nl", before), ("file:///project/main.nl", main)];
    let refused = |line: u32| vec![(json!("N0012"), json!(line))];
    assert_eq!(edited_shown(files, 1, after), [refused(2), refused(3), Vec::new()]);
}

/// An edit that puts a clause's circle below the values of other constants has the errors of a new check, R-081: what
/// those constants kept is not verified, which would meet the circle from the innermost body on.
#[test]
fn r081_an_edit_that_puts_a_circle_below_other_constants_has_the_errors_of_a_new_check() {
    let main = "scope main;\nconst k0 := scope \"arc\";\nconst k1 := scope \"bow\";\n";
    let bow = "scope bow;
const o := scope \"arc\";
pub const f0 := fn() -> u64 { return o.c4; };
pub const c1: u64 = o.c1;
pub const c5: u64 = c10;
pub const f7 := fn() -> u64 { return g9(2); };
pub const g9 := fn(value: u64) -> u64 requires o.f10() < 9 { return value + c1; };
pub const c10: u64 = f7();
";
    let before = "scope arc;\nconst o := scope \"bow\";\npub const f10 := fn() -> u64 { return g11(2); };\n";
    let after = "scope arc;
const o := scope \"bow\";
pub const c1: u64 = g7(1);
pub const c3: u64 = g11(1);
pub const c4: u64 = o.c5;
pub const g7 := fn(value: u64) -> u64 requires c11 < 9 { return value; };
pub const f10 := fn() -> u64 { return g11(2); };
pub const c11: u64 = 4;
pub const g11 := fn(value: u64) -> u64 requires o.f0() < 9 { return value + c3; };
";
    let files =
        [("file:///project/arc.nl", before), ("file:///project/bow.nl", bow), ("file:///project/main.nl", main)];
    let circular = vec![(json!("N0041"), json!(8))];
    let refused = vec![(json!("N0012"), json!(5))];
    assert_eq!(edited_shown(files, 0, after), [circular, refused, Vec::new()]);
}

/// An edit that leaves imports without an end has their error where `nya check` has it, R-081. Which of them is met
/// first follows from the documents in the order they are checked and from what the check before the edit left known.
#[test]
fn r081_an_edit_that_leaves_an_import_without_an_end_has_the_error_of_a_new_check() {
    let main = "scope main;\nconst k0 := scope \"arc\";\nconst k1 := scope \"bow\";
const a := scope \"arc\"(.{ n = 2 });\nconst z: u64 = a.v;\n";
    let bow = "scope bow(n: u64 = 0, k: u64 = n + 1) requires g();
const s := scope \"arc\"(.{ n = n + 2, k = k + 2 });
const g := fn() -> b8 { const q := scope \"arc\"(.{ n = n + 1 }); return q.v < 9000; };
pub const v: u64 = s.v;
";
    let before = "scope arc(n: u64 = 2, k: u64 = n + 1) requires s.v < 5000;
const s := scope \"arc\"(.{ n = n, k = n + 2 });
const h: u64 = s.v % 3 + 1;
const g := fn() -> b8 { const q := scope \"arc\"(.{ n = 3 }); return q.v < 9000; };
pub const v: u64 = k + 1;
";
    let after = "scope arc(n: u64 = 0, k: u64 = 0, t: u8[n % 4 + 1] = .{});
const s := scope \"bow\"(.{ n = n, k = k + 1 });
const h: u64 = 1;
const g := fn() -> b8 { const q := scope \"arc\"(.{ n = 1 }); return q.v < 9000; };
pub const v: u64 = k + 1;
";
    let files =
        [("file:///project/arc.nl", before), ("file:///project/bow.nl", bow), ("file:///project/main.nl", main)];
    let without_an_end = vec![(json!("N0050"), json!(3))];
    assert_eq!(edited_shown(files, 0, after), [without_an_end, Vec::new(), Vec::new()]);
}

/// An error as the server and `nya check` say it: its code and its message.
type Said = BTreeSet<(String, String)>;

fn said(error: &Value) -> (String, String) {
    let words = |key: &str| error[key].as_str().unwrap_or_default().to_owned();
    (words("code"), words("message"))
}

fn project_uri(name: &str) -> String {
    format!("file:///project/{name}")
}

/// What `nya check` of `root` says at places in the file `name`.
fn checked(platform: &Platform, root: &str, name: &str) -> Said {
    let library = vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())];
    let platform =
        &Platform { environment: Arc::new(SimulatedEnvironment::new(Vec::new(), library, 1)), ..platform.clone() };
    let (_, events) = harness::jobs::deep_stack_run(|| cli_events(platform, &["check", &format!("/project/{root}")]));
    let stands_in = |event: &&Value| {
        let mut spans = event["spans"].as_array().into_iter().flatten();
        spans.any(|span| span["primary"] == true && span["file"] == format!("/project/{name}"))
    };
    events.iter().filter(stands_in).map(said).collect()
}

/// A file whose type of `t` leads to as many scopes of `step` as `n` says, which no written import gives.
const RING: &str = "scope ring(n: u64 = 0, t: u8[h] = .{}, j: u64 = 0);
const c := scope \"step\"(.{ n = if j == 5 { 0 } else { n } });
const h: u64 = c.w;
pub const w: u64 = c.w;
";
const STEP: &str = "scope step(n: u64 = 0);
const s := scope \"step\"(.{ n = if n == 0 { 0 } else { n - 1 } });
pub const w: u64 = if n == 0 { 1 } else { s.w };
";

/// Scopes that only a type is read under count wherever they were made: an edit elsewhere asks for none of them again,
/// and the import that leads to too many of them keeps its error.
#[test]
fn r081_an_import_without_an_end_keeps_its_error_after_an_edit_elsewhere() {
    for (steps, count) in [(200, 0), (300, 0), (600, 1)] {
        let main = format!(
            "scope main;\nconst a := scope \"ring\"(.{{ n = {steps}, t = .{{}}, j = 5 }});\nconst z: u64 = a.w;\n"
        );
        let platform = script_platform(&[("main.nl", &main), ("ring.nl", RING), ("step.nl", STEP)]);
        let expected = checked(&platform, "main.nl", "step.nl");
        assert_eq!(expected.len(), count, "{steps} steps: {expected:?}");
        let uri = project_uri("main.nl");
        let once = format!("{main}const y: u64 = 1;\n");
        let twice = format!("{once}const x: u64 = 2;\n");
        // Each text in turn, and after it a request whose answer says where the server stands.
        let session = || {
            let mut script = Script::new();
            script.open(&uri, 1, &main);
            let opened = script.symbols(&uri);
            script.edit(&uri, 2, &main, &once);
            let edited = script.symbols(&uri);
            script.edit(&uri, 3, &once, &twice);
            let edited_again = script.symbols(&uri);
            (script.run(&platform, Seed(0)), [opened, edited, edited_again])
        };
        let (transcript, marks) = harness::jobs::deep_stack_run(session);
        for (edits, mark) in marks.into_iter().enumerate() {
            assert_eq!(
                shown_before(&transcript, mark, &project_uri("step.nl")),
                expected,
                "after {edits} edits of\n{main}"
            );
        }
    }
}

/// What stood published for `uri` when request `id` was answered.
fn shown_before(transcript: &Transcript, id: i32, uri: &str) -> Said {
    let mut shown = Said::new();
    for message in &transcript.messages {
        if let Message::Notification(sent) = message
            && sent.params["uri"] == uri
        {
            shown = sent.params["diagnostics"].as_array().into_iter().flatten().map(said).collect();
        } else if let Message::Response(answer) = message
            && answer.id == id.into()
        {
            return shown;
        }
    }
    panic!("request {id} is answered")
}

const FIRST: &str = "scope first;\nconst ka := scope \"a\";\nconst kb := scope \"b\";\nconst kc := scope \"c\";\n";
const MAIN: &str = "scope main;
const ka := scope \"a\";
const kb := scope \"b\";
const kc := scope \"c\";
const s := scope \"c\";
const o := scope \"b\";
const g := fn() -> b8 { return (o.h(1) + w) < 9000; };
pub const v: u64 = (if s.w == 0 { 0 } else { o.v });
pub const w: u64 = (if s.w == 0 { 0 } else { h(1) });
pub const f := fn() -> u64 { return (if 3 == 0 { 0 } else { f() }); };
pub const h := fn(value: u64) -> u64 requires (o.f() + 3) < 9 { return value + o.v; };
";
const A: &str = "scope a;
const s := scope \"c\";
const o := scope \"b\";
const g := fn() -> b8 { return (o.h(1)) < 9000; };
pub const v: u64 = o.h(1) + o.v;
pub const w: u64 = o.f() + 3;
pub const f := fn() -> u64 { return (if s.h(2) == 0 { 0 } else { 1 }); };
pub const h := fn(value: u64) -> u64 requires (3 + o.v) < 9 { return value + w; };
";
const B: &str = "scope b;
const s := scope \"c\";
const o := scope \"c\";
const g := fn() -> b8 { return ((if w == 0 { 0 } else { h(1) })) < 9000; };
pub const v: u64 = o.h(1) + s.v;
pub const w: u64 = o.h(1) + s.w;
pub const f := fn() -> u64 { return (if o.v == 0 { 0 } else { o.f() }); };
pub const h := fn(value: u64) -> u64 requires (o.f() + o.f()) < 9 { return value + o.h(1); };
";
const C_BEFORE: &str = "scope c;
const s := scope \"b\";
const o := scope \"b\";
const g := fn() -> b8 { return (1 + o.f()) < 9000; };
pub const v: u64 = h(1);
pub const w: u64 = s.h(2) + o.h(1);
pub const f := fn() -> u64 { return 3; };
pub const h := fn(value: u64) -> u64 requires ((if 3 == 0 { 0 } else { h(1) })) < 9 { return value + o.f(); };
";
const C_AFTER: &str = "scope c;
const s := scope \"b\";
const o := scope \"a\";
const g := fn() -> b8 { return (h(1) + 3) < 9000; };
pub const v: u64 = (if s.h(2) == 0 { 0 } else { s.v });
pub const w: u64 = o.h(1) + 3;
pub const f := fn() -> u64 { return s.h(2) + f(); };
pub const h := fn(value: u64) -> u64 requires ((if s.w == 0 { 0 } else { s.w })) < 9 { return value + h(1); };
";

/// A project of two roots over the same three files, its `c.nl` as an edit leaves it.
fn circle_platform() -> Platform {
    script_platform(&[("first.nl", FIRST), ("main.nl", MAIN), ("a.nl", A), ("b.nl", B), ("c.nl", C_AFTER)])
}

/// The files that another program publishes are asked in their place too: `main.nl` has the errors of its own check.
#[test]
fn r081_two_programs_that_share_files_each_have_the_errors_of_a_new_check() {
    let platform = circle_platform();
    let edited = || {
        let mut script = Script::new();
        for (name, text) in [("first.nl", FIRST), ("main.nl", MAIN), ("c.nl", C_BEFORE)] {
            script.open(&project_uri(name), 1, text);
        }
        script.edit(&project_uri("c.nl"), 2, C_BEFORE, C_AFTER);
        script
    };
    let transcript = deep_run(edited, &platform);
    for (root, name) in [("main.nl", "main.nl"), ("first.nl", "a.nl"), ("first.nl", "b.nl"), ("first.nl", "c.nl")] {
        let shown: Said = transcript.diagnostics(&project_uri(name)).iter().map(said).collect();
        assert_eq!(shown, checked(&platform, root, name), "{name}");
    }
}

/// How long a client waits for a message: a guard against a server that sends none, never a pace.
const LIVE_WAIT: Duration = Duration::from_secs(60);

/// A client of a server on several threads: it asks for the code actions of a file whenever that is published, as an
/// editor does.
struct LiveClient {
    connection: Connection,
    next_id: i32,
    shown: BTreeMap<String, Said>,
    times_published: BTreeMap<(String, i64), usize>,
}

impl LiveClient {
    fn send(&self, message: Message) {
        self.connection.sender.send(message).expect("the server reads while it runs");
    }

    fn notify(&self, method: &str, params: Value) {
        self.send(lsp_server::Notification { method: method.to_owned(), params }.into());
    }

    fn request(&mut self, method: &str, params: Value) -> i32 {
        self.next_id += 1;
        self.send(lsp_server::Request { id: self.next_id.into(), method: method.to_owned(), params }.into());
        self.next_id
    }

    fn change(&self, name: &str, version: i32, text: &str) {
        let document = json!({ "uri": project_uri(name), "version": version });
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": document, "contentChanges": [{ "text": text }] }),
        );
    }

    fn actions(&mut self, name: &str) -> i32 {
        let range = json!({ "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 5 } });
        let document = json!({ "uri": project_uri(name) });
        let params = json!({ "textDocument": document, "range": range, "context": { "diagnostics": [] } });
        self.request("textDocument/codeAction", params)
    }

    /// The next message, `None` where none comes within `wait`; a publish is kept.
    fn next(&mut self, wait: Duration) -> Option<Message> {
        let message = self.connection.receiver.recv_timeout(wait).ok()?;
        if let Message::Notification(sent) = &message
            && let Some(uri) = sent.params["uri"].as_str()
        {
            let errors = sent.params["diagnostics"].as_array().into_iter().flatten().map(said).collect();
            self.shown.insert(uri.to_owned(), errors);
            let version = sent.params["version"].as_i64().unwrap_or_default();
            *self.times_published.entry((uri.to_owned(), version)).or_default() += 1;
        }
        Some(message)
    }

    fn answer_wait(&mut self, id: i32) {
        loop {
            if let Message::Response(answer) = self.next(LIVE_WAIT).expect("the server answers")
                && answer.id == id.into()
            {
                return;
            }
        }
    }
}

/// Runs `client` beside a server of `threads` threads over `platform`, from `initialize` to `exit`.
fn live_session<Work>(platform: &Platform, threads: usize, work: Work)
where
    Work: FnOnce(&mut LiveClient) + Send + 'static,
{
    let (server, connection) = Connection::memory();
    let served = platform.clone();
    let settings = Settings {
        library_checkout: PathBuf::from(SESSION_LIBRARY_PATH),
        libraries: BTreeSet::new(),
        shader_compiler: SHADER_COMPILER,
        context: CrashContext {
            compiler_version: String::new(),
            command: vec!["lsp".to_owned()],
            seed: Seed(0),
            root: PathBuf::from("/project"),
        },
        version: String::new(),
    };
    let executor: Arc<dyn Executor> = Arc::new(ThreadExecutor::new(threads));
    ThreadExecutor::new(2).run(Box::new(move |spawner: &Spawner| {
        spawner.spawn(Box::new(move |_: &Spawner| {
            serve(server, &served, &executor, settings);
        }));
        let mut client =
            LiveClient { connection, next_id: 0, shown: BTreeMap::new(), times_published: BTreeMap::new() };
        let asked = client.request("initialize", json!({ "processId": null, "rootUri": null, "capabilities": {} }));
        client.answer_wait(asked);
        client.notify("initialized", json!({}));
        work(&mut client);
        let asked = client.request("shutdown", Value::Null);
        client.answer_wait(asked);
        client.notify("exit", Value::Null);
    }));
    crash_absent_assert(platform);
}

/// One settled check follows an edit, whatever a client asks for while it runs and after it. The file is published by the
/// first check and at most once more after each message that changes a document.
#[test]
fn r081_requests_do_not_begin_the_settled_check_again() {
    const PUBLISHES_MAX: usize = 2 * 4;
    const SILENCE: Duration = Duration::from_secs(3);
    let platform = circle_platform();
    let expected =
        ["main.nl", "a.nl", "b.nl", "c.nl"].map(|name| (project_uri(name), checked(&platform, "main.nl", name)));
    live_session(&platform, 4, move |client| {
        for (name, text) in [("main.nl", MAIN), ("b.nl", B), ("c.nl", C_BEFORE)] {
            let document = json!({ "uri": project_uri(name), "languageId": "nya", "version": 1, "text": text });
            client.notify("textDocument/didOpen", json!({ "textDocument": document }));
        }
        client.change("c.nl", 2, C_AFTER);
        let edited = (project_uri("c.nl"), 2);
        let is_settled = |client: &LiveClient| {
            let nothing = Said::new();
            let is_shown = |(uri, errors): &(String, Said)| client.shown.get(uri).unwrap_or(&nothing) == errors;
            client.times_published.contains_key(&edited) && expected.iter().all(is_shown)
        };
        let times =
            |client: &LiveClient| client.times_published.get(&(project_uri("b.nl"), 1)).copied().unwrap_or_default();
        // What a further check would publish comes within the silence.
        while let Some(message) = client.next(if is_settled(client) { SILENCE } else { LIVE_WAIT })
            && times(client) <= PUBLISHES_MAX
        {
            if let Message::Notification(sent) = message
                && sent.params["uri"] == project_uri("b.nl")
            {
                client.actions("b.nl");
            }
        }
        assert!(is_settled(client), "{:?}", client.shown);
        assert!(times(client) <= PUBLISHES_MAX, "the file is published {} times", times(client));
    });
}
