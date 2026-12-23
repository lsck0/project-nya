//! The `nya` command: `cli::run` over the platform of `harness::sim`, which `main.rs`, `nya-sim` and the tests call,
//! COMPILER_SPEC, Source layout. Every run parses its line, builds its executor, and runs its command inside the crash
//! funnel and a trace session; its output is one schema of events rendered in the three forms of R-336.

pub mod commands;
mod fix_command;
mod format_command;
pub mod queries;

use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use backend::codegen_llvm::{CodegenError, CodegenOptions, modules_generate};
use backend::ir::Module;
use backend::link::executable_link;
use backend::lower;

use frontend::database::{Database, SourceFile, SourceText};
use frontend::diagnostic::{Diagnostic, FileId, LineIndex, Severity, SourceView, Span, diagnostic_event, span_json};
pub use frontend::diagnostic::{Event, Format, JSON_VERSION};
use frontend::format::{self, Refusal};
use frontend::loader::{self, Layout, Loaded};
use frontend::query::names_dump;
use frontend::syntax::SyntaxTree;
use harness::crash::{self, Crash, CrashContext};
use harness::jobs::{Executor, SimulatedExecutor, THREAD_COUNT_MAX, ThreadExecutor};
use harness::log::Level;
use harness::sim::{Console, Platform, ProcessCommand, Seed};
use harness::trace::{self, SessionOptions};
use serde_json::{Map, Value, json};

use crate::commands::{Invocation, Parsed, Usage};

/// The exit codes of R-337.
pub const EXIT_SUCCESS: u8 = 0;
pub const EXIT_PROGRAM: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_ENVIRONMENT: u8 = 3;
pub const EXIT_INTERNAL: u8 = 4;

/// The checkout's `std/`, which `build.rs` records, where the toolchain's `std/` is when no `std/` stands beside the
/// executable, PROJECT_SPEC, Week 4.
pub const STD_CHECKOUT: &str = env!("NYA_STD_CHECKOUT");

/// The log level without `-compiler_log` or `NYA_COMPILER_LOG`.
pub const LOG_LEVEL_DEFAULT: Level = Level::Info;

/// The metadata `build.rs` records, R-010.
pub struct BuildMetadata {
    pub commit: &'static str,
    pub dirty: bool,
    /// The build's time, RFC 3339 in UTC, from `SOURCE_DATE_EPOCH` or the commit's time.
    pub built: &'static str,
    /// Cargo's profile.
    pub mode: &'static str,
}

pub const BUILD: BuildMetadata = BuildMetadata {
    commit: env!("NYA_BUILD_COMMIT"),
    dirty: matches!(env!("NYA_BUILD_DIRTY").as_bytes(), b"true"),
    built: env!("NYA_BUILD_TIMESTAMP"),
    mode: env!("NYA_BUILD_MODE"),
};

/// `nya version`'s line, which the crash report names too.
pub fn version_line() -> String {
    format!("nya commit {} dirty {} built {} mode {}", BUILD.commit, BUILD.dirty, BUILD.built, BUILD.mode)
}

/// Runs one command line, without the program name, and returns its exit code, R-337.
pub fn run(arguments: &[String], platform: &Platform) -> u8 {
    crash::hook_install();
    let started_ns = platform.clock.now_ns();
    let invocation = match commands::parse(arguments, platform.environment.as_ref()) {
        Ok(Parsed::Help(text)) => {
            platform.console.output_write(text.as_bytes());
            return EXIT_SUCCESS;
        }
        Ok(Parsed::Run(invocation)) => invocation,
        Err(Usage(message)) => {
            let format = format_requested(arguments).unwrap_or(format_default(platform.console.as_ref()));
            let output = Output { format, console: platform.console.as_ref() };
            output.error(&message);
            let command = arguments.first().and_then(|name| commands::command_find(name)).map(|command| command.name);
            let time_ms = platform.clock.now_ns().saturating_sub(started_ns) / 1_000_000;
            output.event(&summary_event(command, &Outcome::exit(EXIT_USAGE), time_ms));
            return EXIT_USAGE;
        }
    };
    let format = invocation.text("format").and_then(Format::parse).unwrap_or(format_default(platform.console.as_ref()));
    let output = Output { format, console: platform.console.as_ref() };
    let outcome = invocation_run(&invocation, arguments, platform, &output);
    let time_ms = platform.clock.now_ns().saturating_sub(started_ns) / 1_000_000;
    output.event(&summary_event(Some(invocation.command.name), &outcome, time_ms));
    outcome.exit_code
}

