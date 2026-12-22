//! Seeded whole-compiler scenarios: each stage's schedule test, its output one under seeded schedules and faults.

#[path = "../session.rs"]
mod editor;
mod eio;
mod session;

use std::io;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use backend::codegen_llvm::{CodegenOptions, Object, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, Module, SymbolKind, Symbols, Type};
use backend::link::{LINKER, LinkError, executable_link};
use editor::{
    MAIN_PATH, PAST_DECLARATION_SYNTAX, body_edit_executions, check_run, executions_added, lsp_session, platform_with,
    span_count,
};
use frontend::syntax::{Tokens, lex};
use harness::jobs::{SimulatedExecutor, ThreadExecutor, map};
use harness::log::Level;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Processes, Random, RealClock, Seed, SeededTest,
    SimulatedConsole, seeded_run, wall_time_clause_runs,
};
use harness::trace::{SessionOptions, session_begin};
use serde_json::Value;

const FILE_COUNT: u64 = 16;
const FILE_LENGTH_MAX: u64 = 512;
const CORPUS_SEED: Seed = Seed(0x006c_6578);
const CODEGEN_CORPUS_SEED: Seed = Seed(0x0063_6f64_6567_656e);
const CODEGEN_MODULE_COUNT: u64 = 12;
const CODEGEN_FUNCTIONS_MAX: u64 = 5;
const CODEGEN_OBJECT_DIRECTORY: &str = "/project/out/cache";
const CODEGEN_EXECUTABLE_PATH: &str = "/project/out/bin/main";
/// The rate of the seeded write fault the link step meets, in writes per thousand: a link writes 13 files, so about
/// one link in three meets one.
const LINK_WRITE_ERROR_PER_MILLE: u16 = 30;
/// The OS error a failing simulated write gives, `ENOSPC`.
const LINK_WRITE_ERROR_CODE: i32 = 28;
const LINK_FAULT_STREAM: u64 = 0x6c69_6e6b;
/// The target directory of the `--cfg shuttle` build, apart from the trunk's so neither rebuilds the other.
const SHUTTLE_TARGET_DIRECTORY: &str = "target/shuttle";
/// The schedule test the `--cfg shuttle` build alone holds.
const SHUTTLE_TEST: &str = "r003_shuttle_readers_on_clones";
const WORDS: &[&str] =
    &["scope", "const", "x", ":=", "1.5e-3", "\"text\\n\"", ";", "\n", " ", "// note", "fn", "(", ")"];

/// Seeded files under `/project`, the same for every platform they are written to.
fn corpus_write(platform: &Platform) -> Vec<(PathBuf, Vec<u8>)> {
    let mut random = Random::from_seed(CORPUS_SEED);
    (0..FILE_COUNT)
        .map(|index| {
            let path = PathBuf::from(format!("/project/file_{index}.nl"));
            let length = random.below(FILE_LENGTH_MAX + 1);
            let mut bytes = Vec::new();
            while (bytes.len() as u64) < length {
                bytes.extend_from_slice(WORDS[random.below(WORDS.len() as u64) as usize].as_bytes());
            }
            platform.files.write(&path, &bytes).expect("the simulated file system writes");
            (path, bytes)
        })
        .collect()
}

/// The lexer over every file, read through the platform's `FileSystem`, one job per file on a `SimulatedExecutor`,
/// inside a trace session, so each read is a fault point.
fn lex_run(platform: &Platform, schedule: Seed, paths: Vec<PathBuf>) -> Vec<Result<(Vec<u8>, Tokens), String>> {
    let files: Arc<dyn FileSystem> = platform.files.clone();
    let work = Arc::new(move |path: PathBuf| {
        let bytes = files.read(Path::new(&path)).map_err(|error| error.to_string())?;
        let tokens = lex(&bytes);
        Ok((bytes, tokens))
    });
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let outputs = map(&SimulatedExecutor::new(schedule), paths, work)
        .into_iter()
        .map(|result| result.map_err(|crash| crash.message).and_then(|output| output))
        .collect();
    session.end();
    outputs
}

#[test]
fn lex_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let corpus = corpus_write(&reference_platform);
    let paths: Vec<PathBuf> = corpus.iter().map(|(path, _)| path.clone()).collect();
    let reference: Vec<Tokens> = corpus.iter().map(|(_, bytes)| lex(bytes)).collect();
    let test = SeededTest { target: "simulation", name: "lex_schedules", seeds_full: 100, seeds_nightly: 10_000 };
    seeded_run(&test, |seed| {
        let outputs = lex_run(&reference_platform, seed, paths.clone());
        for (index, output) in outputs.iter().enumerate() {
            match output {
                Ok((_, tokens)) if *tokens == reference[index] => {}
                _ => return Err(format!("file {index} lexes differently under schedule {seed:?}")),
            }
        }
        let faulted = Platform::simulated(seed, Faults::STANDARD);
        corpus_write(&faulted);
        for (index, output) in lex_run(&faulted, seed, paths.clone()).into_iter().enumerate() {
            let Ok((bytes, tokens)) = output else { continue };
            if !corpus[index].1.starts_with(&bytes) {
                return Err(format!("file {index} reads bytes that are not a prefix of its own under {seed:?}"));
            }
            let expected = if bytes.len() == corpus[index].1.len() { &reference[index] } else { &lex(&bytes) };
            if tokens != *expected {
                return Err(format!("file {index} lexes differently after a faulted read under {seed:?}"));
            }
        }
        Ok(())
    });
}

