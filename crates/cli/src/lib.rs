//! The `nya` command, COMPILER_SPEC, Source layout: `cli::process_run`, which `main.rs` calls, and `cli::run` over the
//! platform of `harness::sim`, which the tests and benches call. Every run parses its line, builds its executor, and
//! runs its command inside the crash funnel and a trace session; its output is one schema of events rendered in the
//! three forms of R-336.

mod bind_command;
pub mod commands;
mod fix_command;
mod format_command;
mod passed_tests;
pub mod queries;
mod test_command;

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use backend::c_import;
use backend::codegen_llvm::{self, CodegenError, CodegenOptions, Object, REPORT_OBJECT, modules_generate};
use backend::link::{self, ExecutableHeld, ExecutableLink, LinkError, executable_link_held, objects_write};
use backend::lower;

use frontend::check::{Entry, form_find};
use frontend::check_ahead;
use frontend::database::{
    self, Database, Declaration, DeclarationKind, DeclarationSyntax, FormsMet, Instance, SourceFile, SourceText,
    supported,
};
use frontend::diagnostic::{
    Code, Diagnostic, FileId, LineIndex, Position, Severity, SourceView, Span, diagnostic_render, span_json,
};
pub use frontend::diagnostic::{Event, Format, JSON_VERSION};
use frontend::expand::BodyLayout;
use frontend::format::{self, Refusal};
use frontend::interpret::{self, LargePermit};
use frontend::laws::{FrontendState, LawRead, labels_check};
use frontend::loader::{self, Layout, Library, Loaded};
use frontend::project::Projects;
use frontend::query::names_dump;
use frontend::syntax::SyntaxTree;
use fuzz::generate::Corpus;
use harness::crash::{self, Crash, CrashContext, NotSupported, PanicRecord};
use harness::invariant::{Broken, Invariants, Law, LawCheck, MEMORY_LAWS, Sample};
use harness::jobs::{
    self, BatchItems, Claims, Executor, SimulatedExecutor, THREAD_COUNT_MAX, ThreadExecutor, batch_run,
    batch_worker_count, item_count, lock, lock_for_a_moment,
};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::reserve::{self, ThreadStop};
use harness::sim::{ArgumentsNotUtf8, Console, Platform, ProcessCommand, ProcessStream, Seed, StreamEnd, StreamedRun};
use harness::trace::{self, FaultProbe, SessionOptions};
use lsp::language_server::{self, Frame, Settings};
use nya_native::SignalWatch;
use serde_json::{Map, Value, json};

use crate::commands::{Invocation, Parsed, Usage};
use crate::test_command::TestLine;

/// The exit codes of R-337.
pub const EXIT_SUCCESS: u8 = 0;
pub const EXIT_PROGRAM: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_ENVIRONMENT: u8 = 3;
pub const EXIT_INTERNAL: u8 = 4;

/// This crate's directory in the checkout it was built from, whose `lib/` and shipped archives are the toolchain's when
/// none stand beside the executable, PROJECT_SPEC, Week 4.
const CRATE_DIRECTORY: &str = env!("CARGO_MANIFEST_DIR");

const ISSUES_URL: &str = "https://github.com/lsck0/project-nya/issues";

/// The log level without `-compiler_log` or `NYA_COMPILER_LOG`.
pub const LOG_LEVEL_DEFAULT: Level = Level::Info;

/// The metadata of an executable, R-010, which `crates/nya` records of itself and gives to `process_run`. This library
/// holds none of its own: whatever links it would build again after every commit and every edit of a document.
pub struct BuildMetadata {
    pub commit: &'static str,
    pub dirty: bool,
    /// The build's time, RFC 3339 in UTC, from `SOURCE_DATE_EPOCH` or the commit's time.
    pub built: &'static str,
    /// Cargo's profile.
    pub mode: &'static str,
}

impl BuildMetadata {
    /// The metadata of `run`, called in process by a test or a bench: git's null object id, which names no commit,
    /// and the epoch.
    pub const UNSTAMPED: Self = Self {
        commit: "0000000000000000000000000000000000000000",
        dirty: true,
        built: "1970-01-01T00:00:00Z",
        mode: "unstamped",
    };

    /// `nya version`'s line, which the crash report names too.
    pub fn line(&self) -> String {
        format!("nya commit {} dirty {} built {} mode {}", self.commit, self.dirty, self.built, self.mode)
    }

    /// `nya version`'s event.
    pub fn event(&self) -> Event {
        let mut fields = Map::new();
        fields.insert("commit".to_owned(), self.commit.into());
        fields.insert("dirty".to_owned(), self.dirty.into());
        fields.insert("built".to_owned(), self.built.into());
        fields.insert("mode".to_owned(), self.mode.into());
        Event::new("version", fields, &self.line())
    }
}

/// The `nya` process, which `crates/nya` runs with its metadata: reads the command line through `Environment` and runs
/// it, while a signal that stops the compiler, in LLVM or anywhere else, ends the process with its report and exit 4,
/// COMPILER_SPEC, The crash funnel. A line `run` cannot take still ends in its one summary.
pub fn process_run(platform: &Platform, build_metadata: &'static BuildMetadata) -> u8 {
    crash::hook_install();
    let started_ns = platform.clock.now_ns();
    let arguments = match platform.environment.arguments() {
        Ok(arguments) => arguments,
        Err(error) => {
            let not_utf8 = error.get_ref().and_then(|error| error.downcast_ref::<ArgumentsNotUtf8>());
            let lossy = not_utf8.map_or(&[][..], |error| &error.lossy);
            return line_refuse(lossy, platform, started_ns, &format!("nya: {error}"), EXIT_USAGE);
        }
    };
    let counts = Counts::default();
    let watch = match signal_watch(&arguments, platform, build_metadata, started_ns, &counts) {
        Ok(watch) => watch,
        Err(error) => {
            let message = format!("nya: the crash handler cannot be installed: {error}");
            return line_refuse(&arguments, platform, started_ns, &message, EXIT_ENVIRONMENT);
        }
    };
    let mut program = None;
    let exit_code = line_run(&arguments, platform, build_metadata, started_ns, counts, &mut program);
    // The process ends here, and the system takes the memory of a whole program back faster than its drop would.
    std::mem::forget(program);
    drop(watch);
    exit_code
}

/// Ends a line before it runs with `message` on standard error, its summary and `exit_code`.
fn line_refuse(arguments: &[String], platform: &Platform, started_ns: u64, message: &str, exit_code: u8) -> u8 {
    let output = Output::new(format_requested(arguments), platform, Counts::default());
    output.error(message);
    line_end(arguments, platform, started_ns, &output, exit_code)
}

/// Installs the signal handler and starts the thread that reports what it catches, beside what the line counted.
fn signal_watch(
    arguments: &[String],
    platform: &Platform,
    build_metadata: &'static BuildMetadata,
    started_ns: u64,
    counts: &Counts,
) -> io::Result<SignalWatch> {
    let watch = SignalWatch::install()?;
    let (arguments, platform, counts) = (arguments.to_vec(), platform.clone(), counts.clone());
    jobs::detached_thread_start("nya-signals", move || {
        if let Some(stop) = nya_native::signal_wait() {
            // The thread the signal stopped may have been refused memory, and this one after it.
            let _reserve = reserve::report_begin();
            let end = || signal_end(stop, &arguments, &platform, build_metadata, started_ns, counts);
            // A panic would leave nobody to end the process.
            nya_native::process_exit(catch_unwind(AssertUnwindSafe(end)).unwrap_or(EXIT_INTERNAL));
        }
    })?;
    Ok(watch)
}

/// Ends the line whose thread a signal stopped as an internal error, Failure modes 9: the report, the replay line, the
/// summary and exit 4. The stopped thread never runs on, so nothing else ends the line.
fn signal_end(
    stop: ThreadStop,
    arguments: &[String],
    platform: &Platform,
    build_metadata: &BuildMetadata,
    started_ns: u64,
    counts: Counts,
) -> u8 {
    let parsed = commands::parse(arguments, platform.environment.as_ref());
    let output = Output::new(format_of(&parsed, arguments), platform, counts);
    let seed_given = match &parsed {
        Ok(Parsed::Run(invocation)) => invocation.number("compiler_seed").map(Seed),
        Ok(Parsed::Help(_)) | Err(_) => None,
    };
    let seed = seed_given.unwrap_or(platform.seed);
    // A signal outside the crash funnel's `catch` has no project yet: its report goes under the current directory.
    let root = platform.environment.current_directory().unwrap_or_default();
    let outside = CrashContext { compiler_version: build_metadata.line(), command: arguments.to_vec(), seed, root };
    let (message, report) = crash::signal_report(stop, outside, platform);
    let name = command_name(arguments).map_or("nya".to_owned(), |name| format!("nya {name}"));
    output.internal_error(&name, &message, &report, &replay_line(arguments, seed_given.is_none().then_some(seed)));
    line_end(arguments, platform, started_ns, &output, EXIT_INTERNAL)
}

/// Runs one command line, without the program name, and returns its exit code, R-337. Whatever the line, a usage error
/// and `-help` among them, the last event is its one summary, R-336.
pub fn run(arguments: &[String], platform: &Platform) -> u8 {
    crash::hook_install();
    let started_ns = platform.clock.now_ns();
    line_run(arguments, platform, &BuildMetadata::UNSTAMPED, started_ns, Counts::default(), &mut None)
}

/// Runs one command line that began at `started_ns`, adding what it counts to `counts`. The program that `check`,
/// `build` or `run` loaded is left in `program`, for the caller to drop or, where the process ends, to leave.
fn line_run(
    arguments: &[String],
    platform: &Platform,
    build_metadata: &'static BuildMetadata,
    started_ns: u64,
    counts: Counts,
    program: &mut Option<Loaded>,
) -> u8 {
    let _owner = owner_enter(Owner::Driver);
    let parsed = commands::parse(arguments, platform.environment.as_ref());
    let output = Output::new(format_of(&parsed, arguments), platform, counts);
    let exit_code = match parsed {
        Ok(Parsed::Run(invocation)) => {
            invocation_run(&invocation, arguments, platform, build_metadata, &output, program)
        }
        Ok(Parsed::Help(text)) => {
            output.event(&help_event(text));
            EXIT_SUCCESS
        }
        Err(Usage(message)) => {
            output.error(&message);
            EXIT_USAGE
        }
    };
    line_end(arguments, platform, started_ns, &output, exit_code)
}

/// The command a line names, `None` for none or one the table lacks.
fn command_name(arguments: &[String]) -> Option<&'static str> {
    arguments.first().and_then(|name| commands::command_find(name)).map(|command| command.name)
}

/// Writes the line's one summary and returns the process's exit code. The protocol owns `nya lsp`'s output, so its
/// summary is written only where the line asks for a form, after the last frame, R-336.
fn line_end(arguments: &[String], platform: &Platform, started_ns: u64, output: &Output<'_>, mut exit_code: u8) -> u8 {
    let time_ms = platform.clock.now_ns().saturating_sub(started_ns) / 1_000_000;
    // Asked before the summary, whose exit code is the process's, and again after it, for the summary's own write.
    let lost_before = output_lost(output, &mut exit_code);
    let parsed = commands::parse(arguments, platform.environment.as_ref());
    if !matches!(parsed, Ok(Parsed::Run(line)) if line.command.name == "lsp" && line.text("format").is_none()) {
        output.event(&summary_event(command_name(arguments), exit_code, &output.counts.all(), time_ms));
    }
    if !lost_before {
        output_lost(output, &mut exit_code);
    }
    exit_code
}

/// Whether a write to standard output failed so far, said on standard error: a command that lost its output never exits
/// 0, R-337.
fn output_lost(output: &Output<'_>, exit_code: &mut u8) -> bool {
    let Some(error) = output.console.output_error() else { return false };
    output.error(&format!("nya: the output was not written: {error}"));
    if *exit_code == EXIT_SUCCESS {
        *exit_code = EXIT_ENVIRONMENT;
    }
    true
}