/// `nya lsp`'s server, R-005, over `connection` on `platform`, returning its exit code, R-337, once the client sends
/// `exit`: `nya lsp` serves stdio's connection, the tests `lsp_server::Connection::memory()`'s, in process,
/// COMPILER_SPEC, LSP and the tool surface. On a simulated platform it schedules its jobs on the `SimulatedExecutor` of
/// the platform's seed, as `run` does, so a seeded session replays.
pub fn language_server(_connection: lsp_server::Connection, _platform: &Platform) -> u8 {
    harness::not_supported("P2")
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

/// What a command ended with: its exit code, the counts its summary names and, for a command that answers from a
/// database, whether that was a server's, `attached`, or its own, `cold`, R-351.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Outcome {
    pub exit_code: u8,
    pub counts: Vec<(&'static str, u64)>,
    pub database: Option<&'static str>,
}

impl Outcome {
    pub fn exit(exit_code: u8) -> Self {
        Self { exit_code, ..Self::default() }
    }
}

/// Builds the executor and runs the command inside a trace session and the crash funnel, then writes the trace.
fn invocation_run(invocation: &Invocation, arguments: &[String], platform: &Platform, output: &Output<'_>) -> Outcome {
    let name = invocation.command.name;
    let seed_given = invocation.number("compiler_seed").map(Seed);
    if let Some(seed) = seed_given {
        platform.fault_points_reseed(seed);
    }
    let seed = seed_given.unwrap_or(platform.seed);
    let executor = match executor_build(invocation, platform, seed) {
        Ok(executor) => executor,
        Err(error) => {
            output.error(&format!("nya {name}: the executor's worker threads cannot start: {error}"));
            return Outcome::exit(EXIT_ENVIRONMENT);
        }
    };
    let current = match platform.environment.current_directory() {
        Ok(current) => current,
        Err(error) => {
            output.error(&format!("nya {name}: the current directory cannot be read: {error}"));
            return Outcome::exit(EXIT_ENVIRONMENT);
        }
    };
    let target = target_find(invocation, platform, &current);
    let root = match &target {
        Target::File { project, .. } => project.clone(),
        _ => current,
    };
    let context = CrashContext { compiler_version: version_line(), command: arguments.to_vec(), seed, root };
    let session = trace::session_begin(SessionOptions {
        clock: platform.clock.clone(),
        fault_probe: invocation.text("compiler_fault").map(str::to_owned),
        log_level: invocation.log_level().unwrap_or(LOG_LEVEL_DEFAULT),
    });
    let result = crash::catch(
        &context,
        platform,
        AssertUnwindSafe(|| command_run(invocation, &target, platform, executor.as_ref(), output)),
    );
    let trace = session.end();
    let mut outcome = match result {
        Ok(outcome) => outcome,
        Err(Crash::NotSupported(phase)) => {
            output.error(&format!("nya {name}: not supported yet: {phase}"));
            Outcome::exit(EXIT_USAGE)
        }
        Err(Crash::Internal { message, report }) => {
            let replay = replay_line(arguments, seed_given.is_none().then_some(seed));
            output.error(&format!(
                "nya {name}: internal error: {message}\nthe crash report: {}\nreplay: nya {replay}",
                report.display()
            ));
            Outcome::exit(EXIT_INTERNAL)
        }
    };
    if let Some(path) = invocation.text("compiler_trace")
        && let Err(error) = platform.files.write(Path::new(path), trace.chrome_json().as_bytes())
    {
        output.error(&format!("nya {name}: the trace {path} was not written: {error}"));
        if outcome.exit_code == EXIT_SUCCESS {
            outcome.exit_code = EXIT_ENVIRONMENT;
        }
    }
    outcome
}

/// The `SimulatedExecutor` from `-compiler_seed`, else from the platform's seed on a simulated platform, else a
/// `ThreadExecutor` of `-compiler_threads` workers, by default the environment's thread count up to
/// `THREAD_COUNT_MAX`.
fn executor_build(invocation: &Invocation, platform: &Platform, seed: Seed) -> io::Result<Box<dyn Executor>> {
    if invocation.number("compiler_seed").is_some() || platform.simulated {
        return Ok(Box::new(SimulatedExecutor::with_clock(seed, platform.clock.clone())));
    }
    let threads = match invocation.number("compiler_threads") {
        Some(threads) => usize::try_from(threads).unwrap_or(usize::MAX),
        None => platform.environment.thread_count().min(THREAD_COUNT_MAX),
    };
    Ok(Box::new(ThreadExecutor::try_new(threads)?))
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
        "check" | "build" | "run" => &["tokens", "syntax", "format", "load", "fold", "check", "names", "codegen"],
        "format" => &["tokens", "syntax", "format"],
        _ => &[],
    }
}