/// Seeded modules of hello's shape: each function writes a text through `write`, sums and converts its parameters
/// and calls the function before it; the first module holds the entry.
fn codegen_corpus() -> Vec<Arc<Module>> {
    let mut random = Random::from_seed(CODEGEN_CORPUS_SEED);
    (0..CODEGEN_MODULE_COUNT)
        .map(|module_index| {
            let mut symbols = Symbols::default();
            let write = symbols.add(SymbolKind::CFunction, b"write");
            let count = random.below(CODEGEN_FUNCTIONS_MAX) + 1;
            let function_symbols: Vec<_> = (0..count)
                .map(|index| symbols.add(SymbolKind::Function, format!("file{module_index}.f{index}").as_bytes()))
                .collect();
            let functions = (0..count)
                .map(|function_index| {
                    let symbol = function_symbols[function_index as usize];
                    let text = format!("module {module_index} function {function_index}: {}\n", random.next_u64());
                    let text = symbols.add(SymbolKind::Text, text.as_bytes());
                    let parameters = if function_index == 0 { vec![] } else { vec![Type::class(Class::U32); 2] };
                    let mut builder = FunctionBuilder::new(symbol, &parameters, Type::VOID);
                    if function_index > 0 {
                        let (left, right) = (builder.parameter(0), builder.parameter(1));
                        let sum = builder.binary(Opcode::AddWrap, Type::class(Class::U32), left, right);
                        builder.unary(Opcode::Convert, Type::class(Class::U64), sum);
                    }
                    let descriptor = builder.integer(Class::S32, 1);
                    let start = builder.address(text);
                    let length = builder.integer(Class::U64, u128::from(random.below(16)));
                    let write_address = builder.address(write);
                    builder.call_c(write_address, Type::class(Class::S64), &[descriptor, start, length]);
                    if function_index + 1 < count {
                        let callee = function_symbols[function_index as usize + 1];
                        let left = builder.integer(Class::U32, u128::from(random.below(1000)));
                        let right = builder.integer(Class::U32, 2);
                        builder.call(callee, Type::VOID, &[left, right]);
                    }
                    builder.return_value(None);
                    builder.finish()
                })
                .collect();
            let entry = (module_index == 0).then_some(0);
            Arc::new(Module { name: format!("file{module_index}"), symbols, functions, entry })
        })
        .collect()
}

fn objects_bytes(results: Vec<Result<Object, backend::codegen_llvm::CodegenError>>) -> Result<Vec<Object>, String> {
    results.into_iter().map(|result| result.map_err(|error| error.to_string())).collect()
}

/// The simulated files with the fault point the link step meets: each write fails with `ENOSPC` at
/// `LINK_WRITE_ERROR_PER_MILLE`, drawn from the seed, and the first failing path is kept for the test to check the
/// error against.
struct WriteFaultedFiles {
    files: Arc<dyn FileSystem>,
    random: Mutex<Random>,
    failed: Mutex<Option<PathBuf>>,
}

impl FileSystem for WriteFaultedFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.files.read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.random.lock().unwrap_or_else(PoisonError::into_inner).happens(LINK_WRITE_ERROR_PER_MILLE) {
            self.failed.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(|| path.to_path_buf());
            return Err(io::Error::from_raw_os_error(LINK_WRITE_ERROR_CODE));
        }
        self.files.write(path, bytes)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        self.files.read_dir(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.files.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.files.remove_file(path)
    }
}

/// What the scripted linker does when it is run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LinkerOutcome {
    Refused,
    Exit(i32),
    Signal,
}

/// Every outcome, each met by every seed.
const LINKER_OUTCOMES: [LinkerOutcome; 4] =
    [LinkerOutcome::Refused, LinkerOutcome::Exit(1), LinkerOutcome::Signal, LinkerOutcome::Exit(0)];

const LINKER_STDERR: &str = "ld: scripted failure";

struct ScriptedProcesses {
    outcome: LinkerOutcome,
}

impl Processes for ScriptedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let failed =
            |code| ProcessOutput { code, stdout: Vec::new(), stderr: format!("{LINKER_STDERR}\n").into_bytes() };
        match self.outcome {
            LinkerOutcome::Refused => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: no such file or directory", command.program.display()),
            )),
            LinkerOutcome::Exit(0) => Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() }),
            LinkerOutcome::Exit(code) => Ok(failed(Some(code))),
            LinkerOutcome::Signal => Ok(failed(None)),
        }
    }
}