/// `nya lsp`'s server, R-005, over `connection` on `platform`, returning its exit code, R-337, once the client sends
/// `exit`: `nya lsp` serves stdio's connection, the tests `lsp_server::Connection::memory()`'s, in process,
/// COMPILER_SPEC, LSP and the tool surface. On a simulated platform it schedules its jobs on the `SimulatedExecutor` of
/// the platform's seed, as `run` does, so a seeded session replays.
pub fn language_server(connection: lsp_server::Connection, platform: &Platform) -> u8 {
    let executor: io::Result<Arc<dyn Executor>> = if platform.simulated {
        Ok(Arc::new(SimulatedExecutor::new(platform.seed)))
    } else {
        ThreadExecutor::try_new_most(platform.environment.thread_count().max(SERVER_THREADS_MIN), SERVER_THREADS_MIN)
            .map(|executor| -> Arc<dyn Executor> { Arc::new(executor) })
    };
    match executor {
        Ok(executor) => {
            language_server_serve(connection, platform, &BuildMetadata::UNSTAMPED, &executor, platform.seed)
        }
        Err(error) => {
            let message = format!("nya lsp: the executor's worker threads cannot start: {error}\n");
            platform.console.error_write(message.as_bytes());
            EXIT_ENVIRONMENT
        }
    }
}

/// The threads a server needs at least: one handles the messages, another runs the jobs an edit cancels.
const SERVER_THREADS_MIN: usize = 2;
/// The threads of `nya lsp`'s transport, each blocked on its end: the reader, the writer and the server's loop.
const TRANSPORT_THREADS: usize = 3;

fn language_server_serve(
    connection: lsp_server::Connection,
    platform: &Platform,
    build_metadata: &BuildMetadata,
    executor: &Arc<dyn Executor>,
    seed: Seed,
) -> u8 {
    crash::hook_install();
    threads_refused_log(executor.as_ref());
    let root = platform.environment.current_directory().unwrap_or_default();
    let context = CrashContext { compiler_version: build_metadata.line(), command: vec!["lsp".to_owned()], seed, root };
    let settings = Settings {
        library_checkout: library_checkout(),
        libraries: libraries_shipped(platform, codegen_llvm::Target::host()),
        shader_compiler: lower::spirv_compile,
        context,
        version: build_metadata.commit.to_owned(),
    };
    crash::server_run(|| language_server::serve(connection, platform, executor, settings))
}

/// Standard input as `lsp_server` reads its frames.
struct ConsoleInput(Arc<dyn Console>);

impl io::Read for ConsoleInput {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.input_read(buffer)
    }
}

/// Reads the client's frames until `exit`, the input's end or a header after which no frame can be found, which ends
/// the session as the end does; a content that is no message is answered here.
fn frames_read(console: &Arc<dyn Console>, mut send: impl FnMut(lsp_server::Message) -> bool) {
    let mut input = io::BufReader::new(ConsoleInput(console.clone()));
    loop {
        match language_server::frame_read(&mut input) {
            Ok(Frame::Message(message)) => {
                let exit = matches!(&message, lsp_server::Message::Notification(sent) if sent.method == "exit");
                if !send(message) || exit {
                    return;
                }
            }
            Ok(Frame::Refused { answer, closes }) => {
                harness::log!(Level::Warn, "cli.content_refused", text = &String::from_utf8_lossy(&answer));
                console.output_write(&answer);
                if closes.is_some_and(|message| !send(message)) {
                    return;
                }
            }
            Ok(Frame::End) => return,
            Err(error) => {
                harness::log!(Level::Error, "cli.frame_refused", text = &error.to_string());
                console.error_write(format!("nya lsp: the input holds no message: {error}\n").as_bytes());
                return;
            }
        }
    }
}

fn frame_write(console: &Arc<dyn Console>, message: &lsp_server::Message) {
    let mut frame = Vec::new();
    match message.write(&mut frame) {
        Ok(()) => console.output_write(&frame),
        Err(error) => harness::log!(Level::Error, "cli.frame_unwritten", text = &error.to_string()),
    }
}

/// `nya lsp`: serves the frames of standard input and output. On an executor of one thread, a seeded run's, it reads
/// the whole input first and writes every answer last, so the session replays; else the reader and the writer have a
/// thread each beside the server's.
fn language_server_command(
    invocation: &Invocation,
    platform: &Platform,
    build_metadata: &'static BuildMetadata,
) -> io::Result<u8> {
    let seed_given = invocation.number("compiler_seed").map(Seed);
    let seed = seed_given.unwrap_or(platform.seed);
    let (server, client) = lsp_server::Connection::memory();
    let lsp_server::Connection { sender, receiver } = client;
    let console = platform.console.clone();
    if platform.simulated || seed_given.is_some() {
        let executor: Arc<dyn Executor> = Arc::new(SimulatedExecutor::new(seed));
        frames_read(&console, |message| sender.send(message).is_ok());
        drop(sender);
        let code = language_server_serve(server, platform, build_metadata, &executor, seed);
        receiver.iter().for_each(|message| frame_write(&console, &message));
        return Ok(code);
    }
    let threads = threads_wanted(invocation, platform);
    let executor: Arc<dyn Executor> =
        Arc::new(ThreadExecutor::try_new_most(threads.max(SERVER_THREADS_MIN), SERVER_THREADS_MIN)?);
    let transport = ThreadExecutor::try_new(TRANSPORT_THREADS)?;
    let code = Arc::new(AtomicU8::new(EXIT_INTERNAL));
    let ended = code.clone();
    let server_platform = platform.clone();
    transport.run(Box::new(move |spawner| {
        let output = console.clone();
        spawner.spawn(Box::new(move |_| {
            frames_read(&console, |message| sender.send(message).is_ok());
        }));
        spawner.spawn(Box::new(move |_| receiver.iter().for_each(|message| frame_write(&output, &message))));
        reserve::server_reserve_make();
        ended
            .store(language_server_serve(server, &server_platform, build_metadata, &executor, seed), Ordering::Release);
    }));
    Ok(code.load(Ordering::Acquire))
}

/// One `nya lsp` server's state over the project `platform` holds, stepped one message at a time on the calling
/// thread, so `benches/inputs.rs`'s `language_server_edit` counts an edit and never the cold open before it, R-312.
pub struct LanguageServer {
    pub platform: Platform,
}

impl LanguageServer {
    pub fn new(platform: &Platform) -> Self {
        Self { platform: platform.clone() }
    }

    /// Handles `message` to its end, the checks and the loop it starts included, and returns every message the
    /// server sends for it, in order: its response, if it is a request, and each `publishDiagnostics` it caused.
    pub fn handle(&mut self, _message: lsp_server::Message) -> Vec<lsp_server::Message> {
        harness::not_supported("P5")
    }
}

/// `nya mcp`'s server, R-340, R-351: MCP's JSON-RPC messages read from `input`, one per line, until it ends, each
/// answer written as one line to `platform`'s console, returning its exit code, R-337. `nya mcp` serves stdin, the
/// tests an in-memory reader, in process.
pub fn mcp_serve(_input: &mut dyn std::io::BufRead, _platform: &Platform) -> u8 {
    harness::not_supported("P5")
}

/// Runs a command line that builds, as `run` does, and returns its exit code with every LLVM module after its passes,
/// in the order written, so a test compares the code two forms of one loop compile to, R-194, R-217.
pub fn run_keeping_optimized_modules(_arguments: &[String], _platform: &Platform) -> (u8, Vec<OptimizedModule>) {
    harness::not_supported("P6")
}

/// One LLVM module of a build as LLVM's passes left it, the code written to its object.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OptimizedModule {
    pub name: String,
    /// The optimization level the build's mode ran the module's passes at: 0, 1 or 2.
    pub level: u8,
    /// The module's LLVM IR, printed after its last pass.
    pub text: String,
}

/// What a line counted so far, for its summary. It is kept beside the command and not returned by it, so a command that
/// stops before its end, at a panic, at a phase not supported or, on another thread, at a signal, loses none.
#[derive(Clone, Default)]
struct Counts(Arc<Mutex<Counted>>);

/// The counts of a line by name in the order first counted and, for a command that answers from a database, whether
/// that was a server's, `attached`, or its own, `cold`, R-351.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Counted {
    pub counts: Vec<(&'static str, u64)>,
    pub database: Option<&'static str>,
}

impl Counts {
    fn lock(&self) -> MutexGuard<'_, Counted> {
        lock(&self.0)
    }

    /// Adds `count` to `name`'s, 0 to name what a command counts before it finds any.
    fn add(&self, name: &'static str, count: u64) {
        let mut counted = self.lock();
        match counted.counts.iter_mut().find(|(known, _)| *known == name) {
            Some((_, total)) => *total += count,
            None => counted.counts.push((name, count)),
        }
    }

    /// Names the counts of a command in its summary's order.
    fn name(&self, names: &[&'static str]) {
        for name in names {
            self.add(name, 0);
        }
    }

    fn of(&self, name: &str) -> u64 {
        self.lock().counts.iter().find(|(known, _)| *known == name).map_or(0, |(_, count)| *count)
    }

    fn database_set(&self, database: &'static str) {
        self.lock().database = Some(database);
    }

    /// Every count; none where a thread that a signal stopped holds them.
    fn all(&self) -> Counted {
        lock_for_a_moment(&self.0).map(|counted| counted.clone()).unwrap_or_default()
    }
}

/// The checkout's directory `name`, `crates/cli/../../<name>` without the `..`, which diagnostics would show.
fn checkout_directory(name: &str) -> PathBuf {
    Path::new(CRATE_DIRECTORY).ancestors().nth(2).unwrap_or(Path::new("/")).join(name)
}

/// The toolchain's `lib/`: beside the executable, or else the checkout's.
fn library(platform: &Platform) -> Library {
    Library::listed(platform.files.as_ref(), library_directory(platform))
}

/// The toolchain's `lib/`, its folders not listed.
fn library_directory(platform: &Platform) -> PathBuf {
    loader::library_directory(platform, &library_checkout())
}

/// The checkout's `lib/`.
fn library_checkout() -> PathBuf {
    checkout_directory(loader::LIBRARY_DIRECTORY)
}

/// Where the archives of the shipped C libraries lie, R-404, found as `lib/` is: a checkout's executable stands in
/// `target/<profile>/`, so what `cargo xtask archives` writes to `target/archives/` is beside it.
fn archives_directory(platform: &Platform) -> PathBuf {
    let checkout = checkout_directory("target/archives");
    loader::toolchain_directory(platform, link::ARCHIVES_VARIABLE, link::ARCHIVES_DIRECTORY, None, &checkout)
}

/// The C libraries the toolchain ships for `target`, R-403, none for a host R-012 has no row for.
fn libraries_shipped(platform: &Platform, target: Option<&codegen_llvm::Target>) -> BTreeSet<String> {
    let Some(target) = target else { return BTreeSet::new() };
    link::libraries_shipped(platform, target, &archives_directory(platform))
}