/// What a run's first positional, or `nya query`'s `-at`, names, found once for both the crash context's
/// root and the command.
enum Target {
    Nothing,
    Missing,
    Directory,
    /// A single file: its project root, its directory made absolute, and its path from there, R-021.
    File {
        project: PathBuf,
        root: PathBuf,
    },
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
            let (project, root) = loader::project_root(path, current);
            Target::File { project, root }
        }
    }
}

fn command_run(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> Outcome {
    let name = invocation.command.name;
    harness::log!(Level::Info, "cli.command", text = name);
    if let Some(phase) = invocation.phase_needed() {
        harness::not_supported(phase);
    }
    if let Some(stage) = invocation.text("compiler_dump")
        && !dump_stages(name).contains(&stage)
    {
        output.error(&format!("nya {name}: runs no stage `{stage}` to dump"));
        return Outcome::exit(EXIT_USAGE);
    }
    match name {
        "check" => check(invocation, target, platform, executor, output).0,
        "build" => build(invocation, target, platform, executor, output, false),
        "run" => build(invocation, target, platform, executor, output, true),
        "format" => format_command::format(invocation, platform, executor, output),
        "fix" => fix_command::fix(invocation, target, platform, executor, output),
        "query" => queries::query(invocation, target, platform, executor, output),
        "version" => {
            let _span = harness::probe!("version");
            output.event(&version_event());
            Outcome::exit(EXIT_SUCCESS)
        }
        _ => panic!("nya {name} has landed in the command table and has no body in `command_run`"),
    }
}

/// `nya check <file>`: loads the file and every file its imports reach, checks every declaration, then reports each
/// file's diagnostics in path order, its own, its imports' and the checker's, R-380, and lowers every function of a
/// program that checked. `-compiler_dump format` also lays
/// each file out as `nya format` would, writing nothing; `check` dumps each declaration's signature, and `codegen`
/// each lowered function's instructions. The load is returned beside the outcome for `build`.
fn check(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> (Outcome, Option<(Loaded, PathBuf)>) {
    let _span = harness::probe!("check");
    let name = invocation.command.name;
    let (project, root) = match target {
        Target::Nothing | Target::Directory => harness::not_supported("P5"),
        Target::Missing => {
            let path_text = invocation.positionals.first().map_or("", String::as_str);
            output.error(&format!("nya {name}: `{path_text}` does not exist"));
            return (Outcome::exit(EXIT_USAGE), None);
        }
        Target::File { project, root } => (project.clone(), root),
    };
    let layout = Layout { std: loader::std_directory(platform, Path::new(STD_CHECKOUT)), project };
    let mut loaded = loader::load(platform, executor, layout, root);
    loaded.database.code_hasher_install(lower::function_hash);
    match invocation.text("compiler_dump") {
        Some(stage @ ("tokens" | "syntax" | "format")) => trees_dump(&loaded, stage, output),
        Some("load") => load_dump(&loaded, output),
        Some("fold") => fold_dump(&loaded, output),
        _ => {}
    }
    let mut outcome = Outcome { counts: vec![("errors", 0), ("warnings", 0)], ..Outcome::exit(EXIT_SUCCESS) };
    for &file in loaded.database.files() {
        let diagnostics = program_diagnostics(&loaded, file);
        if !diagnostics.is_empty() {
            outcome = outcomes_join(outcome, file_report(&loaded.database, file, &diagnostics, output));
        }
    }
    let declarations = loaded.database.check_count();
    harness::log!(Level::Debug, "check.program", declarations, outcome.counts[0].1);
    if outcome.exit_code == EXIT_SUCCESS {
        loaded.database.functions_lower();
        for &file in loaded.database.files() {
            let diagnostics = loaded.database.file_code_diagnostics(file);
            if !diagnostics.is_empty() {
                outcome = outcomes_join(outcome, file_report(&loaded.database, file, &diagnostics, output));
            }
        }
    }
    match invocation.text("compiler_dump") {
        Some("check") => check_dump(&loaded, output),
        Some(stage @ "names") => {
            for (fields, line) in names_dump(&loaded) {
                output.event(&dump_event(stage, fields, &line));
            }
        }
        Some("codegen") if outcome.exit_code == EXIT_SUCCESS => {
            for module in modules_lower(&loaded, root) {
                for item in module.items() {
                    output.event(&dump_event("codegen", item.fields(), &item.line()));
                }
            }
        }
        _ => {}
    }
    let root = root.clone();
    (outcome, Some((loaded, root)))
}

/// Every diagnostic of a loaded file, its own, its imports' and the checker's, in position order.
fn program_diagnostics(loaded: &Loaded, file: SourceFile) -> Vec<Diagnostic> {
    let mut diagnostics = loaded.diagnostics(file);
    diagnostics.extend(loaded.database.file_check_diagnostics(file));
    diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
    diagnostics
}

/// Reports diagnostics of one file of the program.
fn file_report(database: &Database, file: SourceFile, diagnostics: &[Diagnostic], output: &Output<'_>) -> Outcome {
    let path = database.path(file).to_string_lossy();
    let source = database.text(file).bytes();
    let lines = LineIndex::new(source);
    diagnostics_report(diagnostics, &[SourceView { path: &path, source, lines: &lines }], output)
}

/// `-compiler_dump check`: one event per declaration of every file that checks, in load order, with its signature, a
/// declared type's layout and its body's rows.
fn check_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let path = database.path(file).to_string_lossy().into_owned();
        for &declaration in &database.file_summary(file).declarations {
            let (mut fields, line) = database.declaration_item(declaration);
            fields.insert("path".to_owned(), path.clone().into());
            output.event(&dump_event("check", fields, &format!("{path} {line}")));
        }
    }
}