/// Links `objects` on the simulated platform of `seed` whose linker gives `outcome` and whose writes fail at the
/// seeded rate, and checks the result against the fault met: a failed write is the write error naming its path, a
/// linker that did not start or failed is the error naming `cc`, every failure leaves no executable, and a link that
/// succeeds wrote every object.
fn link_check(seed: Seed, outcome: LinkerOutcome, objects: &[Object]) -> Result<(), String> {
    let simulated = Platform::simulated(seed, Faults::STANDARD);
    let files = Arc::new(WriteFaultedFiles {
        files: simulated.files.clone(),
        random: Mutex::new(Random::from_seed(seed.stream(LINK_FAULT_STREAM))),
        failed: Mutex::new(None),
    });
    let platform = Platform { files: files.clone(), processes: Arc::new(ScriptedProcesses { outcome }), ..simulated };
    let output = Path::new(CODEGEN_EXECUTABLE_PATH);
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let linked = executable_link(&platform, objects, Path::new(CODEGEN_OBJECT_DIRECTORY), output);
    session.end();
    let failed_write = files.failed.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let expected = match (&failed_write, outcome) {
        (Some(path), _) => matches!(&linked, Err(LinkError::Write { path: written, message })
            if written == path && message.contains(&io::Error::from_raw_os_error(LINK_WRITE_ERROR_CODE).to_string())),
        (None, LinkerOutcome::Refused) => {
            matches!(&linked, Err(LinkError::Spawn { tool, message }) if tool == LINKER && message.contains(LINKER))
        }
        (None, LinkerOutcome::Exit(0)) => linked.is_ok(),
        (None, LinkerOutcome::Exit(code)) => {
            matches!(&linked, Err(LinkError::Failed { tool, code: Some(given), stderr })
            if tool == LINKER && *given == code && stderr.contains(LINKER_STDERR))
        }
        (None, LinkerOutcome::Signal) => matches!(&linked, Err(LinkError::Failed { tool, code: None, stderr })
            if tool == LINKER && stderr.contains(LINKER_STDERR)),
    };
    if !expected {
        return Err(format!("a linker giving {outcome:?} with the failed write {failed_write:?} gave {linked:?}"));
    }
    if linked.is_err() == platform.files.exists(output) {
        return Err(format!("a link giving {linked:?} left the executable {}", platform.files.exists(output)));
    }
    if failed_write.is_none() {
        for object in objects {
            let path = Path::new(CODEGEN_OBJECT_DIRECTORY).join(format!("{}.o", object.name));
            if platform.files.read(&path).ok().as_deref() != Some(object.bytes.as_slice()) {
                return Err(format!("{} does not hold its object", path.display()));
            }
        }
    }
    Ok(())
}

/// Code generation over the corpus on a `SimulatedExecutor` gives the objects of one thread under every schedule seed;
/// linking them on the simulated platform under the seed's write faults, once for each outcome of a scripted linker,
/// gives the error of the fault met, each naming its path or the linker, and leaves no executable when it fails.
#[test]
fn codegen_schedules() {
    let corpus = codegen_corpus();
    let options = CodegenOptions::host();
    let reference = objects_bytes(modules_generate(&ThreadExecutor::new(1), corpus.clone(), &options))
        .expect("the corpus generates");
    let test = SeededTest { target: "simulation", name: "codegen_schedules", seeds_full: 40, seeds_nightly: 2_000 };
    seeded_run(&test, |seed| {
        let objects = objects_bytes(modules_generate(&SimulatedExecutor::new(seed), corpus.clone(), &options))?;
        if objects != reference {
            return Err(format!("the objects under schedule {seed:?} differ from one thread's"));
        }
        LINKER_OUTCOMES.iter().try_for_each(|outcome| link_check(seed, *outcome, &objects))
    });
}

// ------------------------------------------------------------------------------------------- body checks, R-015

const SCHEDULE_FUNCTION_COUNT: usize = 64;
/// The line, counted from 1, of the schedule program's one error: a `String` returned as a `u32`.
const SCHEDULE_ERROR_LINE: u64 = 12;

/// `SCHEDULE_FUNCTION_COUNT` functions calling the two overloads of `step`, and `label`'s one error.
fn schedule_source() -> String {
    let mut source = String::from(
        "scope main;\n\nconst step := fn(value: u32) -> u32 {\n    return value + 1;\n};\n\n\
         const step := fn(value: u32, by: u32) -> u32 {\n    return value + by;\n};\n\n\
         const label := fn() -> u32 {\n    return \"label\";\n};\n",
    );
    for index in 0..SCHEDULE_FUNCTION_COUNT {
        source.push_str(&format!(
            "\nconst count_{index} := fn(value: u32) -> u32 {{\n    return step(step(value), {index});\n}};\n"
        ));
    }
    source
}