/// Builds the executor and runs the command inside a trace session and the crash funnel, then writes the trace.
fn invocation_run(
    invocation: &Invocation,
    arguments: &[String],
    platform: &Platform,
    build_metadata: &'static BuildMetadata,
    output: &Output<'_>,
    program: &mut Option<Loaded>,
) -> u8 {
    let name = invocation.command.name;
    let seed_given = invocation.number("compiler_seed").map(Seed);
    if let Some(seed) = seed_given {
        platform.faults.reseed(seed);
    }
    let seed = seed_given.unwrap_or(platform.seed);
    let executor = match executor_build(invocation, platform, seed) {
        Ok(executor) => executor,
        Err(error) => {
            output.error(&format!("nya {name}: the executor's worker threads cannot start: {error}"));
            return EXIT_ENVIRONMENT;
        }
    };
    let current = match platform.environment.current_directory() {
        Ok(current) => current,
        Err(error) => {
            output.error(&format!("nya {name}: the current directory cannot be read: {error}"));
            return EXIT_ENVIRONMENT;
        }
    };
    let target = target_find(invocation, platform, &current);
    let own_program = build_program_directory(invocation, &target, &current)
        .is_some_and(|directory| platform.files.exists(&directory.join(BUILD_PROGRAM)));
    if !own_program && let Err(usage) = invocation.words_check() {
        output.error(&usage.0);
        return EXIT_USAGE;
    }
    let root = match &target {
        Target::File { project, .. } => project.clone(),
        _ => current,
    };
    let context = CrashContext { compiler_version: build_metadata.line(), command: arguments.to_vec(), seed, root };
    let session = trace::session_begin(SessionOptions {
        clock: platform.clock.clone(),
        fault_probe: invocation.text("compiler_fault").map(|probe| FaultProbe::Panic(probe.to_owned())),
        log_level: invocation.log_level().unwrap_or(LOG_LEVEL_DEFAULT),
    });
    threads_refused_log(executor.as_ref());
    let result = crash::catch(
        &context,
        platform,
        AssertUnwindSafe(|| {
            command_run(invocation, &target, platform, build_metadata, executor.as_ref(), output, program)
        }),
    );
    let traced = invocation.text("compiler_trace").map(|path| (path, session.end()));
    let mut exit_code = match result {
        Ok(exit_code) => exit_code,
        Err(Crash::NotSupported(phase)) => {
            output.error(&format!("nya {name}: not supported yet: {phase}"));
            EXIT_USAGE
        }
        Err(Crash::Internal { message, report } | Crash::OutOfMemory { message, report }) => {
            let replay = replay_line(arguments, seed_given.is_none().then_some(seed));
            output.internal_error(&format!("nya {name}"), &message, &report, &replay);
            EXIT_INTERNAL
        }
    };
    if let Some((path, trace)) = &traced
        && trace.events_lost > 0
    {
        output.error(&format!("nya {name}: {}", trace_lost_message(path, trace.events_lost)));
    }
    if let Some((path, trace)) = traced
        && let Err(error) =
            platform.files.write(Path::new(path), trace.chrome_json(&context.compiler_version, seed).as_bytes())
    {
        output.error(&format!("nya {name}: the trace {path} was not written: {error}"));
        if exit_code == EXIT_SUCCESS {
            exit_code = EXIT_ENVIRONMENT;
        }
    }
    exit_code
}

/// What a trace that a full ring left incomplete says of it.
fn trace_lost_message(path: &str, events_lost: u64) -> String {
    format!(
        "the trace {path} lacks its {events_lost} oldest events: a thread keeps its last {}, and each counter is whole",
        trace::RING_CAPACITY
    )
}

/// The `SimulatedExecutor` from `-compiler_seed`, else from the platform's seed on a simulated platform, else a
/// `ThreadExecutor` of `-compiler_threads` workers, by default the environment's thread count up to
/// `THREAD_COUNT_MAX`.
fn executor_build(invocation: &Invocation, platform: &Platform, seed: Seed) -> io::Result<Box<dyn Executor>> {
    if invocation.number("compiler_seed").is_some() || platform.simulated {
        return Ok(Box::new(SimulatedExecutor::with_clock(seed, platform.clock.clone())));
    }
    Ok(Box::new(ThreadExecutor::try_new_most(threads_wanted(invocation, platform), 1)?))
}

/// The threads a line asks for: `-compiler_threads`, by default the environment's thread count up to
/// `THREAD_COUNT_MAX`.
fn threads_wanted(invocation: &Invocation, platform: &Platform) -> usize {
    match invocation.number("compiler_threads") {
        Some(threads) => usize::try_from(threads).unwrap_or(usize::MAX),
        None => threads_of_host(platform),
    }
}

fn threads_of_host(platform: &Platform) -> usize {
    platform.environment.thread_count().min(THREAD_COUNT_MAX)
}

/// The threads the command line of this process asks for, the host's count where it is no line to run.
pub fn process_threads_wanted(platform: &Platform) -> usize {
    let arguments = platform.environment.arguments().unwrap_or_default();
    match commands::parse(&arguments, platform.environment.as_ref()) {
        Ok(Parsed::Run(invocation)) => threads_wanted(&invocation, platform),
        Ok(Parsed::Help(_)) | Err(_) => threads_of_host(platform),
    }
}

/// Records in the trace that the run has fewer threads than it asked for, and how many are missing.
fn threads_refused_log(executor: &dyn Executor) {
    if executor.threads_refused() > 0 {
        let threads = [executor.threads_refused(), executor.thread_count()].map(|count| count as u64);
        harness::log!(Level::Warn, "executor.threads_refused", threads[0], threads[1]);
    }
}

/// The failing line as a shell command that reruns it: each word that is not plain quoted, then `-compiler_seed`
/// when the line gave none, Failure modes 9.
fn replay_line(arguments: &[String], seed_missing: Option<Seed>) -> String {
    let mut words: Vec<String> = arguments.iter().map(|word| shell_quote(word)).collect();
    if let Some(seed) = seed_missing {
        words.push(format!("-compiler_seed {}", seed.0));
    }
    words.join(" ")
}

/// A word as a POSIX shell reads it back: plain words as they are, any other in single quotes.
fn shell_quote(word: &str) -> String {
    let plain = |character: char| character.is_ascii_alphanumeric() || "_-+=./:,@%".contains(character);
    if !word.is_empty() && word.chars().all(plain) {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// The stages whose data each landed command can dump, R-378.
fn dump_stages(command: &str) -> &'static [&'static str] {
    match command {
        "check" | "test" => &[
            "tokens",
            "syntax",
            "format",
            "load",
            "fold",
            "expand",
            "expansions",
            "check",
            "names",
            "interpret",
            "codegen",
            "language_server",
        ],
        "build" | "run" => &[
            "tokens",
            "syntax",
            "format",
            "load",
            "fold",
            "expand",
            "expansions",
            "check",
            "names",
            "interpret",
            "codegen",
            "llvm",
            "llvm_passes",
            "language_server",
        ],
        "format" => &["tokens", "syntax", "format"],
        "bind" => &["bind"],
        _ => &[],
    }
}

/// The file of a project's build program, R-440.
const BUILD_PROGRAM: &str = "build.nl";

/// What a run's first positional, or `nya query`'s `-at`, names, found once for both the crash context's
/// root and the command.
enum Target {
    Nothing,
    Missing,
    Directory,
    /// A single file: the directory its imports resolve from, R-442, and its own path, both absolute.
    File {
        project: PathBuf,
        root: PathBuf,
        /// The file as the command line wrote it.
        written: PathBuf,
    },
}

impl Target {
    /// The path a trap names a loaded file by, R-121: the command line's for the root file, so a file under its
    /// directory starts as it does, and so does one of its project where the command line wrote the way from there.
    /// Any other file is named by its own.
    fn path_shown(&self, path: &Path) -> String {
        let shown = match self {
            Target::File { project, root, written } => {
                let directories = root.parent().into_iter().chain([project.as_path()]);
                let mut shown = directories.filter_map(|directory| {
                    let below = path.strip_prefix(directory).ok()?;
                    Some(directory_as_written(directory, root, written)?.join(below))
                });
                shown.next()
            }
            _ => None,
        };
        shown.as_deref().unwrap_or(path).to_string_lossy().into_owned()
    }
}

/// `directory` as the command line, which wrote `root` as `written`, would write it; `None` where it did not write the
/// way from there.
fn directory_as_written<'written>(directory: &Path, root: &Path, written: &'written Path) -> Option<&'written Path> {
    let root_below = root.strip_prefix(directory).ok()?;
    if !written.ends_with(root_below) {
        return None;
    }
    written.ancestors().nth(root_below.components().count())
}

fn target_find(invocation: &Invocation, platform: &Platform, current: &Path) -> Target {
    let path = match invocation.command.name {
        "query" => queries::file_asked(invocation),
        _ => invocation.positionals.first().map(Path::new),
    };
    match path {
        None => Target::Nothing,
        Some(path) if !platform.files.exists(path) => Target::Missing,
        Some(path) if platform.files.read_dir(path).is_ok() => Target::Directory,
        Some(path) => {
            let library = library_directory(platform);
            let place = Projects::new(platform.files.as_ref(), &library).file_place(path, current);
            Target::File { project: place.directory, root: place.file, written: path.to_path_buf() }
        }
    }
}

/// The directory whose own build program, if it holds one, reads the line in place of the default one, R-440: the
/// current one without a path, `None` for a file or a path that is missing.
fn build_program_directory<'path>(
    invocation: &'path Invocation,
    target: &Target,
    current: &'path Path,
) -> Option<&'path Path> {
    match target {
        Target::Nothing => Some(current),
        Target::Directory => Some(invocation.positionals.first().map_or(current, Path::new)),
        Target::Missing | Target::File { .. } => None,
    }
}

fn command_run(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    build_metadata: &'static BuildMetadata,
    executor: &dyn Executor,
    output: &Output<'_>,
    program: &mut Option<Loaded>,
) -> u8 {
    let name = invocation.command.name;
    harness::log!(Level::Info, "cli.command", text = name);
    if let Some(phase) = invocation.phase_needed() {
        harness::not_supported(phase);
    }
    // The words of a directory are its build program's to read, which comes at P5 with every directory.
    let is_file = matches!(target, Target::File { .. });
    if is_file && let Some(phase) = invocation.word_phase_needed() {
        harness::not_supported(phase);
    }
    if let Some(stage) = invocation.text("compiler_dump")
        && !dump_stages(name).contains(&stage)
    {
        let known = match dump_stages(name) {
            [] => "none".to_owned(),
            stages => stages.join(", "),
        };
        output.error(&format!("nya {name}: runs no stage `{stage}` to dump, it dumps {known}"));
        return EXIT_USAGE;
    }
    match name {
        "check" | "build" | "run" => {
            let command = if name == "check" { check } else { build };
            let (exit_code, loaded) = command(invocation, target, platform, executor, output);
            *program = loaded.map(|(loaded, _)| loaded);
            exit_code
        }
        "test" => test_command::test(TestLine { invocation, target, platform, executor, output }),
        "format" => format_command::format(invocation, platform, executor, output),
        "bind" => bind_command::bind(invocation, platform, executor, output),
        "fix" => fix_command::fix(invocation, target, platform, executor, output),
        "query" => queries::query(invocation, target, platform, executor, output),
        "lsp" => match language_server_command(invocation, platform, build_metadata) {
            Ok(code) => code,
            Err(error) => {
                output.error(&format!("nya lsp: the server's threads cannot start: {error}"));
                EXIT_ENVIRONMENT
            }
        },
        "version" => {
            let _span = harness::probe!("version");
            output.event(&build_metadata.event());
            EXIT_SUCCESS
        }
        "develop" => develop(invocation, platform, output),
        _ => panic!("nya {name} has landed in the command table and has no body in `command_run`"),
    }
}

