//! Seeded whole-compiler scenarios: each stage's schedule test, its output one under seeded schedules and faults.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use backend::codegen_llvm::{CodegenOptions, Object, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, Module, SymbolKind, Symbols, Type};
use backend::link::{LINKER, LinkError, executable_link};
use frontend::syntax::{Tokens, lex};
use harness::jobs::{SimulatedExecutor, ThreadExecutor, map};
use harness::log::Level;
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Processes, Random, Seed, SeededTest, seeded_run,
};
use harness::trace::{SessionOptions, session_begin};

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
