mod build_loop;
mod cache;
mod check;
mod check_ahead;
mod check_lowered;
mod checkout;
mod completion;
mod constant;
mod constant_order;
mod control_forms;
mod cycles;
mod database;
mod diagnostic;
mod editor;
mod exact;
mod expand;
mod exposition;
mod format;
mod importers;
mod instances;
mod interface;
mod interpret;
mod lang;
mod laws;
mod layout;
#[path = "../lines.rs"]
mod lines;
mod loader;
mod meta;
mod outline;
mod precedence;
#[path = "../process.rs"]
mod process;
mod project;
mod query;
mod refusals;
mod rename;
mod resolve;
mod schedule;
#[path = "../session.rs"]
mod session;
mod std_sources;
mod summary;
mod syntax;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};
use nya_native::meter::CountingAllocator;

#[global_allocator]
static ALLOCATOR: CountingAllocator<std::alloc::System> = CountingAllocator(std::alloc::System);

/// Where the parts that build on the real platform write their programs, one directory per case.
pub const CASE_ROOT: &str = "target/frontend_cases";
/// The one file a simulated check reads.
pub const SOURCE_PATH: &str = "/project/main.nl";

/// One command's result read from its JSON lines: the exit code, the program's standard output and the diagnostics.
pub struct Outcome {
    pub code: u8,
    pub stdout: String,
    pub diagnostics: Vec<serde_json::Value>,
}

impl Outcome {
    /// Each error diagnostic as its message and the line of its primary span.
    pub fn errors(&self) -> Vec<(String, u64)> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["severity"] == "error")
            .map(|diagnostic| {
                let spans = diagnostic["spans"].as_array().cloned().unwrap_or_default();
                let primary = spans.iter().find(|span| span["primary"] == true).or(spans.first());
                let line = primary.and_then(|span| span["line"].as_u64()).unwrap_or(0);
                (diagnostic["message"].as_str().unwrap_or_default().to_owned(), line)
            })
            .collect()
    }

    /// The primary lines of the error diagnostics, in the order they were written.
    pub fn error_lines(&self) -> Vec<u64> {
        self.errors().into_iter().map(|(_, line)| line).collect()
    }
}

/// Runs `nya <words>` in JSON form on `platform` with its console captured; `-format json` stands before any `--`.
pub fn nya(platform: &Platform, words: &[&str]) -> Outcome {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let split = words.iter().position(|word| *word == "--").unwrap_or(words.len());
    let mut arguments: Vec<String> = words[..split].iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format", "json"].map(str::to_owned));
    arguments.extend(words[split..].iter().map(|word| (*word).to_owned()));
    let code = cli::run(&arguments, &platform);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    let stdout = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    let diagnostics = events.into_iter().filter(|event| event["event"] == "diagnostic").collect();
    Outcome { code, stdout, diagnostics }
}

/// `nya check` over `source` as `/project/main.nl` on a simulated platform holding `std/`.
pub fn check_source(source: &[u8]) -> Outcome {
    let platform = check::platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), source).expect("the simulated file system writes");
    nya(&platform, &["check", SOURCE_PATH])
}

/// `nya run` over `source` as `CASE_ROOT/<case>/main.nl` on the real platform, `program_arguments` after `--`.
pub fn run_source(case: &str, source: &[u8], program_arguments: &[&str]) -> Outcome {
    let platform = Platform::real();
    let directory = case_write(&platform, case, &[("main.nl", source)]);
    let path = directory.join("main.nl");
    let mut words = vec!["run", word(&path), "--"];
    words.extend_from_slice(program_arguments);
    nya(&platform, &words)
}

/// Writes each file, a path relative to the case's directory and its bytes, under `CASE_ROOT/<case>` through
/// `platform`, and returns that directory.
pub fn case_write(platform: &Platform, case: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let directory = Path::new(CASE_ROOT).join(case);
    for (path, bytes) in files {
        platform.files.write(&directory.join(path), bytes).expect("the case's file writes");
    }
    directory
}

/// A build program that takes any build mode as its word, `nya build <directory> coverage`.
pub const ANY_MODE_BUILD: &[u8] = b"scope build;

const .{ build, cli } := scope \"std\";
const command_line := scope \"std/build/command_line\";

const Words := struct {
    #cli.Positional
    mode: build.Mode = .debug;
};

const main := fn(builder: *mut build.Builder) {
    build.settings(builder, .{ mode = .some(command_line.parse(builder, Words).mode) });
    build.add_executable(builder, .{ name = \"main\", root = \"src/main.nl\" });
    build.grant_all(builder);
};
";

/// A path as the UTF-8 word a command line takes.
pub fn word(path: &Path) -> &str {
    path.to_str().expect("a case path is UTF-8")
}

/// One language server message framed as LSP frames it over stdio, `Content-Length` then the JSON body.
pub fn lsp_frame(message: &serde_json::Value) -> Vec<u8> {
    let body = message.to_string();
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(body.as_bytes());
    frame
}

/// The JSON bodies of the frames a language server wrote, in order.
pub fn lsp_messages(mut output: &[u8]) -> Vec<serde_json::Value> {
    const HEADER: &[u8] = b"Content-Length: ";
    let mut messages = Vec::new();
    while !output.is_empty() {
        assert!(output.starts_with(HEADER), "a frame opens with its length: {}", String::from_utf8_lossy(output));
        let header_end = output.windows(4).position(|window| window == b"\r\n\r\n").expect("a frame's header ends");
        let length: usize = String::from_utf8_lossy(&output[HEADER.len()..header_end])
            .trim()
            .parse()
            .expect("a frame's length is a number");
        let body = &output[header_end + 4..header_end + 4 + length];
        messages.push(serde_json::from_slice(body).expect("a frame's body is JSON"));
        output = &output[header_end + 4 + length..];
    }
    messages
}