/// `nya check <file>`: loads the file and every file its imports reach, checks every declaration, then reports each
/// file's diagnostics in path order, its own, its imports' and the checker's, R-380, and lowers every function of a
/// program that checked. For `build` and `run` a root without its entry is an error too. A program without an error
/// that holds a value a later phase brings is refused last. `-compiler_dump format` also lays each file out as `nya
/// format` would, writing nothing; `expand` and `expansions` dump the core forms and the tokens the templates gave;
/// `check` dumps each declaration's signature, `interpret` each function's bytecode and `codegen` each lowered
/// function's instructions. The load and the root file are returned beside the exit code.
fn check(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> (u8, Option<(Loaded, PathBuf)>) {
    let _span = harness::probe!("check");
    let name = invocation.command.name;
    let (project, root) = match target {
        Target::Nothing | Target::Directory => harness::not_supported("P5"),
        Target::Missing => {
            let path_text = invocation.positionals.first().map_or("", String::as_str);
            output.path_missing(name, path_text, platform);
            return (EXIT_USAGE, None);
        }
        Target::File { project, root, .. } => (project.clone(), root),
    };
    output.counts.name(&["errors", "warnings"]);
    let row = target_row(invocation);
    let library = library(platform);
    let library = match row {
        Some(row) => library.for_target(row),
        None => library,
    };
    let layout = Layout { library, project };
    let mut loaded = loader::load(platform, executor, layout, root, lower::spirv_compile);
    loaded.database.code_hasher_install(lower::function_hash);
    loaded.database.libraries_install(libraries_shipped(platform, row));
    match invocation.text("compiler_dump") {
        Some(stage @ ("tokens" | "syntax" | "format")) => trees_dump(&loaded, stage, output),
        Some("load") => load_dump(&loaded, output),
        Some("fold") => fold_dump(&loaded, output),
        Some("expand") => expand_dump(&loaded, output),
        Some("expansions") => expansions_dump(&loaded, root, output),
        Some("language_server") => {
            for (fields, line) in language_server::symbols_dump(&loaded) {
                output.event(&dump_event("language_server", fields, &line));
            }
        }
        _ => {}
    }
    // A dump asks for more of `std/` than the program reads, and only a mistake in what it reads is its own.
    loaded.database.names_round_begin();
    let form_refuse = |loaded: Loaded, form: NotSupported| {
        output.error(&format!("nya {name}: {}", form_refused_message(&loaded.database, form)));
        (EXIT_USAGE, Some((loaded, root.clone())))
    };
    let ProgramChecked { mut exit_code, form, declarations } = program_check(&mut loaded, executor, output);
    // A form of a later phase is refused only once no file has an error, R-142, but before `N0021` and `N0026`: the
    // entry and the lowering are asked of a program that checked whole.
    if let Some(form) = form.filter(|_| exit_code == EXIT_SUCCESS) {
        return form_refuse(loaded, form);
    }
    loaded.database.check_count(declarations);
    harness::log!(Level::Debug, "check.program", declarations, output.counts.of("errors"));
    let mut waits_for = None;
    if exit_code == EXIT_SUCCESS {
        let lowered = match crash::not_supported_catch(|| loaded.database.functions_lower(executor)) {
            Ok(lowered) => lowered,
            Err(form) => return form_refuse(loaded, form),
        };
        waits_for = lowered.waits_for;
        let instances = loaded.database.program_instances();
        let state =
            FrontendState { database: &loaded.database, files: &[], trees_before: 0, instances: &instances.reached };
        platform.invariants.laws_check("check.lowered", &state, FrontendState::LAWS);
        platform.invariants.laws_check("check.lowered", &platform.memory.account(), MEMORY_LAWS);
        if lowered.has_code_errors() {
            let read = |file| loaded.database.file_code_diagnostics(file, &lowered);
            exit_code = program_report(&loaded, read, output);
        }
    }
    if exit_code == EXIT_SUCCESS
        && let Some(row) = row
    {
        exit_code = c_imports_check(&loaded.database, row, output);
    }
    if exit_code == EXIT_SUCCESS && name != "check" {
        let file = loaded.database.file(root).expect("the root file that checked is loaded");
        if let Some(unset) = loaded.database.root_unset_diagnostic(file) {
            root_report(&loaded, root, &unset, output);
            exit_code = EXIT_PROGRAM;
        }
    }
    if exit_code == EXIT_SUCCESS && matches!(name, "build" | "run") {
        let file = loaded.database.file(root).expect("the root file that checked is loaded");
        match loaded.database.entry_find(file) {
            Entry::Starts(_) => {}
            Entry::WaitsFor(phase, main) => {
                output.error(&format!("nya {name}: {}", main_refused_message(&loaded.database, phase, main)));
                exit_code = EXIT_USAGE;
            }
            Entry::Missing(missing, _) => {
                root_report(&loaded, root, &missing, output);
                exit_code = EXIT_PROGRAM;
            }
        }
    }
    let dump = invocation.text("compiler_dump");
    match dump {
        Some("check") => check_dump(&loaded, output),
        Some("interpret") if exit_code == EXIT_SUCCESS => interpret_dump(&loaded, output),
        Some(stage @ "names") => {
            for (fields, line) in names_dump(&loaded) {
                output.event(&dump_event(stage, fields, &line));
            }
        }
        _ => {}
    }
    if exit_code == EXIT_SUCCESS {
        if let Some(phase) = waits_for {
            return form_refuse(loaded, NotSupported(phase));
        }
        if dump == Some("codegen") {
            // `nya check` has no executable and `nya test` one that is no build's, so they show every function, and a
            // build what its executable holds, R-014.
            let path_shown = |path: &Path| target.path_shown(path);
            let modules = match name {
                "check" | "test" => lower::program_lower(&loaded, root, path_shown),
                _ => lower::modules_lower(&loaded, &lower::entry_reach(&loaded, root), path_shown),
            };
            for module in modules {
                for item in module.items() {
                    output.event(&dump_event("codegen", item.fields(), &item.line()));
                }
                for item in module.constant_items() {
                    output.event(&dump_event("codegen", item.fields(), &item.line()));
                }
            }
        }
    }
    let root = root.clone();
    (exit_code, Some((loaded, root)))
}

/// Reports each `@c_import` of the program that C passes differently than an earlier one of the same C function, R-057,
/// N0045, and each of those imports that clang refuses for the target, N0013.
fn c_imports_check(database: &Database, target: &codegen_llvm::Target, output: &Output<'_>) -> u8 {
    let imports = database.imports_shared();
    let _span = harness::probe!("c_imports_check", imports.len() as u64);
    let faults = c_import::imports_compare(&imports, target);
    let mut exit_code = EXIT_SUCCESS;
    for refusal in &faults.refused {
        let declaration = imports[refusal.import as usize].declaration;
        let reason = refusal.error.to_string();
        let (diagnostic, file) = database.import_refused_diagnostic(declaration, target.name, &reason);
        exit_code = exit_code.max(files_report(database, &[file], &[diagnostic], output));
    }
    for clash in &faults.clashing {
        let [first, second] = [clash.first, clash.second].map(|import| imports[import as usize].declaration);
        let (diagnostic, files) = database.imports_clash_diagnostic(first, second);
        exit_code = exit_code.max(files_report(database, &files, &[diagnostic], output));
    }
    exit_code
}

/// The most characters of a refused form that its message shows.
const FORM_SHOWN_MAX: usize = 60;

/// What refuses a program that has no error for a form of a later phase: the form's text and its place, COMPILER_SPEC,
/// Failure modes; by its phase alone where no declaration holds it.
fn form_refused_message(database: &Database, NotSupported(phase): NotSupported) -> String {
    let Some(form) = form_find(database, phase) else { harness::not_supported(phase) };
    let source = database.text(form.file).bytes();
    let text = String::from_utf8_lossy(&source[form.start as usize..form.end as usize]);
    let line = text.lines().next().unwrap_or_default();
    let mut shown: String = line.chars().take(FORM_SHOWN_MAX).collect();
    if shown.len() < text.len() {
        shown.push_str(" ...");
    }
    let place = LineIndex::new(source).position(form.start);
    let path = database.path(form.file).display();
    format!("not supported yet: {phase}, `{shown}` at {path}:{}:{}", place.line, place.column)
}

/// What refuses a `main` of a return type of R-242 that a later phase starts.
fn main_refused_message(database: &Database, phase: &str, main: Declaration) -> String {
    let path = database.path(main.file(database)).display();
    let place = database.declaration_name_place(main).unwrap_or(Position { line: 1, column: 1 });
    format!(
        "not supported yet: {phase}, `main` whose return type is not `void` at {path}:{}:{}",
        place.line, place.column
    )
}

/// Writes diagnostics whose spans index `files`.
fn files_report(database: &Database, files: &[SourceFile], diagnostics: &[Diagnostic], output: &Output<'_>) -> u8 {
    let paths: Vec<_> = files.iter().map(|&file| database.path(file).to_string_lossy()).collect();
    let lines: Vec<_> = files.iter().map(|&file| LineIndex::new(database.text(file).bytes())).collect();
    let views: Vec<SourceView<'_>> = files
        .iter()
        .zip(paths.iter().zip(&lines))
        .map(|(&file, (path, lines))| SourceView { path, source: database.text(file).bytes(), lines })
        .collect();
    diagnostics_report(diagnostics, &views, output)
}

/// `-compiler_dump check`: one event per declaration of every file, in load order, with its signature, a type's layout
/// and its body's rows, but for a declaration that holds a form of a later phase.
fn check_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let path = database.path(file).to_string_lossy().into_owned();
        for declaration in database.declarations(file) {
            let Ok((mut fields, line)) = supported(|| database.declaration_item(declaration)) else { continue };
            fields.insert("path".to_owned(), path.clone().into());
            output.event(&dump_event("check", fields, &format!("{path} {line}")));
        }
    }
}

/// `-compiler_dump interpret`: one event per function with a body and per instance the program reaches, in load order,
/// with its bytecode, a line per instruction.
fn interpret_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    let program_instances = database.program_instances();
    let mut described = String::new();
    for loaded_file in &loaded.files {
        let declared = database.declarations(loaded_file.file).into_iter();
        let declared = declared.map(|declaration| Instance::of(database, declaration));
        let reached = program_instances.reached.iter().filter(|(file, _)| *file == loaded_file.file);
        let reached = reached.map(|&(_, instance)| instance);
        for instance in declared.chain(reached) {
            let Some(input) = database.instance_input(instance) else { continue };
            let interpret::Code::Bytecode(bytecode) = database.function_bytecode(instance) else { continue };
            described.clear();
            bytecode.describe_into(&mut described);
            let mut line = format!("{} registers {}", input.symbol, bytecode.registers);
            described.lines().for_each(|instruction| line.extend(["\n  ", instruction]));
            let instructions: Vec<Value> = described.lines().map(Value::from).collect();
            let mut fields = Map::new();
            fields.insert("symbol".to_owned(), input.symbol.into());
            fields.insert("registers".to_owned(), bytecode.registers.into());
            fields.insert("instructions".to_owned(), instructions.into());
            output.event(&dump_event("interpret", fields, &line));
        }
    }
}

/// The row of the target that the line names, the host's without one; `None` for a host R-012 has no row for.
fn target_row(invocation: &Invocation) -> Option<&'static codegen_llvm::Target> {
    invocation.text("target").map_or(codegen_llvm::Target::host(), codegen_llvm::Target::find)
}

/// Where a build writes its objects and its executable, under the project root, R-021.
const OBJECT_DIRECTORY: &str = "out/cache";
const EXECUTABLE_DIRECTORY: &str = "out/bin";