/// One module per file that declares a function to lower, in load order, its functions in source order; the root
/// file's module carries the entry, its `main`. Each function's `function_code` is asked first, so the trace counts
/// the query the build loop keys on, COMPILER_SPEC, Salsa.
fn modules_lower(loaded: &Loaded, root: &Path) -> Vec<Arc<Module>> {
    let database = &loaded.database;
    let mut modules = Vec::new();
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let mut inputs = Vec::new();
        let mut starts = Vec::new();
        let mut entry = None;
        for &declaration in &database.file_summary(file).declarations {
            if database.function_code(declaration).is_none() {
                continue;
            }
            let Some(input) = database.function_input(declaration) else { continue };
            let returns_void = database.declaration_signature(declaration).function().is_some_and(|function| {
                function.result.as_named(database).is_some_and(|result| Some(result) == database.language_items().void)
            });
            let is_main = database.declaration_key(declaration).name == ROOT_FUNCTION
                && input.parameters.is_empty()
                && returns_void;
            if database.path(file) == root && is_main && entry.is_none() {
                entry = Some(inputs.len() as u32);
            }
            inputs.push(input);
            starts.push(database.declaration_start(declaration).expect("a lowered declaration stands in its file"));
        }
        if inputs.is_empty() {
            continue;
        }
        let name = database.scope_path(file).replace('.', "-");
        let mut module = lower::module_lower(&name, &inputs, entry);
        let lines = LineIndex::new(database.text(file).bytes());
        lower::module_sites_place(&mut module, &database.path(file).to_string_lossy(), |function, offset| {
            let position = lines.position(starts[function] + offset);
            (position.line, position.column)
        });
        modules.push(Arc::new(module));
    }
    modules
}