#[test]
fn r015_body_checks_give_one_output_under_100_schedule_seeds() {
    let platform = platform_with(Seed(0), &[]);
    platform.files.write(Path::new(MAIN_PATH), schedule_source().as_bytes()).expect("the program writes");
    let (code, reference, events) = check_run(&platform, MAIN_PATH, &[]);
    assert_eq!(code, 1, "the check fails on `label`'s one error");
    assert_eq!(reference.len(), 1, "one diagnostic: {reference:?}");
    assert_eq!(reference[0].2, SCHEDULE_ERROR_LINE, "the error is at `label`");
    let body_checks = span_count(&events, "body_check");
    assert_eq!(body_checks, SCHEDULE_FUNCTION_COUNT + 3, "every body checks once: both `step`s, `label`, each count");
    let test = SeededTest::new("simulation", "r015_body_checks_give_one_output_under_100_schedule_seeds", 100);
    seeded_run(&test, |seed| {
        let seed_text = seed.0.to_string();
        let (code, diagnostics, events) = check_run(&platform, MAIN_PATH, &["-compiler_seed", &seed_text]);
        if (code, &diagnostics) != (1, &reference) {
            return Err(format!("schedule {seed:?} gave {code} and {diagnostics:?}, not 1 and {reference:?}"));
        }
        if span_count(&events, "body_check") != body_checks {
            return Err(format!("schedule {seed:?} checked another number of bodies than {body_checks}"));
        }
        Ok(())
    });
}

// ------------------------------------------------------------------------------------------- frontend, R-014

const CORPUS_LINES: u64 = 1_000_000;
const BENCH_CORPUS_SEED: u64 = 1;
const CORPUS_DIRECTORY: &str = "/project/out/corpus";
const CORPUS_ROOT: &str = "/project/out/corpus/main.nl";
const FRONTEND_WALL_NS_MAX: u64 = 1_000_000_000;
const BODY_CHECK_WALL_NS_MAX: u64 = 700_000_000;
/// R-014's frontend: parsing, the syntax-only fold, name resolution and signatures, the queries that compute them.
const FRONTEND_STAGES: &[&str] = &[
    "file_parse",
    "file_summary",
    "declaration_syntax",
    "signature_syntax",
    "scope_declarations",
    "import_graph",
    "precedence_table",
    "expression_fold",
    "declaration_signature",
];
/// Checking bodies, templates expanded.
const BODY_STAGES: &[&str] = &["body_check", "expansion"];

/// Each stage's own time in nanoseconds: every span's duration less its children's, given to its nearest enclosing
/// span of a named stage, or to its own when it is one; time outside every stage is given to none.
fn stage_times(events: &[Value]) -> BTreeMap<String, u64> {
    struct Open {
        name: String,
        start_us: f64,
        children_ns: u64,
    }
    let mut stacks: BTreeMap<u64, Vec<Open>> = BTreeMap::new();
    let mut times: BTreeMap<String, u64> = BTreeMap::new();
    let stage_of = |stack: &[Open], name: &str| -> Option<String> {
        let named = |candidate: &str| FRONTEND_STAGES.contains(&candidate) || BODY_STAGES.contains(&candidate);
        if named(name) {
            return Some(name.to_owned());
        }
        stack.iter().rev().find(|open| named(&open.name)).map(|open| open.name.clone())
    };
    for event in events {
        let thread = event["tid"].as_u64().expect("a trace event names its thread");
        let at_us = event["ts"].as_f64().expect("a trace event has a time");
        let stack = stacks.entry(thread).or_default();
        if event["ph"] == "B" {
            let name = event["name"].as_str().expect("a span has a name").to_owned();
            stack.push(Open { name, start_us: at_us, children_ns: 0 });
        } else if event["ph"] == "E" {
            let Some(open) = stack.pop() else { continue };
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a span's ns fit a u64")]
            let duration_ns = ((at_us - open.start_us) * 1000.0).max(0.0) as u64;
            if let Some(parent) = stack.last_mut() {
                parent.children_ns += duration_ns;
            }
            if let Some(stage) = stage_of(stack, &open.name) {
                *times.entry(stage).or_default() += duration_ns.saturating_sub(open.children_ns);
            }
        }
    }
    times
}