/// `nya build <file>` and `nya run <file>`: checks the program, then lowers each file to a module, generates each
/// through `jobs::map`, links `out/bin/<root stem>` and, for `run`, runs it. For a target other than the host's it
/// writes the objects to `out/cache/<target>/` and stops at the link, which is P8's, R-012. The load and the root file
/// are returned beside the exit code, as `check` does.
fn build(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> (u8, Option<(Loaded, PathBuf)>) {
    let _span = harness::probe!("build");
    let Some(row) = target_row(invocation) else {
        let name = invocation.command.name;
        output.error(&format!("nya {name}: nya has no target for this host: name one with -target"));
        return (EXIT_USAGE, None);
    };
    let (exit_code, checked) = check(invocation, target, platform, executor, output);
    let Some((loaded, root)) = checked.as_ref().filter(|_| exit_code == EXIT_SUCCESS) else {
        return (exit_code, checked);
    };
    if let Some(phase) = row.built_from {
        harness::not_supported(phase);
    }
    let reached = lower::entry_reach(loaded, root);
    let modules = lower::modules_lower(loaded, &reached, |path| target.path_shown(path));
    assert!(modules.iter().any(|module| module.entry.is_some()), "the `main` of a program that checked lowers");
    let llvm_stage = invocation.text("compiler_dump").filter(|stage| matches!(*stage, "llvm" | "llvm_passes"));
    let mode = match invocation.kind_named() {
        Some("dev") => CodegenOptions::dev(),
        Some("release") => CodegenOptions::release(),
        _ => CodegenOptions::host(),
    };
    let options = CodegenOptions { target: row.options(), passes: llvm_stage.is_some(), ..mode };
    let llvm_dumped = llvm_stage.map(|stage| (stage, module_paths(loaded)));
    let objects = objects_or_crash(modules_generate(executor, modules, &options));
    if let Some((stage, paths)) = llvm_dumped {
        llvm_dump(stage, &paths, &objects, row, &options, output);
    }
    let project = &loaded.database.layout().project;
    if codegen_llvm::Target::host() != Some(row) {
        let error = match objects_write(platform, &objects, &project.join(OBJECT_DIRECTORY).join(row.name)) {
            Ok(()) => harness::not_supported("P8"),
            Err(error) => error,
        };
        return (link_report(loaded, root, &error, output), checked);
    }
    let stem = root.file_stem().map_or("main".into(), |stem| stem.to_string_lossy().into_owned());
    let executable = project.join(EXECUTABLE_DIRECTORY).join(stem);
    let names = lower::program_libraries(loaded, &reached);
    let libraries = link::libraries_read(platform, row, &archives_directory(platform), &names);
    let linked = libraries.and_then(|libraries| {
        let object_directory = &project.join(OBJECT_DIRECTORY);
        let link = ExecutableLink { objects: &objects, libraries: &libraries, object_directory, output: &executable };
        executable_link_held(platform, link)
    });
    let held = match linked {
        Ok(held) => held,
        Err(error) => return (link_report(loaded, root, &error, output), checked),
    };
    if invocation.command.name != "run" {
        return (EXIT_SUCCESS, checked);
    }
    let ran = program_run(invocation, &executable, held, platform, output);
    let (reason, code, exit_code) = match ran {
        Ok(ProgramEnd::Exited(exit_code)) => return (exit_code, checked),
        Ok(ProgramEnd::OutputLost) => {
            ("ended when its output could not be written".to_owned(), Code::EnvironmentFailed, EXIT_ENVIRONMENT)
        }
        Ok(ProgramEnd::Signalled) => ("was ended by a signal".to_owned(), Code::ProgramSignalled, EXIT_PROGRAM),
        Err(error) => (format!("did not start: {error}"), Code::EnvironmentFailed, EXIT_ENVIRONMENT),
    };
    let failed = Diagnostic::build_failed(code, FileId(0), &format!("`{}` {reason}", executable.display()));
    root_report(loaded, root, &failed, output);
    (exit_code, checked)
}

/// The objects of a build's modules. A job that panicked raises its panic here with its own record. A module that gives
/// none is the compiler's own fault, whether the IR verifier refused it, LLVM failed on it or its job panicked: the
/// crash funnel writes its report and the replay line, exit 4, Failure modes 9 and 32.
fn objects_or_crash(results: Vec<Result<Object, CodegenError>>) -> Vec<Object> {
    let object = |result| match result {
        Ok(object) => object,
        Err(CodegenError::Crashed(record)) => crash::panic_resume(record),
        Err(error) => panic!("{error}"),
    };
    results.into_iter().map(object).collect()
}

/// Whose fault a failed link is, R-337: a linker that refused the objects says what the program got wrong, an imported
/// symbol no library defines; one that did not start, died or failed over anything else, or a file that was not
/// written, is the environment's. Two modules of one name are the compiler's own fault, for the crash funnel.
fn link_failure(error: &LinkError) -> (Code, u8) {
    match error {
        LinkError::Refused { .. } => (Code::LinkRefused, EXIT_PROGRAM),
        LinkError::Failed { .. } | LinkError::Library { .. } | LinkError::Spawn { .. } | LinkError::Write { .. } => {
            (Code::EnvironmentFailed, EXIT_ENVIRONMENT)
        }
        LinkError::DuplicateObject { .. } => panic!("{error}"),
    }
}

/// The path of each loaded file by the name of the module that lowers it.
fn module_paths(loaded: &Loaded) -> BTreeMap<String, String> {
    let database = &loaded.database;
    let named = loaded.files.iter().map(|loaded_file| {
        let path = database.path(loaded_file.file);
        (lower::module_name(database.layout(), path), path.to_string_lossy().into_owned())
    });
    named.collect()
}

/// `-compiler_dump llvm`: one event per LLVM module, in the order generated, with the file it lowers, the target row,
/// the instruction selection of its TargetMachine, the level its passes run at and its IR before them; `llvm_passes`:
/// one per function of each with its IR before and after the passes, COMPILER_SPEC, Backends, linking and targets.
fn llvm_dump(
    stage: &str,
    paths: &BTreeMap<String, String>,
    objects: &[Object],
    row: &codegen_llvm::Target,
    options: &CodegenOptions,
    output: &Output<'_>,
) {
    let level = options.optimization.number();
    let selection =
        options.target.instruction_selection(options.optimization).expect("each row's architecture is one of R-012's");
    // The trap handler's module lowers no file and is the same for every program of a target.
    for object in objects.iter().filter(|object| object.name != REPORT_OBJECT) {
        // A split module's parts are `<module>.<part>`, and no module's name holds a `.`.
        let module = object.name.split_once('.').map_or(object.name.as_str(), |(module, _part)| module);
        let path = paths.get(module).expect("each module is named after the loaded file it lowers").as_str();
        let passes = object.passes.as_ref().expect("a build that dumps LLVM's IR asked for both sides of the passes");
        let machine = format!(
            "target {} fast_isel {} global_isel {} level {level}",
            row.name, selection.fast_isel, selection.global_isel
        );
        let mut fields = Map::new();
        fields.insert("file".to_owned(), path.into());
        fields.insert("target".to_owned(), row.name.into());
        fields.insert("fast_isel".to_owned(), selection.fast_isel.into());
        fields.insert("global_isel".to_owned(), selection.global_isel.into());
        fields.insert("level".to_owned(), level.into());
        if stage == "llvm" {
            fields.insert("text".to_owned(), passes.before.as_str().into());
            output.event(&dump_event(stage, fields, &format!("; {path} {machine}\n{}", passes.before)));
            continue;
        }
        for function in &passes.functions {
            let mut fields = fields.clone();
            fields.insert("symbol".to_owned(), function.symbol.as_str().into());
            fields.insert("before".to_owned(), function.before.as_deref().into());
            fields.insert("after".to_owned(), function.after.as_deref().into());
            let side = |text: &Option<String>| text.as_deref().map_or("; none\n".to_owned(), str::to_owned);
            let after = if function.after == function.before {
                "; after the passes: the same\n".to_owned()
            } else {
                format!("; after the passes\n{}", side(&function.after))
            };
            let line = format!(
                "; {path} {} {machine}\n; before the passes\n{}{after}",
                function.symbol,
                side(&function.before)
            );
            output.event(&dump_event(stage, fields, &line));
        }
    }
}

/// Writes the error of a failed link or object write and returns its exit code.
fn link_report(loaded: &Loaded, root: &Path, error: &LinkError, output: &Output<'_>) -> u8 {
    let (code, exit_code) = link_failure(error);
    root_report(loaded, root, &Diagnostic::build_failed(code, FileId(0), error), output);
    exit_code
}

/// Writes the one error of a build that failed past the program's checks, at the root file's start, R-380.
fn root_report(loaded: &Loaded, root: &Path, diagnostic: &Diagnostic, output: &Output<'_>) {
    let database = &loaded.database;
    let file = database.file(root).expect("the root file that checked is loaded");
    let path = database.path(file).to_string_lossy();
    let source = database.text(file).bytes();
    output.diagnostic(diagnostic, &[SourceView { path: &path, source, lines: &LineIndex::new(source) }]);
}

/// How a program under `nya run` ended.
enum ProgramEnd {
    Exited(u8),
    Signalled,
    /// By a signal after `nya` closed its stream, because `nya`'s own took no more of what the program wrote.
    OutputLost,
}

/// `nya run`'s second half: runs the executable with the program's arguments on `nya`'s standard input and terminal,
/// passes on what it writes to any other stream as it comes, R-336, and returns how it ended, R-337, or why it did not
/// start. `held` keeps the executable that this command linked in its place until it has started.
fn program_run(
    invocation: &Invocation,
    executable: &Path,
    held: ExecutableHeld<'_>,
    platform: &Platform,
    output: &Output<'_>,
) -> io::Result<ProgramEnd> {
    let _span = harness::probe!("run");
    let command = ProcessCommand {
        program: executable.to_path_buf(),
        arguments: invocation.program_arguments.clone(),
        directory: None,
        environment: Vec::new(),
    };
    // Under `json` a character whose bytes come in two parts waits for its rest, since an event holds text.
    let mut waiting = [(ProcessStream::Output, Vec::new()), (ProcessStream::Error, Vec::new())];
    let mut output_lost = false;
    let mut held = Some(held);
    let mut started = || held = None;
    let mut receive = |stream: ProcessStream, bytes: &[u8]| {
        if output.format == Format::Json {
            let (_, text) = waiting.iter_mut().find(|(of, _)| *of == stream).expect("both streams are listed");
            text.extend_from_slice(bytes);
            let rest = text.split_off(character_end(text));
            let complete = std::mem::replace(text, rest);
            if !complete.is_empty() {
                output.program(stream, &complete);
            }
        } else {
            output.program(stream, bytes);
        }
        let end = output.console.stream_end(if output.format == Format::Json { ProcessStream::Output } else { stream });
        output_lost |= end == Some(StreamEnd::Failed);
        end.is_none()
    };
    let are_own = output.streams_own();
    let run = StreamedRun { are_own, has_input: true, started: &mut started, receive: &mut receive };
    let code = platform.processes.run_streamed(&command, run)?;
    output.own_streams_written();
    for (stream, text) in waiting.iter().filter(|(_, text)| !text.is_empty()) {
        output.program(*stream, text);
    }
    Ok(match code {
        Some(code) => ProgramEnd::Exited(u8::try_from(code).unwrap_or(EXIT_PROGRAM)),
        None if output_lost => ProgramEnd::OutputLost,
        None => ProgramEnd::Signalled,
    })
}

/// Where `nya develop corpus` writes, under the current directory.
const CORPUS_DIRECTORY: &str = "out/corpus";
const SOURCE_EXTENSION: &str = "nl";

/// `nya develop <tool>`, hidden: `corpus` is the one tool, and any other a usage error, R-337.
fn develop(invocation: &Invocation, platform: &Platform, output: &Output<'_>) -> u8 {
    let tool = invocation.positionals.first().map_or("", String::as_str);
    if tool != "corpus" {
        output.error(&format!("nya develop: `{tool}` is no tool, the one tool is `corpus`"));
        return EXIT_USAGE;
    }
    // Both flags are required on the line, so `commands::parse` has refused a line without one.
    let lines = invocation.number("lines").expect("`-lines` is required");
    let seed = Seed(invocation.number("seed").expect("`-seed` is required"));
    match corpus_write(platform, lines, seed) {
        Ok(counts) => {
            counts.into_iter().for_each(|(name, count)| output.counts.add(name, count));
            EXIT_SUCCESS
        }
        Err((path, error)) => {
            output.error(&format!("nya develop: `{}` was not written: {error}", path.display()));
            EXIT_ENVIRONMENT
        }
    }
}

/// Writes the corpus of `lines` and `seed` in place of the one an earlier run left, and returns the summary's counts,
/// or the path that failed.
fn corpus_write(platform: &Platform, lines: u64, seed: Seed) -> Result<Vec<(&'static str, u64)>, (PathBuf, io::Error)> {
    let _span = harness::probe!("develop.corpus", lines);
    let current = platform.environment.current_directory().map_err(|error| (PathBuf::from("."), error))?;
    let directory = current.join(CORPUS_DIRECTORY);
    let stale = match platform.files.read_dir(&directory) {
        Ok(paths) => paths,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err((directory, error)),
    };
    for path in stale {
        if path.extension().is_some_and(|extension| extension == SOURCE_EXTENSION) {
            platform.files.remove_file(&path).map_err(|error| (path, error))?;
        }
    }
    let (mut files, mut bytes) = (0, 0);
    for file in Corpus::new(lines, seed) {
        let path = directory.join(&file.stem).with_extension(SOURCE_EXTENSION);
        platform.files.write(&path, &file.source).map_err(|error| (path, error))?;
        files += 1;
        bytes += file.source.len() as u64;
    }
    harness::log!(Level::Info, "develop.corpus", files, lines);
    harness::counter!("develop.files", files);
    harness::counter!("develop.lines", lines);
    harness::counter!("develop.bytes", bytes);
    Ok(vec![("files", files), ("lines", lines), ("bytes", bytes)])
}

/// Where the last character of `text` that is not cut short ends.
fn character_end(text: &[u8]) -> usize {
    let cut_short = |start: &usize| {
        std::str::from_utf8(&text[*start..]).is_err_and(|error| error.valid_up_to() == 0 && error.error_len().is_none())
    };
    (text.len().saturating_sub(3)..text.len()).find(cut_short).unwrap_or(text.len())
}

/// What a program wrote to one stream, R-336, a byte that is not UTF-8 as U+FFFD, since JSON holds only text;
/// `Output::program` writes the bytes themselves under `short` and `human`.
pub fn output_event(stream: &str, bytes: &[u8]) -> Event {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut fields = Map::new();
    fields.insert("stream".to_owned(), stream.into());
    fields.insert("text".to_owned(), text.clone().into());
    Event { kind: "output", fields, short: text.clone(), human: text }
}

/// `-help`'s text, R-001, as written under `short` and `human`.
pub fn help_event(text: String) -> Event {
    let mut fields = Map::new();
    fields.insert("text".to_owned(), text.clone().into());
    Event { kind: "help", fields, short: text.clone(), human: text }
}

/// `-compiler_dump tokens`, `syntax` or `format`: every loaded file's tokens, nodes or formatted lines, in load order,
/// each from the tree the database parsed.
fn trees_dump(loaded: &Loaded, stage: &str, output: &Output<'_>) {
    for loaded_file in &loaded.files {
        let source = loaded.database.text(loaded_file.file).bytes();
        let path = loaded.database.path(loaded_file.file);
        let stem = file_stem(path);
        loaded
            .database
            .syntax_tree(loaded_file.file, |tree: &SyntaxTree| tree_dump(tree, source, &stem, stage, output));
    }
}

/// One file's tokens, nodes or formatted lines, whichever `stage` names.
fn tree_dump(tree: &SyntaxTree, source: &[u8], stem: &str, stage: &str, output: &Output<'_>) {
    match stage {
        "tokens" => {
            for item in tree.tokens.items(source) {
                output.event(&dump_event(stage, item.fields(), &item.line()));
            }
        }
        "syntax" => {
            for item in tree.items(source) {
                output.event(&dump_event(stage, item.fields(), &item.line()));
            }
        }
        _ => match format::tree_format(tree, source, stem) {
            Ok(formatted) => {
                for line in format::lines(&formatted) {
                    output.event(&dump_event(stage, line.fields(), &line.line()));
                }
            }
            Err(refusal) => format_refusal_log(&refusal),
        },
    }
}

/// The file's name without its extension, the stem its missing scope line's fix writes, R-238.
fn file_stem(path: &Path) -> String {
    path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A file the formatter leaves as written dumps no line; its diagnostics say why.
fn format_refusal_log(refusal: &Refusal) {
    harness::log!(Level::Info, "check.format_refused", text = &refusal.to_string());
}

/// `-compiler_dump load`: one event per loaded file, in load order, with its round, read outcome, scope name,
/// declarations and imports, those of its outline where a program reads it declaration by declaration, and whether it does.
fn load_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let head = database.file_head(file);
        let (status, bytes) = match database.text(file) {
            SourceText::Read(bytes) => ("read", bytes.len()),
            SourceText::Failed(_) => ("failed", 0),
        };
        let declared = |name: &str, kind: DeclarationKind, ordinal: u32| json!({ "name": name, "kind": kind.name(), "ordinal": ordinal });
        let outline = database.file_outline(file);
        let declarations: Vec<Value> = match &outline {
            Some(outline) => {
                let source = database.text(file).bytes();
                let text = |[start, end]: [u32; 2]| String::from_utf8_lossy(&source[start as usize..end as usize]);
                outline.entries.iter().map(|entry| declared(&text(entry.name), entry.kind, entry.ordinal)).collect()
            }
            None => {
                let summary = database.file_summary(file);
                let entries = summary.entries.iter();
                entries.map(|entry| declared(summary.text_of(entry.name), entry.kind, entry.ordinal)).collect()
            }
        };
        let imports: Vec<Value> = head.imports.iter().map(|(path, _)| path.as_str().into()).collect();
        let path = database.path(file).to_string_lossy().into_owned();
        let line = format!(
            "{path} round {} {status} bytes {bytes} scope {} declarations {} imports {}",
            loaded_file.round,
            head.scope_name.as_str(),
            declarations.len(),
            imports.len()
        );
        let mut fields = Map::new();
        fields.insert("path".to_owned(), path.into());
        fields.insert("round".to_owned(), loaded_file.round.into());
        fields.insert("status".to_owned(), status.into());
        fields.insert("bytes".to_owned(), bytes.into());
        fields.insert("outlined".to_owned(), outline.is_some().into());
        fields.insert("scope".to_owned(), head.scope_name.as_str().into());
        fields.insert("declarations".to_owned(), Value::Array(declarations));
        fields.insert("imports".to_owned(), Value::Array(imports));
        output.event(&dump_event("load", fields, &line));
    }
    for (path, scopes) in database.directory_names() {
        let path = path.to_string_lossy().into_owned();
        let line = format!("{path} directory scopes {}", scopes.join(" "));
        let mut fields = Map::new();
        fields.insert("path".to_owned(), path.into());
        fields.insert("status".to_owned(), "directory".into());
        fields.insert("scopes".to_owned(), scopes.into());
        output.event(&dump_event("load", fields, &line));
    }
}

