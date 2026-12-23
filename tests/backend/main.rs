//! The backend's tests, one part per source file of `crates/backend`, and the LLVM facade of `crates/nya_native` through
//! them; its signal handler is tested in `tests/cli/executable.rs`. Hello's IR and the IR generator are
//! `fuzz::generate_ir`'s, shared with the bench; a test that builds and runs a nya program drives `cli::run` on the real
//! platform, as a single file or as a project with its `build.nl`.

mod bind;
mod c_abi;
mod c_import;
mod clang;
mod codegen_llvm;
mod codegen_spirv;
#[path = "../device.rs"]
mod device;
mod hot;
mod ir;
#[path = "../lines.rs"]
mod lines;
mod link;
mod lower;
mod macro_native;
mod trap_report;
#[path = "../../benches/watch_session.rs"]
mod watch_session;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, Object, module_generate};
use backend::ir::{FunctionBuilder, Module, SymbolKind, Symbols, Type, Value};
use backend::link::{Libraries, executable_link};
use harness::sim::{Platform, ProcessCommand, ProcessOutput, SimulatedConsole};

pub const HELLO_OUTPUT: &[u8] = b"hello, world\n";
/// Where the tests that link write, under the build's own directory.
pub const BUILD_DIRECTORY: &str = "target/backend_tests";

/// A module whose entry runs `body` and then calls C's `exit` with the `s32` it returns, so a test reads a computed
/// value from the exit code; `body` gets the builder and the `exit` symbol's address is made for it.
pub fn exit_module(name: &str, body: impl FnOnce(&mut FunctionBuilder, &mut Symbols) -> Value) -> Module {
    let mut symbols = Symbols::default();
    let main = symbols.add(SymbolKind::Function, format!("{name}.main").as_bytes());
    let exit = symbols.add(SymbolKind::CFunction, b"exit");
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let status = body(&mut builder, &mut symbols);
    let exit_address = builder.address(exit);
    builder.call_c(exit_address, Type::VOID, &[status]);
    builder.return_value(None);
    Module { name: name.to_owned(), symbols, functions: vec![builder.finish()], entry: Some(0) }
}

/// Generates `module`, links it under `BUILD_DIRECTORY/<name>` with the real `cc` and runs it through `Processes`.
pub fn module_run(module: Module) -> ProcessOutput {
    let platform = Platform::real();
    let name = module.name.clone();
    let object = module_generate(&Arc::new(module), &CodegenOptions::host()).expect("the module generates");
    let executable = executable_build(&platform, &name, &[object]);
    platform
        .processes
        .run(&ProcessCommand { program: executable, arguments: Vec::new(), directory: None, environment: Vec::new() })
        .expect("the executable runs")
}

/// Runs the devenv's `llc`, of the LLVM the compiler links, and returns what it wrote to standard error.
pub fn llc_run(platform: &Platform, arguments: Vec<String>) -> String {
    let program = PathBuf::from(concat!(env!("LLVM_SYS_231_PREFIX"), "/bin/llc"));
    let command = ProcessCommand { program, arguments, directory: None, environment: Vec::new() };
    let output = platform.processes.run(&command).expect("llc runs");
    let remarks = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.code, Some(0), "{remarks}");
    remarks
}

/// Links `objects` into `BUILD_DIRECTORY/<name>/<name>` and returns its path.
pub fn executable_build(platform: &Platform, name: &str, objects: &[Object]) -> PathBuf {
    let directory = Path::new(BUILD_DIRECTORY).join(name);
    let executable = directory.join(name);
    executable_link(platform, objects, &Libraries::default(), &directory.join("objects"), &executable)
        .expect("the objects link");
    executable
}

/// Where the programs these tests build and run are written, under the build's own directory.
pub const PROGRAM_DIRECTORY: &str = "target/backend_tests/programs";

/// Declarations appended to every program `program_run` builds, so a test prints numbers without `std`: `byte_put`
/// writes one byte, the low byte of a `u64` on the little-endian hosts the tests run on, and `decimal_put` writes an
/// unsigned number in decimal. `byte_write` is the one import of C's `write` in each program, so no program imports
/// one symbol twice.
pub const PRINT_SOURCE: &str = "
@c_import(.{ library = \"c\", symbol = \"write\" })
const byte_write: fn(descriptor: s32, byte: *u64, count: u64) -> s64;

const byte_put := fn(code: u64) {
    let written := byte_write(1, &code, 1);
};

const decimal_put := fn(value: u64) {
    switch value < 10 {
        case true {}
        case false { decimal_put(value / 10); }
    }
    byte_put((value % 10) + 48);
};
";

pub fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The real platform with its console captured.
pub fn platform_real_captured() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    (platform, console)
}

/// The JSON events of a captured console, every line one event.
pub fn console_events(console: &SimulatedConsole) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect()
}

/// Writes `source` as it stands to `PROGRAM_DIRECTORY/<name>/main.nl` and returns that path.
pub fn source_write(platform: &Platform, name: &str, source: &[u8]) -> String {
    let path = Path::new(PROGRAM_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source).expect("the program writes");
    path.to_str().expect("the program's path is UTF-8").to_owned()
}

/// Writes `source` with `PRINT_SOURCE` appended through `source_write` and returns its path.
pub fn program_write(platform: &Platform, name: &str, source: &str) -> String {
    source_write(platform, name, format!("{source}{PRINT_SOURCE}").as_bytes())
}

/// What `nya run -format json` reported for one program: the path it ran, its exit code, its output per stream, the
/// `dump` events of a `-compiler_dump` among its flags and the summary's code.
pub struct ProgramRun {
    pub path: String,
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
    pub dumps: Vec<serde_json::Value>,
    pub summary_exit_code: Option<u64>,
}