#[test]
fn r014_frontend_over_1m_lines_under_1s_and_body_check_under_0_7s_on_one_core() {
    let name = "r014_frontend_over_1m_lines_under_1s_and_body_check_under_0_7s_on_one_core";
    let platform = Platform { clock: Arc::new(RealClock::new()), ..platform_with(Seed(BENCH_CORPUS_SEED), &[]) };
    let console = Arc::new(SimulatedConsole::new());
    let developing = Platform { console: console.clone(), ..platform.clone() };
    let lines_text = CORPUS_LINES.to_string();
    let seed_text = BENCH_CORPUS_SEED.to_string();
    let arguments: Vec<String> = ["develop", "corpus", "-lines", &lines_text, "-seed", &seed_text]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    let code = cli::run(&arguments, &developing);
    assert_eq!(code, 0, "nya develop corpus: {}", String::from_utf8_lossy(&console.error()));
    let corpus = platform.files.read_dir(Path::new(CORPUS_DIRECTORY)).expect("the corpus directory lists");
    let mut lines = 0;
    for path in &corpus {
        let bytes = platform.files.read(path).expect("a corpus file reads");
        lines += bytes.iter().filter(|&&byte| byte == b'\n').count() as u64;
    }
    assert!(lines >= CORPUS_LINES, "the corpus holds {lines} lines, under {CORPUS_LINES}");
    let (code, diagnostics, events) = check_run(&platform, CORPUS_ROOT, &["-compiler_threads", "1"]);
    assert_eq!((code, diagnostics.len()), (0, 0), "the generated corpus checks: {:?}", diagnostics.first());
    let times = stage_times(&events);
    for stage in FRONTEND_STAGES.iter().chain(BODY_STAGES).filter(|stage| **stage != "expansion") {
        assert!(times.get(*stage).is_some_and(|ns| *ns > 0), "the trace times the {stage} stage: {times:?}");
    }
    let frontend_ns: u64 = FRONTEND_STAGES.iter().filter_map(|stage| times.get(*stage)).sum();
    let body_ns: u64 = BODY_STAGES.iter().filter_map(|stage| times.get(*stage)).sum();
    if wall_time_clause_runs(name, &Platform::real()) {
        assert!(frontend_ns < FRONTEND_WALL_NS_MAX, "the frontend took {frontend_ns} ns over {CORPUS_LINES} lines");
        assert!(body_ns < BODY_CHECK_WALL_NS_MAX, "checking bodies took {body_ns} ns over {CORPUS_LINES} lines");
    }
}

// ------------------------------------------------------------------------------- editor sessions, R-381, R-003

const SHAPES_PATH: &str = "/project/shapes.nl";
const SHAPES: &str = "scope shapes;\n\npub const side := fn(length: u32) -> u32 {\n    return length;\n};\n";
const SESSION_CONSTANT_COUNT_MAX: u64 = 3;
const SESSION_FUNCTION_COUNT_MAX: u64 = 6;
const SESSION_EDIT_COUNT_MAX: u64 = 4;
const SESSION_ADDEND_MAX: u64 = 1000;
const SESSION_LIMIT_MAX: u64 = 100;
/// A session's names, whose every occurrence the final hovers ask about.
const SESSION_NAMES: &[&str] = &["count_", "LIMIT_", "shapes"];

/// What a function of a session program returns.
#[derive(Clone)]
enum Returned {
    /// `value + LIMIT_<constant> + <addend>`.
    Constant { constant: usize, addend: u64 },
    /// `count_<callee>(value) + <addend>`, the callee declared before it.
    Call { callee: usize, addend: u64 },
    /// `shapes.side(value) + <addend>`, an error once the import is gone.
    Shapes { addend: u64 },
    /// A `String` returned as a `u32`, an error.
    Text,
}

#[derive(Clone)]
struct Function {
    parameter: &'static str,
    returned: Returned,
}

/// A session program: whether `main.nl` imports `shapes`, its constants' values, its functions, and the comment lines
/// inserted above declarations, each by the index of the declaration below it.
#[derive(Clone)]
struct Program {
    import: bool,
    constants: Vec<u64>,
    functions: Vec<Function>,
    inserted: Vec<usize>,
}

impl Program {
    fn declaration_count(&self) -> usize {
        usize::from(self.import) + self.constants.len() + self.functions.len()
    }

    fn text(&self) -> String {
        let mut declarations = Vec::new();
        if self.import {
            declarations.push("const shapes := scope \"shapes\";\n".to_owned());
        }
        for (index, value) in self.constants.iter().enumerate() {
            declarations.push(format!("const LIMIT_{index} := {value};\n"));
        }
        for (index, function) in self.functions.iter().enumerate() {
            let returned = match function.returned {
                Returned::Constant { constant, addend } => format!("value + LIMIT_{constant} + {addend}"),
                Returned::Call { callee, addend } => format!("count_{callee}(value) + {addend}"),
                Returned::Shapes { addend } => format!("shapes.side(value) + {addend}"),
                Returned::Text => "\"text\"".to_owned(),
            };
            let parameter = function.parameter;
            declarations.push(format!(
                "const count_{index} := fn(value: {parameter}) -> u32 {{\n    return {returned};\n}};\n"
            ));
        }
        let mut text = String::from("scope main;\n");
        for (index, declaration) in declarations.iter().enumerate() {
            text.push('\n');
            for _ in self.inserted.iter().filter(|above| **above == index) {
                text.push_str("// a line inserted above a declaration\n");
            }
            text.push_str(declaration);
        }
        text
    }