/// `-compiler_dump fold`: one event per operator chain of every file that parses, in load order, with its span and its
/// tree written with every pair of parentheses, or the error that left it without one, R-269.
fn fold_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        if !database.file_diagnostics(file).is_empty() {
            continue;
        }
        let path = database.path(file).to_string_lossy();
        let source = database.text(file).bytes();
        let lines = LineIndex::new(source);
        let views = [SourceView { path: &path, source, lines: &lines }];
        for &declaration in &database.file_summary(file).declarations {
            let (Some(syntax), Some(start)) =
                (database.declaration_syntax(declaration), database.declaration_start(declaration))
            else {
                continue;
            };
            let folded = database.expression_fold(declaration);
            for chain in &folded.chains {
                let range = syntax.tree.byte_range(chain.chain);
                let span = span_json(&views, Span::new(FileId(0), start + range.start, start + range.end));
                let tree = chain.root.map(|root| folded.text(&syntax, root));
                let line = format!("{path}:{}:{} {}", span["line"], span["column"], tree.as_deref().unwrap_or("error"));
                let mut fields = Map::new();
                fields.insert("name".to_owned(), database.declaration_key(declaration).name.into());
                fields.insert("span".to_owned(), Value::Object(span));
                fields.insert("tree".to_owned(), tree.into());
                output.event(&dump_event("fold", fields, &line));
            }
        }
    }
}

/// `-compiler_dump expand`: one event per function with a body, in load order, its body in core forms as `nya format`
/// lays it out, R-275, and what the text does not say: the loop each `break` and `continue` leaves, R-271, and the
/// blocks no path may leave through their end, R-212, R-270, by line and column of that text.
fn expand_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        for &declaration in &database.file_summary(loaded_file.file).declarations {
            let layout = database.expanded(declaration).and_then(|expanded| expanded.body_layout());
            let Some(BodyLayout { text, jumps, leaving_blocks }) = layout else { continue };
            let function = database.function_symbol(declaration);
            let place = |at: &Position| format!("{}:{}", at.line, at.column);
            let mut line = format!("{function} {text}");
            let mut left = Vec::new();
            for jump in &jumps {
                let target = jump.target.as_ref().map(place);
                line.push_str(&format!(
                    "\n  `{}` at {} leaves {}",
                    jump.kind.name(),
                    place(&jump.at),
                    target.as_deref().map_or("no loop".to_owned(), |target| format!("the one at {target}"))
                ));
                let mut fields = Map::new();
                fields.insert("word".to_owned(), jump.kind.name().into());
                fields.insert("at".to_owned(), place(&jump.at).into());
                fields.insert("leaves".to_owned(), target.into());
                left.push(Value::Object(fields));
            }
            for block in &leaving_blocks {
                line.push_str(&format!("\n  the block at {} must leave", place(block)));
            }
            let mut fields = Map::new();
            fields.insert("jumps".to_owned(), left.into());
            fields.insert("leaving_blocks".to_owned(), leaving_blocks.iter().map(place).collect::<Vec<_>>().into());
            fields.insert("function".to_owned(), function.into());
            fields.insert("text".to_owned(), text.into());
            output.event(&dump_event("expand", fields, &line));
        }
    }
}

/// `-compiler_dump expansions`: one event per token of each expansion used in the root file, in order, with where it
/// was written, R-273: an operand's token in the root file, a template's in `language/core` with the id of its
/// expansion, one id per use over the whole dump.
fn expansions_dump(loaded: &Loaded, root: &Path, output: &Output<'_>) {
    let database = &loaded.database;
    let Some(file) = database.file(root) else { return };
    let mut line_indices: Vec<(SourceFile, LineIndex)> = Vec::new();
    let mut expansions_before = 0;
    for &declaration in &database.file_summary(file).declarations {
        let Some(expanded) = database.expanded(declaration) else { continue };
        let Some(start) = database.declaration_start(declaration) else { continue };
        let DeclarationSyntax { tree, source, .. } = &expanded.syntax;
        for (token, origin) in expanded.expansion_tokens() {
            let used = expanded.expansions.get((origin.expansion as usize).wrapping_sub(1));
            let written_in = used.map_or(file, |used| used.template.file(database));
            let place = used.map_or(Some(start), |used| database.declaration_start(used.template));
            let Some(start) = place else { continue };
            let bytes = database.text(written_in).bytes();
            let offset = start + origin.start;
            if !bytes.get(offset as usize..).is_some_and(|rest| rest.starts_with(tree.tokens.written(token, source))) {
                // A parenthesis or comma the copy adds stands in no file.
                continue;
            }
            let known = line_indices.iter().position(|(file, _)| *file == written_in).unwrap_or_else(|| {
                line_indices.push((written_in, LineIndex::new(bytes)));
                line_indices.len() - 1
            });
            let position = line_indices[known].1.position(offset);
            let path = database.path(written_in).to_string_lossy();
            let text = String::from_utf8_lossy(tree.tokens.text(token, source));
            let written_by = if used.is_some() { "template" } else { "operand" };
            let line = format!("{path}:{}:{} {written_by} {}", position.line, position.column, text.escape_debug());
            let mut fields = Map::new();
            fields.insert("text".to_owned(), text.into());
            fields.insert("origin".to_owned(), written_by.into());
            fields.insert("path".to_owned(), path.into());
            fields.insert("line".to_owned(), position.line.into());
            fields.insert("column".to_owned(), position.column.into());
            if used.is_some() {
                fields.insert("expansion".to_owned(), (expansions_before + u64::from(origin.expansion)).into());
            }
            output.event(&dump_event("expansions", fields, &line));
        }
        expansions_before += expanded.expansions.len() as u64;
    }
}

/// What the check of every file gave. `form` is the form of a later phase that refuses the program, the first in the
/// order of its files, and `declarations` counts `Database::declarations_read` of every file.
struct ProgramChecked {
    exit_code: u8,
    form: Option<NotSupported>,
    declarations: u64,
}

/// Checks every file, on all threads where there are several, and writes the diagnostics in path order. A check that
/// panics on another thread, or gives up an evaluation, `LargePermit`, runs again on this one once the files before it
/// are written, and those after it too, so that a panic ends the run where one thread ends it. Where a check meets a
/// circle of declarations this thread begins again with the first file and a database that knows nothing, since what
/// is known decides what a circle is reported as, and writes from the file on that is not written yet.
fn program_check(loaded: &mut Loaded, executor: &dyn Executor, output: &Output<'_>) -> ProgramChecked {
    let mut checked = ProgramChecked { exit_code: EXIT_SUCCESS, form: None, declarations: 0 };
    let mut written_count = 0;
    check_ahead::program_check_ahead(&mut loaded.database, executor);
    if executor.varies_order() && !loaded.database.is_circle_given_up() {
        for report in files_check(loaded, executor, &output.diagnostic_style()) {
            let Ok(report) = report else {
                loaded.database.revision_begin();
                break;
            };
            checked.report_write(loaded, &report, output);
            written_count += 1;
        }
    }
    let mut checked_count = written_count;
    if loaded.database.is_circle_given_up() {
        *loaded = loaded.unasked();
        checked_count = 0;
    }
    let mut diagnostics = DiagnosticsRender::new(&loaded.database, output.diagnostic_style());
    for (index, &file) in loaded.database.files().iter().enumerate().skip(checked_count) {
        let report = FileReport::new(loaded, file, &mut diagnostics);
        if index >= written_count {
            checked.report_write(loaded, &report, output);
        }
    }
    checked
}