/// Held by each `build` and `run` of this process while it links, so one thread never rewrites an object in
/// `out/cache` another thread's linker reads; the executable needs no lock, since each link writes a path of its own
/// and renames it onto `out/bin/<stem>` in one step. The load, check, lowering, code generation and the run hold no
/// lock, and another process's build of the same project is not ordered against it.
static OUT_WRITER: Mutex<()> = Mutex::new(());

/// The function the root file's module enters, until the `root` item lands at P5.
const ROOT_FUNCTION: &str = "main";
/// Where a build writes its objects and its executable, under the project root, R-021.
const OBJECT_DIRECTORY: &str = "out/cache";
const EXECUTABLE_DIRECTORY: &str = "out/bin";

/// `nya build <file>`, and `nya run <file>` when `run`: checks the program, then lowers each file to a module,
/// generates each through `jobs::map`, links `out/bin/<root stem>` and, for `run`, runs it.
fn build(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
    run: bool,
) -> Outcome {
    let _span = harness::probe!("build");
    let name = invocation.command.name;
    let (outcome, loaded) = check(invocation, target, platform, executor, output);
    let Some((loaded, root)) = loaded.filter(|_| outcome.exit_code == EXIT_SUCCESS) else { return outcome };
    let modules = modules_lower(&loaded, &root);
    if !modules.iter().any(|module| module.entry.is_some()) {
        return entry_missing_report(&loaded, &root, outcome, output);
    }
    let mut objects = Vec::with_capacity(modules.len());
    for result in modules_generate(executor, modules, &CodegenOptions::host()) {
        match result {
            Ok(object) => objects.push(object),
            // A job that panicked is a crash of the compiler, exit 4 with its report and replay line, R-337.
            Err(CodegenError::Crashed(record)) => crash::panic_resume(record),
            // LLVM failing on the module is the environment's, exit 3; a module the verifier refuses is the compiler's
            // own fault, exit 4, R-337.
            Err(error) => {
                output.error(&format!("nya {name}: {error}"));
                let failed = Outcome { counts: vec![("errors", 1), ("warnings", 0)], ..Outcome::default() };
                let exit_code = match error {
                    CodegenError::Native { .. } => EXIT_ENVIRONMENT,
                    CodegenError::Invalid(_) | CodegenError::Crashed(_) => EXIT_INTERNAL,
                };
                return outcomes_join(outcome, Outcome { exit_code, ..failed });
            }
        }
    }
    let project = &loaded.database.layout().project;
    let stem = root.file_stem().map_or("main".into(), |stem| stem.to_string_lossy().into_owned());
    let executable = project.join(EXECUTABLE_DIRECTORY).join(stem);
    let linked = {
        let _out = OUT_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
        executable_link(platform, &objects, &project.join(OBJECT_DIRECTORY), &executable)
    };
    if let Err(error) = linked {
        output.error(&format!("nya {name}: {error}"));
        let failed = Outcome { counts: vec![("errors", 1), ("warnings", 0)], ..Outcome::exit(EXIT_ENVIRONMENT) };
        return outcomes_join(outcome, failed);
    }
    if run { program_run(invocation, &executable, platform, output) } else { outcome }
}

/// A root file without `main`: its one N0021 error, written and counted into `outcome`, R-337, R-380.
fn entry_missing_report(loaded: &Loaded, root: &Path, outcome: Outcome, output: &Output<'_>) -> Outcome {
    let file = loaded.database.file(root).expect("the root file that checked is loaded");
    let path = root.to_string_lossy();
    let source = loaded.database.text(file).bytes();
    let lines = LineIndex::new(source);
    let views = [SourceView { path: &path, source, lines: &lines }];
    let reported = diagnostics_report(&[Diagnostic::entry_missing(FileId(0), &path)], &views, output);
    outcomes_join(outcome, reported)
}

/// One outcome of two: the higher exit code and each count summed.
fn outcomes_join(mut outcome: Outcome, other: Outcome) -> Outcome {
    outcome.exit_code = outcome.exit_code.max(other.exit_code);
    for (total, (_, count)) in outcome.counts.iter_mut().zip(other.counts) {
        total.1 += count;
    }
    outcome
}