    /// The 0-based line and character of every occurrence of a session name, the hovers' positions.
    fn names(&self) -> Vec<(u32, u32)> {
        let mut positions = Vec::new();
        for (line, text) in (0..).zip(self.text().lines()) {
            for name in SESSION_NAMES {
                for (character, _) in text.match_indices(name) {
                    positions.push((line, u32::try_from(character).expect("a column fits u32")));
                }
            }
        }
        positions
    }
}

/// What an edit changes, and so which firewall it keeps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EditKind {
    Body,
    InsertedLine,
    Signature,
    Constant,
    Import,
}

fn addend_of(returned: &Returned) -> Option<u64> {
    match returned {
        Returned::Constant { addend, .. } | Returned::Call { addend, .. } | Returned::Shapes { addend } => {
            Some(*addend)
        }
        Returned::Text => None,
    }
}

/// A function returning another addend, its call or constant unchanged: a body edit.
fn addend_set(returned: &Returned, addend: u64) -> Returned {
    match returned {
        Returned::Constant { constant, .. } => Returned::Constant { constant: *constant, addend },
        Returned::Call { callee, .. } => Returned::Call { callee: *callee, addend },
        Returned::Shapes { .. } => Returned::Shapes { addend },
        Returned::Text => Returned::Text,
    }
}

/// The seed's program: 1 to `SESSION_CONSTANT_COUNT_MAX` constants, 2 to `SESSION_FUNCTION_COUNT_MAX` functions over
/// them, each other one calling one declared before it, and one in five returning a `String`, never the first.
fn session_program(random: &mut Random) -> Program {
    let constant_count = 1 + random.below(SESSION_CONSTANT_COUNT_MAX) as usize;
    let constants = (0..constant_count).map(|_| random.below(SESSION_LIMIT_MAX)).collect();
    let function_count = 2 + random.below(SESSION_FUNCTION_COUNT_MAX - 1) as usize;
    let import = random.happens(500);
    let functions = (0..function_count)
        .map(|index| {
            let addend = random.below(SESSION_ADDEND_MAX);
            let returned = if index > 0 && random.happens(200) {
                Returned::Text
            } else if index > 0 && random.happens(500) {
                Returned::Call { callee: random.below(index as u64) as usize, addend }
            } else if import && random.happens(300) {
                Returned::Shapes { addend }
            } else {
                Returned::Constant { constant: random.below(constant_count as u64) as usize, addend }
            };
            Function { parameter: "u32", returned }
        })
        .collect();
    Program { import, constants, functions, inserted: Vec::new() }
}

/// One seeded edit of `program`: a body's new addend, a line inserted above a declaration, a parameter's type
/// switched between `u32` and `u64`, a constant's new value, or the import of `shapes` added or removed.
fn session_edit(random: &mut Random, program: &Program) -> (EditKind, Program) {
    let mut edited = program.clone();
    let bodies: Vec<usize> =
        (0..program.functions.len()).filter(|index| addend_of(&program.functions[*index].returned).is_some()).collect();
    let kind = match random.below(5) {
        0 if !bodies.is_empty() => EditKind::Body,
        1 => EditKind::Signature,
        2 => EditKind::Constant,
        3 => EditKind::Import,
        _ => EditKind::InsertedLine,
    };
    match kind {
        EditKind::Body => {
            let index = bodies[random.below(bodies.len() as u64) as usize];
            let returned = &program.functions[index].returned;
            let addend = addend_of(returned).expect("a body edit picks a function with an addend");
            edited.functions[index].returned = addend_set(returned, addend + 1 + random.below(SESSION_ADDEND_MAX));
        }
        EditKind::InsertedLine => edited.inserted.push(random.below(program.declaration_count() as u64) as usize),
        EditKind::Signature => {
            let function = &mut edited.functions[random.below(program.functions.len() as u64) as usize];
            function.parameter = if function.parameter == "u32" { "u64" } else { "u32" };
        }
        EditKind::Constant => {
            let constant = random.below(program.constants.len() as u64) as usize;
            edited.constants[constant] = SESSION_LIMIT_MAX + random.below(SESSION_LIMIT_MAX);
        }
        EditKind::Import => {
            edited.import = !program.import;
            edited.inserted.clear();
        }
    }
    (kind, edited)
}