/// Writes `source` as it stands through `source_write` and runs it with `nya run -format json`.
pub fn source_run(name: &str, source: &[u8]) -> ProgramRun {
    source_run_with(name, source, &[])
}

/// `source_run` with `flags` before the path, so none reaches the program as its argument, `-compiler_dump codegen`
/// among them.
pub fn source_run_with(name: &str, source: &[u8], flags: &[&str]) -> ProgramRun {
    let (platform, console) = platform_real_captured();
    let path = source_write(&platform, name, source);
    nya_run(&platform, &console, &path, flags)
}

/// Writes each `(path, source)` of `files` under `PROGRAM_DIRECTORY/<name>/` and runs that directory, a project with
/// its `build.nl`, with `flags` as `source_run_with` runs one file.
pub fn project_run(name: &str, files: &[(&str, &str)], flags: &[&str]) -> ProgramRun {
    let (platform, console) = platform_real_captured();
    let directory = Path::new(PROGRAM_DIRECTORY).join(name);
    for (path, source) in files {
        platform.files.write(&directory.join(path), source.as_bytes()).expect("the project's file writes");
    }
    nya_run(&platform, &console, directory.to_str().expect("the project's path is UTF-8"), flags)
}

/// `nya run <flags> <path> -format json` on `platform`, whose console is `console`, and the events it reported.
fn nya_run(platform: &Platform, console: &SimulatedConsole, path: &str, flags: &[&str]) -> ProgramRun {
    let mut line = vec!["run"];
    line.extend_from_slice(flags);
    line.extend_from_slice(&[path, "-format", "json"]);
    let code = cli::run(&arguments(&line), platform);
    let events = console_events(console);
    let stream = |name: &str| -> String {
        events
            .iter()
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .filter_map(|event| event["text"].as_str())
            .collect()
    };
    let summary_exit_code =
        events.last().filter(|event| event["event"] == "summary").and_then(|event| event["exit_code"].as_u64());
    let dumps = events.iter().filter(|event| event["event"] == "dump").cloned().collect();
    ProgramRun {
        path: path.to_owned(),
        code,
        stdout: stream("stdout"),
        stderr: stream("stderr"),
        dumps,
        summary_exit_code,
    }
}

/// `nya run -format json` over `source` with `PRINT_SOURCE` appended, through `source_run`: the exit code and the
/// program's standard output, its `output` events joined.
pub fn program_run(name: &str, source: &str) -> (u8, String) {
    let run = source_run(name, format!("{source}{PRINT_SOURCE}").as_bytes());
    (run.code, run.stdout)
}

/// `nya build <path> -mode debug -compiler_dump llvm -format json` with `extra` appended: the exit code and the `llvm`
/// dump events, one per LLVM module the codegen stage emits.
pub fn llvm_dump(
    platform: &Platform,
    console: &SimulatedConsole,
    path: &str,
    extra: &[&str],
) -> (u8, Vec<serde_json::Value>) {
    llvm_dump_of(platform, console, &["build", path, "-mode", "debug"], extra)
}

/// `nya <command> -compiler_dump llvm -format json`, `command` being the command word, the path and the mode, with
/// `extra` appended: the exit code and the `llvm` dump events, one per LLVM module handed to LLVM's pass manager or to
/// ORC.
pub fn llvm_dump_of(
    platform: &Platform,
    console: &SimulatedConsole,
    command: &[&str],
    extra: &[&str],
) -> (u8, Vec<serde_json::Value>) {
    let mut line = command.to_vec();
    line.extend_from_slice(&["-compiler_dump", "llvm", "-format", "json"]);
    line.extend_from_slice(extra);
    let code = cli::run(&arguments(&line), platform);
    let dumps = console_events(console)
        .into_iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "llvm")
        .collect();
    (code, dumps)
}

/// Writes `source` as `BUILD_DIRECTORY/<name>/main.nl`, builds it with `nya build -mode <mode>` through `cli::run` on
/// the real platform and returns the executable's path, `<name>/out/bin/main`.
pub fn program_build(name: &str, source: &[u8], mode: &str) -> PathBuf {
    let platform = Platform::real();
    let source_path = program_source(name);
    let executable = Path::new(BUILD_DIRECTORY).join(name).join("out/bin/main");
    platform.files.write(&source_path, source).expect("the program writes");
    if platform.files.exists(&executable) {
        platform.files.remove_file(&executable).expect("the last executable is removed");
    }
    let path_text = source_path.to_string_lossy().into_owned();
    let arguments = ["build".to_owned(), path_text, "-mode".to_owned(), mode.to_owned()];
    assert_eq!(cli::run(&arguments, &platform), 0, "nya build -mode {mode} builds {name}");
    executable
}

/// Where `program_build` writes the program `name`, `BUILD_DIRECTORY/<name>/main.nl`, the path its diagnostics and
/// traps name.
pub fn program_source(name: &str) -> PathBuf {
    Path::new(BUILD_DIRECTORY).join(name).join("main.nl")
}

/// Runs `executable` through `Processes`; with `stack_kib`, on a main thread stack of that many KiB, `ulimit -s`
/// set by `sh` before it execs the program.
pub fn executable_run(executable: &Path, stack_kib: Option<u32>) -> ProcessOutput {
    let path_text = executable.to_string_lossy().into_owned();
    let (program, arguments) = match stack_kib {
        Some(kib) => (PathBuf::from("sh"), vec!["-c".to_owned(), format!("ulimit -s {kib} && exec \"$0\""), path_text]),
        None => (executable.to_path_buf(), Vec::new()),
    };
    Platform::real()
        .processes
        .run(&ProcessCommand { program, arguments, directory: None, environment: Vec::new() })
        .expect("the executable runs")
}