/// `nya run`'s second half: runs the executable with the program's arguments, writes its standard output and error
/// as one `output` event each, R-336, and exits with its exit code, R-337.
fn program_run(invocation: &Invocation, executable: &Path, platform: &Platform, output: &Output<'_>) -> Outcome {
    let _span = harness::probe!("run");
    let command = ProcessCommand {
        program: executable.to_path_buf(),
        arguments: invocation.program_arguments.clone(),
        directory: None,
        environment: Vec::new(),
    };
    let ran = match platform.processes.run(&command) {
        Ok(ran) => ran,
        Err(error) => {
            output.error(&format!("nya run: `{}` did not start: {error}", executable.display()));
            return Outcome::exit(EXIT_ENVIRONMENT);
        }
    };
    for (stream, bytes) in [("stdout", &ran.stdout), ("stderr", &ran.stderr)] {
        if !bytes.is_empty() {
            output.event(&output_event(stream, bytes));
        }
    }
    match ran.code {
        Some(code) => Outcome::exit(u8::try_from(code).unwrap_or(EXIT_PROGRAM)),
        None => {
            output.error(&format!("nya run: `{}` was ended by a signal", executable.display()));
            Outcome::exit(EXIT_PROGRAM)
        }
    }
}

/// What a program wrote to one stream, R-336: under `short` and `human` its bytes as written.
pub fn output_event(stream: &str, bytes: &[u8]) -> Event {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut fields = Map::new();
    fields.insert("stream".to_owned(), stream.into());
    fields.insert("text".to_owned(), text.clone().into());
    Event { kind: "output", fields, short: text.clone(), human: text }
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
/// declarations and imports.
fn load_dump(loaded: &Loaded, output: &Output<'_>) {
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let summary = database.file_summary(file);
        let (status, bytes) = match database.text(file) {
            SourceText::Read(bytes) => ("read", bytes.len()),
            SourceText::Failed(_) => ("failed", 0),
        };
        let declarations: Vec<Value> = summary
            .entries
            .iter()
            .map(|entry| {
                let name = summary.text_of(entry.name);
                json!({ "name": name, "kind": entry.kind.name(), "ordinal": entry.ordinal })
            })
            .collect();
        let imports: Vec<Value> = summary.imports.iter().map(|import| summary.import_path(import).into()).collect();
        let path = database.path(file).to_string_lossy().into_owned();
        let line = format!(
            "{path} round {} {status} bytes {bytes} scope {} declarations {} imports {}",
            loaded_file.round,
            summary.scope_name(),
            declarations.len(),
            imports.len()
        );
        let mut fields = Map::new();
        fields.insert("path".to_owned(), path.into());
        fields.insert("round".to_owned(), loaded_file.round.into());
        fields.insert("status".to_owned(), status.into());
        fields.insert("bytes".to_owned(), bytes.into());
        fields.insert("scope".to_owned(), summary.scope_name().into());
        fields.insert("declarations".to_owned(), Value::Array(declarations));
        fields.insert("imports".to_owned(), Value::Array(imports));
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

/// Writes every diagnostic and returns the outcome they give: exit 1 on an error, R-337.
fn diagnostics_report(diagnostics: &[Diagnostic], files: &[SourceView<'_>], output: &Output<'_>) -> Outcome {
    for diagnostic in diagnostics {
        output.diagnostic(diagnostic, files);
    }
    let count = |severity: Severity| diagnostics.iter().filter(|diagnostic| diagnostic.severity == severity).count();
    let errors = count(Severity::Error) as u64;
    let warnings = count(Severity::Warning) as u64;
    let exit_code = if errors > 0 { EXIT_PROGRAM } else { EXIT_SUCCESS };
    Outcome { counts: vec![("errors", errors), ("warnings", warnings)], ..Outcome::exit(exit_code) }
}

// ----------------------------------------------------------------------------------------------------------- output

/// `human` on a terminal and `short` otherwise, R-336.
fn format_default(console: &dyn Console) -> Format {
    if console.output_is_terminal() { Format::Human } else { Format::Short }
}

/// The form a line that did not parse asks for: the value after its first `-format`, before any `--`.
fn format_requested(arguments: &[String]) -> Option<Format> {
    let words: Vec<&str> = arguments.iter().map(String::as_str).take_while(|word| *word != "--").collect();
    words.windows(2).find(|pair| matches!(pair[0], "-format" | "-/format")).and_then(|pair| Format::parse(pair[1]))
}

/// One item of a stage's data, R-378.
pub fn dump_event(stage: &str, mut fields: Map<String, Value>, line: &str) -> Event {
    fields.insert("stage".to_owned(), stage.into());
    Event::new("dump", fields, line)
}

/// The build metadata, R-010.
pub fn version_event() -> Event {
    let mut fields = Map::new();
    fields.insert("commit".to_owned(), BUILD.commit.into());
    fields.insert("dirty".to_owned(), BUILD.dirty.into());
    fields.insert("built".to_owned(), BUILD.built.into());
    fields.insert("mode".to_owned(), BUILD.mode.into());
    Event::new("version", fields, &version_line())
}

/// The last event of every run: its command, `null` for a line naming none, exit code, counts, time and the trust
/// section of R-341, empty until P5 brings the kinds it counts, and `database` where the outcome has one. Its line lists
/// the counts that are not zero.
pub fn summary_event(command: Option<&str>, outcome: &Outcome, time_ms: u64) -> Event {
    let counts: Map<String, Value> =
        outcome.counts.iter().map(|(name, count)| ((*name).to_owned(), (*count).into())).collect();
    let mut fields = Map::new();
    fields.insert("command".to_owned(), command.into());
    fields.insert("exit_code".to_owned(), outcome.exit_code.into());
    fields.insert("counts".to_owned(), Value::Object(counts));
    fields.insert("time_ms".to_owned(), time_ms.into());
    fields.insert("trust".to_owned(), json!({}));
    let mut shown: Vec<String> =
        outcome.counts.iter().filter(|(_, count)| *count > 0).map(|(name, count)| format!("{name} {count}")).collect();
    if let Some(database) = outcome.database {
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
/// standard error.
struct Output<'console> {
    format: Format,
    console: &'console dyn Console,
}

impl Output<'_> {
    fn event(&self, event: &Event) {
        self.console.output_write(event.render(self.format).as_bytes());
    }

    fn diagnostic(&self, diagnostic: &Diagnostic, files: &[SourceView<'_>]) {
        self.event(&diagnostic_event(diagnostic, files));
    }

    fn error(&self, message: &str) {
        self.console.error_write(format!("{message}\n").as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> Outcome {
        Outcome { counts: vec![("errors", 1), ("warnings", 0)], ..Outcome::exit(EXIT_PROGRAM) }
    }

    #[test]
    fn summary_renders_three_forms_from_one_schema() {
        let summary = summary_event(Some("check"), &outcome(), 7);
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
        assert_eq!(summary_event(Some("version"), &Outcome::exit(EXIT_SUCCESS), 0).render(Format::Human), "");
    }

    #[test]
    fn version_event_carries_the_build_metadata() {
        let version = version_event();
        assert!(version.short.starts_with(&format!("nya commit {} dirty ", BUILD.commit)));
        let json: Value = serde_json::from_str(&version.render(Format::Json)).expect("one JSON line");
        assert_eq!(json["commit"], BUILD.commit);
        assert_eq!(json["dirty"], BUILD.dirty);
        assert_eq!(json["mode"], BUILD.mode);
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
            serde_json::from_str(&summary_event(None, &Outcome::exit(EXIT_USAGE), 0).render(Format::Json))
                .expect("one JSON line");
        assert!(json["command"].is_null());
        assert_eq!(json["exit_code"], 2);
    }

    #[test]
    fn format_requested_reads_the_line_before_its_program_arguments() {
        let line = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<String>>();
        assert_eq!(format_requested(&line(&["check", "-frobnicate", "1", "-format", "json"])), Some(Format::Json));
        assert_eq!(format_requested(&line(&["check", "-/format", "short"])), Some(Format::Short));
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
    fn build_metadata_is_recorded() {
        assert!(BUILD.commit.len() == 40 && BUILD.commit.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(BUILD.built.ends_with('Z'), "{}", BUILD.built);
        assert!(!BUILD.mode.is_empty());
    }
}