/// The queries an edit of `kind` executes in a `main.nl` of `declarations` declarations, counted per query kind, by
/// R-381's live invariant, the body edit's table shared with `tests/incremental.rs`; `None` for an edit no count of it
/// names. Whether a body edit's `function_code` counts in `nya lsp` waits on the designer.
fn firewall(kind: EditKind, declarations: usize) -> Option<BTreeMap<&'static str, i64>> {
    match kind {
        EditKind::Body => Some(body_edit_executions(i64::try_from(declarations).expect("a count fits i64"))),
        EditKind::InsertedLine => Some(PAST_DECLARATION_SYNTAX.iter().map(|query| (*query, 0)).collect()),
        EditKind::Signature | EditKind::Constant | EditKind::Import => None,
    }
}

fn session_platform(seed: Seed, text: &str) -> Platform {
    platform_with(seed, &[(MAIN_PATH, text), (SHAPES_PATH, SHAPES)])
}

/// One seed: 1 to `SESSION_EDIT_COUNT_MAX` edits of one program, each body edit and inserted line keeping R-381's
/// firewall, the diagnostics published after every edit equal to `nya check` of that edit's text, a fresh database, and
/// after the last the session's diagnostics and its hovers at every use of a name, constants included, equal what a
/// fresh session opening the last text gives, R-003.
fn session_seed(seed: Seed) -> Result<(), String> {
    let mut random = Random::from_seed(seed);
    let opened = session_program(&mut random);
    let mut programs = vec![opened.clone()];
    let mut kinds = Vec::new();
    for _ in 0..1 + random.below(SESSION_EDIT_COUNT_MAX) {
        let (kind, edited) = session_edit(&mut random, programs.last().expect("the opened program is first"));
        kinds.push(kind);
        programs.push(edited);
    }
    let texts: Vec<String> = programs.iter().map(Program::text).collect();
    let last = programs.last().expect("the opened program is first");
    let hovers = last.names();
    let mut before = lsp_session(&session_platform(seed, &texts[0]), &texts[0], &[], &[]);
    for (edit, kind) in kinds.iter().enumerate() {
        let after = lsp_session(&session_platform(seed, &texts[0]), &texts[0], &texts[1..edit + 2], &[]);
        if (before.code, after.code) != (0, 0) {
            return Err(format!("the sessions exited {} and {}, not 0", before.code, after.code));
        }
        let version = edit as u64 + 2;
        let (_, checked, _) = check_run(&session_platform(seed, &texts[edit + 1]), MAIN_PATH, &[]);
        if after.published.get(&version) != Some(&checked) {
            return Err(format!(
                "after edit {edit}, a {kind:?} edit, the session published {:?}, nya check {checked:?}",
                after.published.get(&version)
            ));
        }
        if let Some(expected) = firewall(*kind, programs[edit + 1].declaration_count()) {
            let queries: Vec<&'static str> = expected.keys().copied().collect();
            let added = executions_added(&before.events, &after.events, &queries);
            if added != expected {
                return Err(format!("edit {edit}, a {kind:?} edit, executed {added:?}, not {expected:?}"));
            }
        }
        before = after;
    }
    let hovered = lsp_session(&session_platform(seed, &texts[0]), &texts[0], &texts[1..], &hovers);
    if hovered.code != 0 {
        return Err(format!("the hovering session exited {}, not 0", hovered.code));
    }
    let final_text = texts.last().expect("the opened text is first");
    let version = kinds.len() as u64 + 1;
    let fresh = lsp_session(&session_platform(seed, final_text), final_text, &[], &hovers);
    let (_, checked, _) = check_run(&session_platform(seed, final_text), MAIN_PATH, &[]);
    let published = hovered.published.get(&version);
    if published != Some(&checked) || fresh.published.get(&1) != Some(&checked) {
        return Err(format!(
            "after the last edit the session published {published:?}, a fresh session {:?}, nya check {checked:?}",
            fresh.published.get(&1)
        ));
    }
    if hovered.hovers != fresh.hovers || hovered.hovers.len() != hovers.len() {
        return Err(format!(
            "the session's hovers {:?} differ from a fresh session's {:?}",
            hovered.hovers, fresh.hovers
        ));
    }
    Ok(())
}

#[test]
fn r381_10k_session_seeds_keep_the_firewall_and_equal_a_fresh_database() {
    let test =
        SeededTest::new("simulation", "r381_10k_session_seeds_keep_the_firewall_and_equal_a_fresh_database", 10_000);
    seeded_run(&test, session_seed);
}
/// Whether `cargo tree -e features -i salsa` under `rustflags` lists salsa's `shuttle` feature; the tree's output
/// beside it.
fn salsa_shuttle_enabled(platform: &Platform, cargo: &str, rustflags: &str) -> (bool, String) {
    let arguments = ["tree", "--edges", "features", "--invert", "salsa"];
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: cargo.into(),
            arguments: arguments.iter().map(|argument| (*argument).to_owned()).collect(),
            directory: None,
            environment: vec![("RUSTFLAGS".to_owned(), rustflags.to_owned())],
        })
        .expect("cargo runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let enabled = output.code == Some(0) && stdout.contains("salsa feature \"shuttle\"");
    (enabled, format!("{stdout}{}", String::from_utf8_lossy(&output.stderr)))
}