impl ProgramChecked {
    fn report_write(&mut self, loaded: &Loaded, report: &FileReport, output: &Output<'_>) {
        self.exit_code = self.exit_code.max(output.diagnostics_write(&report.diagnostics));
        let form = loaded.database.file_form(report.file, report.met);
        self.form = self.form.or(form);
        self.declarations += report.declarations;
    }
}

/// The check of one file, for the thread that writes it. No declarations are counted where a form of a later phase stops
/// the count too.
struct FileReport {
    file: SourceFile,
    diagnostics: DiagnosticText,
    met: FormsMet,
    declarations: u64,
}

impl FileReport {
    fn new(loaded: &Loaded, file: SourceFile, render: &mut DiagnosticsRender<'_>) -> Self {
        let (diagnostics, met) = loaded.file_check_alone(file);
        Self {
            file,
            diagnostics: render.file_text(file, diagnostics),
            met,
            declarations: supported(|| loaded.database.declarations_read(file)).unwrap_or(0),
        }
    }
}

/// `FileReport::new` of every file, in path order.
fn files_check(
    loaded: &Loaded,
    executor: &dyn Executor,
    style: &DiagnosticStyle,
) -> impl Iterator<Item = Result<FileReport, PanicRecord>> + use<> {
    let _span = harness::probe!("check.files", loaded.database.files().len() as u64);
    let count = item_count(loaded.database.files());
    let states = vec![loaded.clone(); batch_worker_count(executor, count, 1)];
    let style = style.clone();
    let permit = LargePermit::default();
    let work = move |loaded: Loaded, claims: &mut Claims<'_, FileReport>| {
        let _permit = permit.thread_enter();
        let mut render = DiagnosticsRender::new(&loaded.database, style.clone());
        while let Some(range) = claims.next_range() {
            for index in range {
                let file = loaded.database.files()[index as usize];
                claims.item(index, || FileReport::new(&loaded, file, &mut render));
            }
        }
    };
    batch_run(executor, BatchItems { states, count, grain: 1 }, work).results()
}

/// Writes the diagnostics `read` gives of every file, in path order, and returns the exit code they give. Each file's
/// are written before the next file is read, so a later phase's not supported yet loses none before it.
fn program_report(loaded: &Loaded, read: impl Fn(SourceFile) -> Vec<Diagnostic>, output: &Output<'_>) -> u8 {
    let database = &loaded.database;
    let mut render = DiagnosticsRender::new(database, output.diagnostic_style());
    let mut exit_code = EXIT_SUCCESS;
    for &file in database.files() {
        exit_code = exit_code.max(output.diagnostics_write(&render.file_text(file, read(file))));
    }
    exit_code
}

/// Diagnostics about to be written and the files their spans index: what the driver's live invariants read.
struct ReportState<'run> {
    diagnostics: &'run [Diagnostic],
    files: &'run [SourceView<'run>],
}

impl<'run> ReportState<'run> {
    const LAWS: &'run [Law<Self>] = &[
        Law { name: "cli.diagnostics_inside_their_files", check: LawCheck::Always(diagnostics_inside) },
        Law { name: "cli.diagnostic_written", check: LawCheck::Sometimes(diagnostic_written) },
    ];
}

fn diagnostics_inside(state: &ReportState<'_>, sample: &Sample, broken: &mut Broken) {
    let length_of = |file: FileId| state.files.get(file.0 as usize).map(|view| view.source.len());
    labels_check(state.diagnostics, length_of, LawRead { shown: &"the report", sample, broken });
}

fn diagnostic_written(state: &ReportState<'_>) -> bool {
    !state.diagnostics.is_empty()
}

/// Renders the diagnostics of files, each line index built once however many diagnostics name its file, COMPILER_SPEC,
/// Observability and accessibility.
struct DiagnosticsRender<'loaded> {
    database: &'loaded Database,
    style: DiagnosticStyle,
    lines: BTreeMap<FileId, LineIndex>,
}

impl<'loaded> DiagnosticsRender<'loaded> {
    fn new(database: &'loaded Database, style: DiagnosticStyle) -> Self {
        Self { database, style, lines: BTreeMap::new() }
    }

    /// The text of a file's diagnostics, in position order, R-380.
    fn file_text(&mut self, file: SourceFile, mut diagnostics: Vec<Diagnostic>) -> DiagnosticText {
        let database = self.database;
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        let mut named: Vec<SourceFile> = Vec::new();
        for diagnostic in &mut diagnostics {
            diagnostic.spans_map(|span| {
                let shown = database.diagnostic_file(file, span.file);
                let view = named.iter().position(|&known| known == shown).unwrap_or_else(|| {
                    named.push(shown);
                    named.len() - 1
                });
                Span::new(FileId(view as u32), span.start, span.end)
            });
        }
        for &shown in &named {
            let index = || LineIndex::new(database.text(shown).bytes());
            self.lines.entry(database::file_id(shown)).or_insert_with(index);
        }
        let paths: Vec<Cow<'_, str>> = named.iter().map(|&shown| database.path(shown).to_string_lossy()).collect();
        let views: Vec<SourceView<'_>> = named
            .iter()
            .zip(&paths)
            .map(|(&shown, path)| SourceView {
                path,
                source: database.text(shown).bytes(),
                lines: &self.lines[&database::file_id(shown)],
            })
            .collect();
        DiagnosticText::new(&diagnostics, &views, &self.style)
    }
}

/// Writes every diagnostic and returns the exit code they give.
fn diagnostics_report(diagnostics: &[Diagnostic], files: &[SourceView<'_>], output: &Output<'_>) -> u8 {
    output.diagnostics_write(&DiagnosticText::new(diagnostics, files, &output.diagnostic_style()))
}

/// How a run writes its diagnostics, and the invariants it holds them to first.
#[derive(Clone)]
struct DiagnosticStyle {
    format: Format,
    is_terminal: bool,
    invariants: Arc<Invariants>,
}

/// Diagnostics as the run writes them, with their counts.
struct DiagnosticText {
    text: String,
    errors: u64,
    warnings: u64,
}

impl DiagnosticText {
    fn new(diagnostics: &[Diagnostic], files: &[SourceView<'_>], style: &DiagnosticStyle) -> Self {
        style.invariants.laws_check("cli.report", &ReportState { diagnostics, files }, ReportState::LAWS);
        let mut written = Self { text: String::new(), errors: 0, warnings: 0 };
        for diagnostic in diagnostics {
            match diagnostic.severity {
                Severity::Error => written.errors += 1,
                Severity::Warning => written.warnings += 1,
            }
            written.text.push_str(&diagnostic_render(diagnostic, files, style.format, style.is_terminal));
        }
        written
    }
}

// ----------------------------------------------------------------------------------------------------------- output

/// `human` on a terminal and `short` otherwise, R-336.
fn format_default(console: &dyn Console) -> Format {
    if console.output_is_terminal() { Format::Human } else { Format::Short }
}

/// The form a line asks for.
fn format_of(parsed: &Result<Parsed, Usage>, arguments: &[String]) -> Option<Format> {
    match parsed {
        Ok(Parsed::Run(invocation)) => invocation.text("format").and_then(Format::parse),
        Ok(Parsed::Help(_)) | Err(_) => format_requested(arguments),
    }
}

/// The form a line that is not run asks for: the value after its first `-format`, before any `--`. `-/format` comments
/// its value out, R-178, so the pair is passed over.
fn format_requested(arguments: &[String]) -> Option<Format> {
    let mut words = arguments.iter().map(String::as_str).take_while(|word| *word != "--");
    while let Some(word) = words.next() {
        match word {
            "-format" => return words.next().and_then(Format::parse),
            "-/format" => {
                words.next();
            }
            _ => {}
        }
    }
    None
}

/// One item of a stage's data, R-378.
pub fn dump_event(stage: &str, mut fields: Map<String, Value>, line: &str) -> Event {
    fields.insert("stage".to_owned(), stage.into());
    Event::new("dump", fields, line)
}

/// The last event of every run: its command, `null` for a line naming none, exit code, counts, time and the trust
/// section of R-341, empty until P5 brings the kinds it counts, and `database` where the command answers from one. Its
/// line lists the counts that are not zero.
pub fn summary_event(command: Option<&str>, exit_code: u8, counted: &Counted, time_ms: u64) -> Event {
    let counts: Map<String, Value> =
        counted.counts.iter().map(|(name, count)| ((*name).to_owned(), (*count).into())).collect();
    let mut fields = Map::new();
    fields.insert("command".to_owned(), command.into());
    fields.insert("exit_code".to_owned(), exit_code.into());
    fields.insert("counts".to_owned(), Value::Object(counts));
    fields.insert("time_ms".to_owned(), time_ms.into());
    fields.insert("trust".to_owned(), json!({}));
    let mut shown: Vec<String> =
        counted.counts.iter().filter(|(_, count)| *count > 0).map(|(name, count)| format!("{name} {count}")).collect();
    if let Some(database) = counted.database {
        fields.insert("database".to_owned(), database.into());
        shown.push(database.to_owned());
    }
    let line =
        if shown.is_empty() { String::new() } else { format!("{}: {}", command.unwrap_or("nya"), shown.join(", ")) };
    Event::new("summary", fields, &line)
}

/// What a `nya watch` event reports of a revision, R-018, R-352.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchEventKind {
    /// The revision's patch is in the agent, waiting for the next safe point.
    Pending,
    /// Every running thread reached a safe point and the agent swapped the revision's slots.
    Applied,
    /// The revision is not applied: its save failed to compile, or a thread still runs a caller's old code.
    Rejected,
    /// A change no patch carries reruns `main` with the context kept, R-029.
    Rerun,
    /// A thread has not reached a safe point for one second, R-019.
    Held,
}

/// A symbol a revision patches, with the file and line of its declaration.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PatchedSymbol {
    /// Its stable symbol, R-025.
    pub symbol: String,
    pub file: String,
    pub line: u32,
}

/// One event of a `nya watch` session, R-018, R-352.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WatchEvent {
    pub kind: WatchEventKind,
    pub revision: u32,
    pub symbols: Vec<PatchedSymbol>,
    /// The milliseconds the step took or waited.
    pub milliseconds: u64,
    /// The caller whose old code a live frame still runs, for a revision refused for it.
    pub caller: Option<String>,
    /// For `Held`, the index of each thread that has not reached a safe point, in start order from the main thread at
    /// 0; empty for every other kind.
    pub threads: Vec<u32>,
}

/// The revision the program runs and the revision of the source, R-352.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Revisions {
    pub running: u32,
    pub source: u32,
}

/// What a call through a function's slot of the call table reaches, R-019.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SlotCall {
    /// The function's code of that revision.
    Code { revision: u32 },
    /// A stub that traps, `hole` for a deleted function, naming its symbol and the revision that removed it.
    Trap { kind: String, symbol: String, revision: u32 },
}

/// A frame of a crash report's failing thread, innermost first, R-208, R-242.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CrashFrame {
    /// The function's stable symbol, R-025.
    pub function: String,
    pub file: String,
    pub line: u32,
    pub column: u32,
    /// The revision whose code the frame ran, R-352.
    pub revision: u32,
}

/// A crash report the program wrote under `nya watch`, read back from its file, R-208, R-352.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CrashReport {
    /// The revision running when the program trapped.
    pub revision: u32,
    pub frames: Vec<CrashFrame>,
}