/// Salsa's `shuttle` feature routes its locks through shuttle's scheduler under `--cfg shuttle`, so readers on
/// database clones run real queries under seeded interleavings, COMPILER_SPEC, Deterministic simulation: the feature is
/// on under that flag alone, and the build under it holds `r003_shuttle_readers_on_clones`, and it passes.
#[test]
fn r003_salsa_readers_on_clones_under_shuttle() {
    let platform = Platform::real();
    let cargo = platform.environment.variable("CARGO").expect("cargo test sets CARGO");
    let (enabled, tree) = salsa_shuttle_enabled(&platform, &cargo, "--cfg shuttle");
    assert!(enabled, "--cfg shuttle enables salsa's shuttle feature:\n{tree}");
    let (enabled, tree) = salsa_shuttle_enabled(&platform, &cargo, "");
    assert!(!enabled, "the trunk's build leaves salsa's shuttle feature off:\n{tree}");
    let arguments = ["test", "--test", "simulation", "--", "--exact", SHUTTLE_TEST];
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: cargo.into(),
            arguments: arguments.iter().map(|argument| (*argument).to_owned()).collect(),
            directory: None,
            environment: vec![
                ("RUSTFLAGS".to_owned(), "--cfg shuttle".to_owned()),
                ("CARGO_TARGET_DIR".to_owned(), SHUTTLE_TARGET_DIRECTORY.to_owned()),
            ],
        })
        .expect("cargo runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(0), "the --cfg shuttle run passes:\n{stdout}\n{stderr}");
    assert!(
        stdout.contains(&format!("test {SHUTTLE_TEST} ... ok")) && stdout.contains("1 passed"),
        "the --cfg shuttle build runs {SHUTTLE_TEST}:\n{stdout}"
    );
}

/// Under `--cfg shuttle`: `nya check` of a file of several bodies, which check in parallel on database clones, R-015,
/// gives at four threads what it gives at one under every explored schedule, and at four threads its `body_check`
/// spans begin on more than one thread, so readers on clones ran them.
#[cfg(shuttle)]
#[test]
fn r003_shuttle_readers_on_clones() {
    use harness::sim::{FileSystem, RealFileSystem, SimulatedConsole};

    const SOURCE_PATH: &str = "target/shuttle/case/main.nl";
    const SOURCE: &[u8] =
        b"scope main;\n\nconst first := fn(value: u32) -> u32 {\n    return value + missing_one;\n};\n\n\
const second := fn(value: u32) -> u32 {\n    return value * 2;\n};\n\n\
const third := fn(value: u32) -> u64 {\n    return value + missing_two;\n};\n\n\
const fourth := fn(value: u64) -> u64 {\n    return value + missing_three;\n};\n";
    const TRACE_PATH: &str = "target/shuttle/case/trace.json";
    const SCHEDULES: usize = 300;
    const ERRORS: usize = 3;

    RealFileSystem::new().write(Path::new(SOURCE_PATH), SOURCE).expect("the case writes");
    shuttle::check_random(
        || {
            let check = |threads: &str| {
                let console = Arc::new(SimulatedConsole::new());
                let platform = Platform { console: console.clone(), ..Platform::real() };
                let arguments =
                    ["check", SOURCE_PATH, "-format", "json", "-compiler_threads", threads].map(str::to_owned);
                let code = cli::run(&arguments, &platform);
                let diagnostics: Vec<String> = String::from_utf8_lossy(&console.output())
                    .lines()
                    .filter(|line| line.contains("\"event\":\"diagnostic\""))
                    .map(str::to_owned)
                    .collect();
                (code, diagnostics)
            };
            let one = check("1");
            assert_eq!((one.0, one.1.len()), (1, ERRORS), "three unknown names, three diagnostics");
            assert_eq!(check("4"), one, "four threads give what one gives");
            let traced =
                ["check", SOURCE_PATH, "-compiler_threads", "4", "-compiler_trace", TRACE_PATH].map(str::to_owned);
            let platform = Platform { console: Arc::new(SimulatedConsole::new()), ..Platform::real() };
            assert_eq!(cli::run(&traced, &platform), 1, "the traced run reports the three unknown names");
            let trace = RealFileSystem::new().read(Path::new(TRACE_PATH)).expect("the trace writes");
            let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
            let events = trace.get("traceEvents").unwrap_or(&trace).as_array().cloned().unwrap_or_default();
            let mut readers: Vec<u64> = events
                .iter()
                .filter(|event| event["name"] == "body_check" && event["ph"] == "B")
                .filter_map(|event| event["tid"].as_u64())
                .collect();
            readers.sort_unstable();
            readers.dedup();
            assert!(readers.len() > 1, "body checks ran on database clones on several threads: {readers:?}");
        },
        SCHEDULES,
    );
}