/// A `nya watch` session on a simulated platform, its program the simulated `AgentLink`, an in-memory model of the
/// running program, COMPILER_SPEC, Deterministic simulation with seeds and faults: the test moves its threads through
/// frames and safe points and saves files, and the session builds, patches and writes its events as `nya watch` does.
pub struct WatchSession {
    _model: (),
}

impl WatchSession {
    /// Starts `nya watch`, or `nya run`, which builds through ORC alike but never patches, R-018, over `arguments`, the
    /// command line without the program name, on a simulated platform: the first build runs and the program model
    /// starts with one thread, `main`, running `main`.
    pub fn start(_arguments: &[String], _platform: &Platform) -> WatchSession {
        harness::not_supported("P4")
    }

    /// Writes `bytes` to `path` and delivers the watcher's change for it; the build it starts takes no time on the
    /// platform's clock, which only the test advances.
    pub fn save(&mut self, _path: &Path, _bytes: &[u8]) {
        harness::not_supported("P4")
    }

    /// Lets the session act on what is due at the platform clock's time.
    pub fn poll(&mut self) {
        harness::not_supported("P4")
    }

    /// Starts a thread of the program model under `thread`, running no frame of the program.
    pub fn thread_start(&mut self, _thread: &str) {
        harness::not_supported("P4")
    }

    /// The thread calls the function of stable symbol `symbol`, every argument zero, and runs its current code.
    pub fn frame_enter(&mut self, _thread: &str, _symbol: &str) {
        harness::not_supported("P4")
    }

    /// The thread reaches `hot.safe_point()`, R-019.
    pub fn safe_point(&mut self, _thread: &str) {
        harness::not_supported("P4")
    }

    /// What a call through the slot of `symbol` reaches now.
    pub fn call(&mut self, _symbol: &str) -> SlotCall {
        harness::not_supported("P4")
    }

    /// Whether the constant data of `symbol` as `revision` built it is mapped in the program.
    pub fn constant_mapped(&self, _symbol: &str, _revision: u32) -> bool {
        harness::not_supported("P4")
    }

    pub fn revisions(&self) -> Revisions {
        harness::not_supported("P4")
    }

    /// The paths of the crash reports the program wrote, R-208, in order.
    pub fn crash_reports(&self) -> &[PathBuf] {
        harness::not_supported("P10")
    }

    /// The crash report at `path`, one of `crash_reports`, read back.
    pub fn crash_report(&self, _path: &Path) -> CrashReport {
        harness::not_supported("P10")
    }

    /// Every event the session wrote, in order.
    pub fn events(&self) -> &[WatchEvent] {
        harness::not_supported("P4")
    }

    /// Runs `nya` over `arguments`, the command line without the program name, on the session's platform against the
    /// watched program, the session answering it, and gives its exit code; its output goes to the platform's console.
    pub fn command(&mut self, _arguments: &[String]) -> u8 {
        harness::not_supported("P4")
    }
}

/// Where a run writes: events, diagnostics among them, to standard output, usage errors and other messages to
/// standard error. What the program under `nya run` wrote may end inside a line; `nya`'s next own bytes on that stream
/// then start a new one, R-336.
struct Output<'console> {
    format: Format,
    console: &'console dyn Console,
    invariants: &'console Arc<Invariants>,
    counts: Counts,
    /// Whether the program's last bytes on standard output, and on standard error, ended no line.
    output_line_open: Cell<bool>,
    error_line_open: Cell<bool>,
}

impl<'console> Output<'console> {
    /// The output in the form asked for, else the one R-336 gives `platform`'s console, adding what is counted to `counts`.
    fn new(format: Option<Format>, platform: &'console Platform, counts: Counts) -> Self {
        let console = platform.console.as_ref();
        Self {
            format: format.unwrap_or_else(|| format_default(console)),
            console,
            invariants: &platform.invariants,
            counts,
            output_line_open: Cell::new(false),
            error_line_open: Cell::new(false),
        }
    }

    fn event(&self, event: &Event) {
        self.text_write(&event.render(self.format));
    }

    /// Writes an event's text, on a new line where the program under `nya run` left one open.
    fn text_write(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.output_line_open.take() {
            self.console.output_write(b"\n");
        }
        self.console.output_write(text.as_bytes());
    }

    /// Writes a diagnostic and counts it.
    fn diagnostic(&self, diagnostic: &Diagnostic, files: &[SourceView<'_>]) {
        diagnostics_report(std::slice::from_ref(diagnostic), files, self);
    }

    fn diagnostic_style(&self) -> DiagnosticStyle {
        DiagnosticStyle {
            format: self.format,
            is_terminal: self.console.output_is_terminal(),
            invariants: Arc::clone(self.invariants),
        }
    }

    /// Writes diagnostics, counts them and returns the exit code they give: 1 on an error, R-337.
    fn diagnostics_write(&self, written: &DiagnosticText) -> u8 {
        if written.errors > 0 {
            self.counts.add("errors", written.errors);
        }
        if written.warnings > 0 {
            self.counts.add("warnings", written.warnings);
        }
        self.text_write(&written.text);
        if written.errors > 0 { EXIT_PROGRAM } else { EXIT_SUCCESS }
    }

    /// What the program under `nya run` wrote to `stream`: an `output` event under `json`, else its bytes untouched on
    /// the same stream of `nya`'s own.
    fn program(&self, stream: ProcessStream, bytes: &[u8]) {
        let line_open = bytes.last().is_some_and(|byte| *byte != b'\n');
        match (self.format, stream) {
            (Format::Json, ProcessStream::Output) => self.event(&output_event("stdout", bytes)),
            (Format::Json, ProcessStream::Error) => self.event(&output_event("stderr", bytes)),
            (Format::Short | Format::Human, ProcessStream::Output) => {
                self.console.output_write(bytes);
                self.output_line_open.set(line_open);
            }
            (Format::Short | Format::Human, ProcessStream::Error) => {
                self.console.error_write(bytes);
                self.error_line_open.set(line_open);
            }
        }
    }

    /// The streams that the program under `nya run` writes itself, by `ProcessStream`: under `short` and `human` each
    /// that is a terminal.
    fn streams_own(&self) -> [bool; 2] {
        if self.format == Format::Json {
            return [false; 2];
        }
        [self.console.output_is_terminal(), self.console.error_is_terminal()]
    }

    /// The program wrote its own streams, and nobody saw whether it ended its last line, so the next message begins a
    /// line of its own.
    fn own_streams_written(&self) {
        let [is_output_own, is_error_own] = self.streams_own();
        self.output_line_open.set(self.output_line_open.get() || is_output_own);
        self.error_line_open.set(self.error_line_open.get() || is_error_own);
    }

    fn error(&self, message: &str) {
        let line_start = if self.error_line_open.take() { "\n" } else { "" };
        self.console.error_write(format!("{line_start}{message}\n").as_bytes());
    }

    /// A path the command line names that nothing stands at, with the directory a relative one is read from.
    fn path_missing(&self, command: &str, path: &str, platform: &Platform) {
        let place = match platform.environment.current_directory() {
            Ok(current) if Path::new(path).is_relative() => format!(": it is read from `{}`", current.display()),
            _ => String::new(),
        };
        self.error(&format!("nya {command}: `{path}` does not exist{place}"));
    }

    /// The compiler's own fault, Failure modes 9: what failed, its report, the line that replays it and where to send
    /// them.
    fn internal_error(&self, name: &str, message: &str, report: &Path, replay: &str) {
        let report = report.display();
        self.error(&format!(
            "{name}: internal error: {message}\nthe crash report: {report}\nreplay: nya {replay}\n\
             send both to {ISSUES_URL}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use backend::ir::Module;

    use super::*;

    #[test]
    fn summary_renders_three_forms_from_one_schema() {
        let counted = Counted { counts: vec![("errors", 1), ("warnings", 0)], database: None };
        let summary = summary_event(Some("check"), EXIT_PROGRAM, &counted, 7);
        let json: Value = serde_json::from_str(&summary.render(Format::Json)).expect("one JSON line");
        assert_eq!(json["nya"], 1);
        assert_eq!(json["event"], "summary");
        assert_eq!(json["command"], "check");
        assert_eq!(json["exit_code"], 1);
        assert_eq!(json["counts"]["errors"], 1);
        assert_eq!(json["time_ms"], 7);
        assert!(json["trust"].is_object());
        assert_eq!(summary.render(Format::Short), "check: errors 1\n");
        assert_eq!(summary.render(Format::Human), "check: errors 1\n");
        assert_eq!(summary_event(Some("version"), EXIT_SUCCESS, &Counted::default(), 0).render(Format::Human), "");
    }

    #[test]
    fn version_event_carries_the_build_metadata() {
        let build = BuildMetadata { commit: "0123", dirty: false, built: "2026-12-23T08:26:40Z", mode: "release" };
        let version = build.event();
        assert_eq!(version.short, "nya commit 0123 dirty false built 2026-12-23T08:26:40Z mode release\n");
        let json: Value = serde_json::from_str(&version.render(Format::Json)).expect("one JSON line");
        assert_eq!(json["commit"], build.commit);
        assert_eq!(json["dirty"], build.dirty);
        assert_eq!(json["built"], build.built);
        assert_eq!(json["mode"], build.mode);
    }

    #[test]
    fn dump_event_names_its_stage() {
        let mut fields = Map::new();
        fields.insert("index".to_owned(), 0.into());
        let dump = dump_event("tokens", fields, "0 eof 0..0 \"\"");
        let json: Value = serde_json::from_str(&dump.render(Format::Json)).expect("one JSON line");
        assert_eq!(json["event"], "dump");
        assert_eq!(json["stage"], "tokens");
        assert_eq!(dump.render(Format::Short), "0 eof 0..0 \"\"\n");
    }

    #[test]
    fn summary_of_a_line_without_command_names_null() {
        let json: Value =
            serde_json::from_str(&summary_event(None, EXIT_USAGE, &Counted::default(), 0).render(Format::Json))
                .expect("one JSON line");
        assert!(json["command"].is_null());
        assert_eq!(json["exit_code"], 2);
    }

    #[test]
    fn format_requested_reads_the_line_before_its_program_arguments() {
        let line = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<String>>();
        assert_eq!(format_requested(&line(&["check", "-frobnicate", "1", "-format", "json"])), Some(Format::Json));
        assert_eq!(format_requested(&line(&["check", "-/format", "short"])), None);
        assert_eq!(format_requested(&line(&["check", "-/format", "short", "-format", "json"])), Some(Format::Json));
        assert_eq!(format_requested(&line(&["run", "--", "-format", "json"])), None);
        assert_eq!(format_requested(&line(&["check", "-format", "pretty"])), None);
    }

    #[test]
    fn replay_line_quotes_words_a_shell_would_split() {
        let line = ["check", "/project/my file.nl", "-compiler_fault", "it's", "-format", "json"].map(str::to_owned);
        assert_eq!(
            replay_line(&line, Some(Seed(9))),
            "check '/project/my file.nl' -compiler_fault 'it'\\''s' -format json -compiler_seed 9"
        );
        assert_eq!(replay_line(&["check".to_owned(), String::new()], None), "check ''");
        assert_eq!(shell_quote("a;b$c"), "'a;b$c'");
    }

    #[test]
    fn format_parse_reads_every_form() {
        for (text, format) in [("human", Format::Human), ("short", Format::Short), ("json", Format::Json)] {
            assert_eq!(Format::parse(text), Some(format));
            assert!(commands::FORMATS.contains(&text));
        }
        assert_eq!(Format::parse("pretty"), None);
    }

    #[test]
    #[should_panic(expected = "code generation of module `main`: ")]
    fn a_module_llvm_fails_on_is_the_compilers_own_crash() {
        let mut options = CodegenOptions::host();
        options.target.triple = "no-such-target".to_owned();
        let module =
            Module { name: "main".to_owned(), symbols: Default::default(), functions: Vec::new(), entry: None };
        let results = modules_generate(&ThreadExecutor::new(1), vec![Arc::new(module)], &options);
        assert!(matches!(results.as_slice(), [Err(CodegenError::Native { .. })]), "{results:?}");
        objects_or_crash(results);
    }
}
