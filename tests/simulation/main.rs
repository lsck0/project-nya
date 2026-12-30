//! Seeded whole-compiler scenarios: each stage's schedule test, its output one under seeded schedules and faults.

#[path = "../../benches/board_program.rs"]
mod board_program;
#[path = "../session.rs"]
mod editor;
mod eio;
mod hot;
mod session;

use std::io;
use std::ops::Range;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use backend::bind::header_bind;
use backend::codegen_llvm::{CodegenOptions, Object, TARGETS, modules_generate};
use backend::codegen_spirv::{Form, shaders_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, Module, SymbolKind, Symbols, Type, module_verify};
use backend::link::{CONTROL_MAIN, LINKER, Libraries, LinkError, executable_link};
use backend::lower::{self, spirv_compile};
use editor::{
    MAIN_PATH, MAIN_URI, PAST_DECLARATION_SYNTAX, body_edit_executions, check_run, executions_added, lsp_session,
    platform_with, span_count,
};
use frontend::database::{Database, Declaration, Instance, SourceText};
use frontend::diagnostic::{Code, FileId, Label, Severity};
use frontend::format::{Refusal, format};
use frontend::interpret::{Cause, Code as FunctionCode, Evaluation, arguments_join};
use frontend::laws::FrontendState;
use frontend::loader::{self, Layout, Library};
use frontend::query::names_dump;
use frontend::syntax::{SyntaxTree, Tokens, lex, parse};
use fuzz::checkout;
use fuzz::generate_header::header_random;
use fuzz::generate_ir::module_halves;
use fuzz::generate_shader::{DEPTH_DRIVEN, shader_random};
use fuzz::session::{Script, Transcript};
use harness::intern::{NameId, NameInterner, TypeId, TypePool};
use harness::invariant::LawCheck;
use harness::jobs::{BatchItems, Executor, SimulatedExecutor, ThreadExecutor, batch_run, item_count, lock, map};
use harness::log::Level;
use harness::memory::OutOfMemory;
use harness::sim::{
    DirectoryEntry, EntryKind, Environment, FaultFired, FaultKind, Faults, FileSystem, Platform, ProcessCommand,
    ProcessOutput, ProcessScript, ProgramObservation, ProgramStep, Random, RealClock, RealEnvironment, ScheduledEnd,
    Seed, SeededTest, SimulatedConsole, SimulatedEnvironment, SimulatedProcesses, SimulatedProgram,
    failed_reads_assert, files_remove, seeded_run, seeds_pick, wall_time_clause_runs,
};
use harness::trace::{FaultProbe, SessionOptions, session_begin};
use lsp::language_server::ServerState;
use serde_json::{Value, json};

const FILE_COUNT: u64 = 16;
const FILE_LENGTH_MAX: u64 = 512;
const CORPUS_SEED: Seed = Seed(0x006c_6578);
const CODEGEN_CORPUS_SEED: Seed = Seed(0x0063_6f64_6567_656e);
const CODEGEN_MODULE_COUNT: u64 = 12;
const CODEGEN_FUNCTIONS_MAX: u64 = 5;
const CODEGEN_OBJECT_DIRECTORY: &str = "/project/out/cache";
const CODEGEN_EXECUTABLE_PATH: &str = "/project/out/bin/main";
/// What the link step meets: it writes 13 files, renames one and starts one program, so about one link in three meets a
/// fault.
const LINK_FAULTS: Faults = Faults::STANDARD
    .with(FaultKind::WriteError, 12)
    .with(FaultKind::WriteTorn, 12)
    .with(FaultKind::DiskFull, 6)
    .with(FaultKind::RenameError, 60)
    .with(FaultKind::SpawnError, 60);
/// What a cross-target build of hello meets, which writes two objects: about half the builds meet one, or every build.
const CROSS_FAULTS: [Faults; 2] = [
    Faults::NONE.with(FaultKind::WriteError, 100).with(FaultKind::WriteTorn, 100).with(FaultKind::DiskFull, 100),
    Faults::NONE.with(FaultKind::WriteError, 1000),
];
/// The faults a change of the files reports.
const CHANGE_ERRORS: [FaultKind; 5] =
    [FaultKind::WriteError, FaultKind::WriteTorn, FaultKind::DiskFull, FaultKind::RenameError, FaultKind::SyncError];
/// What a build for a row other than the host's reports at its link.
const CROSS_LINK_PHASE: &str = "not supported yet: P8";
/// The target directory of the `--cfg shuttle` build, apart from the trunk's so neither rebuilds the other.
const SHUTTLE_TARGET_DIRECTORY: &str = "target/shuttle";
/// The schedule test the `--cfg shuttle` build alone holds.
const SHUTTLE_TEST: &str = "r003_shuttle_readers_on_clones";
const INTERN_FILE_COUNT: u64 = 24;
const INTERN_FILE_WORDS_MAX: u64 = 400;
const INTERN_VOCABULARY_SIZE: u64 = 300;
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

fn lex_run(platform: &Platform, schedule: Seed, paths: Vec<PathBuf>) -> Vec<Result<(Vec<u8>, Tokens), String>> {
    stage_run(platform, schedule, paths, |bytes, _| lex(bytes))
}

#[test]
fn lex_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let corpus = corpus_write(&reference_platform);
    let paths: Vec<PathBuf> = corpus.iter().map(|(path, _)| path.clone()).collect();
    let reference: Vec<Tokens> = corpus.iter().map(|(_, bytes)| lex(bytes)).collect();
    let test = SeededTest { target: "simulation", name: "lex_schedules", seeds_full: 100 };
    let mut failed = 0;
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
            let Ok((bytes, tokens)) = output else {
                failed += 1;
                continue;
            };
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
    failed_reads_assert(&test, failed);
}

/// Each file's tokens or its read error, and the order the files ran in.
type LexedInOrder = (Vec<Result<Tokens, String>>, Vec<u32>);

/// Every file of the corpus read and lexed as one item of a batch, its worker's state the bytes read so far, under the
/// schedule of `seed`, which draws the grain too.
fn batch_lex_run(platform: &Platform, seed: Seed, paths: &[PathBuf]) -> LexedInOrder {
    let grain = 1 + u32::try_from(Random::from_seed(seed).below(6)).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let (files, recorded, paths) = (platform.files.clone(), order.clone(), paths.to_vec());
    let items = BatchItems { states: vec![Vec::new()], count: item_count(&paths), grain };
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let executor = SimulatedExecutor::with_clock(seed, platform.clock.clone());
    let mapped = batch_run(&executor, items, move |mut kept: Vec<u8>, claims| {
        while let Some(range) = claims.next_range() {
            for index in range {
                claims.item(index, || {
                    lock(&recorded).push(index);
                    kept.clear();
                    match files.read(&paths[index as usize]) {
                        Ok(bytes) => kept.extend_from_slice(&bytes),
                        Err(error) => panic!("{error}"),
                    }
                    lex(&kept)
                });
            }
        }
    });
    session.end();
    let order = lock(&order).clone();
    (mapped.results().map(|result| result.map_err(|record| record.message)).collect(), order)
}

/// A batch's outputs are those of its items alone at every grain and schedule, a failed read costs its own item, though
/// the worker keeps its state over all of them, and a seed runs the same order twice.
#[test]
fn batch_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let corpus = corpus_write(&reference_platform);
    let paths: Vec<PathBuf> = corpus.iter().map(|(path, _)| path.clone()).collect();
    let reference: Vec<Result<Tokens, String>> = corpus.iter().map(|(_, bytes)| Ok(lex(bytes))).collect();
    let test = SeededTest { target: "simulation", name: "batch_schedules", seeds_full: 100 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        let (outputs, _) = batch_lex_run(&reference_platform, seed, &paths);
        if outputs != reference {
            return Err(format!("a batch lexes differently under schedule {seed:?}"));
        }
        let [(first, first_order), (second, second_order)] = [0, 1].map(|_| {
            let faulted = Platform::simulated(seed, Faults::STANDARD);
            corpus_write(&faulted);
            batch_lex_run(&faulted, seed, &paths)
        });
        if first != second || first_order != second_order {
            return Err(format!("a batch runs differently twice under schedule {seed:?}"));
        }
        for (index, output) in first.iter().enumerate() {
            let is_whole = *output == reference[index];
            let is_prefix =
                |tokens: &Tokens| (0..corpus[index].1.len()).any(|end| lex(&corpus[index].1[..end]) == *tokens);
            if !is_whole && output.as_ref().is_ok_and(|tokens| !is_prefix(tokens)) {
                return Err(format!("file {index} lexes as no prefix of its own under {seed:?}"));
            }
        }
        failed += first.iter().filter(|output| output.is_err()).count();
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// Seeded files of names separated by spaces and newlines, the same for every platform they are written to.
fn names_corpus_write(platform: &Platform) -> Vec<PathBuf> {
    let mut random = Random::from_seed(CORPUS_SEED);
    (0..INTERN_FILE_COUNT)
        .map(|index| {
            let path = PathBuf::from(format!("/project/names_{index}.nl"));
            let mut text = String::new();
            for _ in 0..random.below(INTERN_FILE_WORDS_MAX + 1) {
                let word = random.below(INTERN_VOCABULARY_SIZE);
                text.push_str(&format!("name_{word}{}", if word.is_multiple_of(7) { "_ü" } else { "" }));
                text.push(if random.below(8) == 0 { '\n' } else { ' ' });
            }
            platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
            path
        })
        .collect()
}

/// One schedule's interning: each file's words and their ids, or its read error, and the interner's spellings with
/// their ids.
struct InternOutput {
    files: Vec<Result<Vec<(String, NameId)>, String>>,
    spellings: Vec<(String, NameId)>,
}

/// Every file read through the platform's `FileSystem` and its words interned, one job per file on a
/// `SimulatedExecutor` of `schedule`, each read a fault point.
fn intern_run(platform: &Platform, schedule: Seed, paths: Vec<PathBuf>) -> InternOutput {
    let interner = Arc::new(NameInterner::new());
    let job_interner = interner.clone();
    let words_intern = move |bytes: &[u8], _: &str| -> Vec<(String, NameId)> {
        let text = String::from_utf8_lossy(bytes);
        text.split_whitespace().map(|word| (word.to_owned(), job_interner.intern(word))).collect()
    };
    let files = stage_run(platform, schedule, paths, words_intern)
        .into_iter()
        .map(|output| output.map(|(_, words)| words))
        .collect();
    let spellings = interner.names_by_spelling().into_iter().map(|(name, id)| (name.to_owned(), id)).collect();
    InternOutput { files, spellings }
}

/// Each word's id reads back the word, and the spellings are exactly the words read, each with one id.
fn intern_output_check(output: &InternOutput) -> Result<(), String> {
    let mut words: Vec<(&str, NameId)> = Vec::new();
    for words_of_file in output.files.iter().flatten() {
        words.extend(words_of_file.iter().map(|(word, id)| (word.as_str(), *id)));
    }
    words.sort_unstable_by(|left, right| left.0.cmp(right.0));
    words.dedup_by(|right, left| left.0 == right.0 && left.1 == right.1);
    let spellings: Vec<(&str, NameId)> = output.spellings.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    if words != spellings {
        return Err("the interned spellings are not the words read, each with one id".into());
    }
    Ok(())
}

#[test]
fn intern_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let paths = names_corpus_write(&reference_platform);
    let reference = intern_run(&reference_platform, Seed(0), paths.clone());
    intern_output_check(&reference).expect("the reference run interns every word once");
    let reference_spellings: Vec<&str> = reference.spellings.iter().map(|(name, _)| name.as_str()).collect();
    let test = SeededTest { target: "simulation", name: "intern_schedules", seeds_full: 100 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        for faults in [Faults::NONE, Faults::STANDARD] {
            let [first, second] = [0, 1].map(|_| {
                let platform = Platform::simulated(seed, faults);
                names_corpus_write(&platform);
                intern_run(&platform, seed, paths.clone())
            });
            intern_output_check(&first)?;
            if first.spellings != second.spellings || first.files != second.files {
                return Err(format!("schedule {seed:?} maps ids to names differently in two runs"));
            }
            failed += first.files.iter().filter(|file| file.is_err()).count();
            let spellings: Vec<&str> = first.spellings.iter().map(|(name, _)| name.as_str()).collect();
            if faults == Faults::NONE && spellings != reference_spellings {
                return Err(format!("schedule {seed:?} interns other names than the reference"));
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// A key as types have them: a leaf naming a word, or two earlier types.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum PoolKey {
    Word(NameId),
    Pair(TypeId, TypeId),
}

/// The canonical text of a type, the stable key its id is never compared for.
fn pool_text(names: &NameInterner, pool: &TypePool<PoolKey>, id: TypeId) -> String {
    match *pool.key(id) {
        PoolKey::Word(word) => names.name(word).to_owned(),
        PoolKey::Pair(left, right) => {
            format!("({} {})", pool_text(names, pool, left), pool_text(names, pool, right))
        }
    }
}

/// Every file's words interned as leaves and each two neighbours as a pair, one job per file: each file's types as
/// their canonical texts, or its read error, and the pool's count.
fn type_pool_run(platform: &Platform, schedule: Seed, paths: Vec<PathBuf>) -> (Vec<Result<Vec<String>, String>>, u64) {
    let (names, pool) = (Arc::new(NameInterner::new()), Arc::new(TypePool::new([])));
    let (job_names, job_pool) = (names.clone(), pool.clone());
    let types_intern = move |bytes: &[u8], _: &str| -> Vec<TypeId> {
        let text = String::from_utf8_lossy(bytes);
        let words: Vec<TypeId> =
            text.split_whitespace().map(|word| job_pool.intern(PoolKey::Word(job_names.intern(word)))).collect();
        let pairs = words.windows(2).map(|pair| job_pool.intern(PoolKey::Pair(pair[0], pair[1]))).collect::<Vec<_>>();
        [words, pairs].concat()
    };
    let texts = stage_run(platform, schedule, paths, types_intern)
        .into_iter()
        .map(|output| output.map(|(_, ids)| ids.into_iter().map(|id| pool_text(&names, &pool, id)).collect()))
        .collect();
    (texts, pool.type_count())
}

/// Every schedule gives each file the same types, one id per distinct key, whatever ids they got; a faulted read costs
/// that file alone.
#[test]
fn type_pool_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let paths = names_corpus_write(&reference_platform);
    let (reference, _) = type_pool_run(&reference_platform, Seed(0), paths.clone());
    let test = SeededTest { target: "simulation", name: "type_pool_schedules", seeds_full: 100 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        for faults in [Faults::NONE, Faults::STANDARD] {
            let platform = Platform::simulated(seed, faults);
            names_corpus_write(&platform);
            let (files, count) = type_pool_run(&platform, seed, paths.clone());
            failed += files.iter().filter(|file| file.is_err()).count();
            let mut distinct: Vec<&String> = files.iter().flatten().flatten().collect();
            distinct.sort_unstable();
            distinct.dedup();
            if distinct.len() as u64 != count {
                return Err(format!("{count} ids for {} distinct types", distinct.len()));
            }
            if faults == Faults::NONE && files != reference {
                return Err(format!("schedule {seed:?} gives a file other types than the reference"));
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// Program-shaped words for the parser's files: whole declarations, some cut short by a faulted read.
const PARSE_WORDS: &[&str] = &[
    "const x := f(a, b);\n",
    "let mut total: u64 = 0;\n",
    "const g := fn(item: u32) -> u32 {\n    return item * 2;\n};\n",
    "if a < b { go(); } else { stop(); }\n",
    "switch shape { case .a(x): { x }; case _: {}; }\n",
    "for value in values |> iter.map(fn(v) v + 1) {\n    total += value;\n}\n",
    "// note\n",
    "const S := struct { a: u32; } requires a > 0;\n",
    "x = -1;\n",
    "(",
    "}",
];

/// Whole declarations without a syntax error, so most of the formatter's files format.
const FORMAT_WORDS: &[&str] = &[
    "const x := f(a,b);\n",
    "let mut total: u64=0;\n",
    "const g := fn(item: u32)->u32 {\nreturn item*2;\n};\n",
    "const h := fn() {\nif a<b { go(); } else { stop(); }\n};\n",
    "const n := 0XffP3 + 1E9;\n",
    "// note\n",
    "\n",
    "const S := struct { a: u32; }\nrequires a > 0;\n",
    "const p := .{x=1,y = 2};\n",
];

/// Seeded files of `words` under `/project`, each starting with its scope line.
fn words_corpus_write(platform: &Platform, words: &[&str], stream: u64) -> Vec<(PathBuf, Vec<u8>)> {
    let mut random = Random::from_seed(CORPUS_SEED.stream(stream));
    (0..FILE_COUNT)
        .map(|index| {
            let path = PathBuf::from(format!("/project/file_{index}.nl"));
            let length = random.below(FILE_LENGTH_MAX + 1);
            let mut bytes = format!("scope file_{index};\n").into_bytes();
            while (bytes.len() as u64) < length {
                bytes.extend_from_slice(words[random.below(words.len() as u64) as usize].as_bytes());
            }
            platform.files.write(&path, &bytes).expect("the simulated file system writes");
            (path, bytes)
        })
        .collect()
}

fn parse_corpus_write(platform: &Platform) -> Vec<(PathBuf, Vec<u8>)> {
    words_corpus_write(platform, PARSE_WORDS, 1)
}

fn format_corpus_write(platform: &Platform) -> Vec<(PathBuf, Vec<u8>)> {
    words_corpus_write(platform, FORMAT_WORDS, 2)
}

/// `stage` over every file, read through the platform's `FileSystem`, one job per file on a `SimulatedExecutor`,
/// inside a trace session, so each read is a fault point; each output beside the bytes read.
fn stage_run<Output, Stage>(
    platform: &Platform,
    schedule: Seed,
    paths: Vec<PathBuf>,
    stage: Stage,
) -> Vec<Result<(Vec<u8>, Output), String>>
where
    Output: Send + 'static,
    Stage: Fn(&[u8], &str) -> Output + Send + Sync + 'static,
{
    let files: Arc<dyn FileSystem> = platform.files.clone();
    let work = Arc::new(move |path: PathBuf| {
        let bytes = files.read(Path::new(&path)).map_err(|error| error.to_string())?;
        let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        let output = stage(&bytes, &stem);
        Ok((bytes, output))
    });
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let outputs = map(&SimulatedExecutor::with_clock(schedule, platform.clock.clone()), paths, work)
        .into_iter()
        .map(|result| result.map_err(|record| record.message).and_then(|output| output))
        .collect();
    session.end();
    outputs
}

fn file_parse(bytes: &[u8], stem: &str) -> SyntaxTree {
    parse(bytes, FileId(0), stem)
}

fn file_format(bytes: &[u8], stem: &str) -> Result<Vec<u8>, Refusal> {
    format(bytes, FileId(0), stem)
}

fn parse_run(platform: &Platform, schedule: Seed, paths: Vec<PathBuf>) -> Vec<Result<(Vec<u8>, SyntaxTree), String>> {
    stage_run(platform, schedule, paths, file_parse)
}

#[test]
fn parse_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let corpus = parse_corpus_write(&reference_platform);
    let paths: Vec<PathBuf> = corpus.iter().map(|(path, _)| path.clone()).collect();
    let stem = |index: usize| format!("file_{index}");
    let reference: Vec<SyntaxTree> =
        corpus.iter().enumerate().map(|(index, (_, bytes))| parse(bytes, FileId(0), &stem(index))).collect();
    let test = SeededTest { target: "simulation", name: "parse_schedules", seeds_full: 100 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        let outputs = parse_run(&reference_platform, seed, paths.clone());
        for (index, output) in outputs.iter().enumerate() {
            match output {
                Ok((_, tree)) if *tree == reference[index] => {}
                _ => return Err(format!("file {index} parses differently under schedule {seed:?}")),
            }
        }
        let faulted = Platform::simulated(seed, Faults::STANDARD);
        parse_corpus_write(&faulted);
        for (index, output) in parse_run(&faulted, seed, paths.clone()).into_iter().enumerate() {
            let Ok((bytes, tree)) = output else {
                failed += 1;
                continue;
            };
            if !corpus[index].1.starts_with(&bytes) {
                return Err(format!("file {index} reads bytes that are not a prefix of its own under {seed:?}"));
            }
            let expected = if bytes.len() == corpus[index].1.len() {
                reference[index].clone()
            } else {
                parse(&bytes, FileId(0), &stem(index))
            };
            if tree != expected {
                return Err(format!("file {index} parses differently after a faulted read under {seed:?}"));
            }
            if frontend::format::print(&tree, &bytes).as_deref() != Ok(&bytes[..]) {
                return Err(format!("file {index} does not print back after a faulted read under {seed:?}"));
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// The project the loader's scenarios load: a root importing four parts, the parts importing each other and the root
/// back, R-024, each declaring functions, a type and a constant.
pub const PART_COUNT: usize = 8;
pub const ROOT_PATH: &str = "/project/main.nl";

pub fn part_path(index: usize) -> PathBuf {
    PathBuf::from(format!("/project/part_{index}.nl"))
}

/// The parts the file of `index` imports, `None` the root, each once, since a scope binds a name once, R-210.
pub fn part_imports(index: Option<usize>) -> Vec<usize> {
    match index {
        None => (0..4).collect(),
        Some(index) => {
            let mut imports = vec![(index * 3 + 1) % PART_COUNT, (index + 5) % PART_COUNT];
            imports.dedup();
            imports
        }
    }
}

/// The checkout's `std/` files on the platform at `STD_PATH`, and the platform's environment naming it.
pub fn std_write(platform: Platform) -> Platform {
    checkout::std_write(platform.files.as_ref(), Path::new(STD_PATH));
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    Platform { environment: Arc::new(environment), ..platform }
}

pub fn project_write(platform: &Platform) {
    let file = |index: Option<usize>| {
        let name = index.map_or("main".to_owned(), |index| format!("part_{index}"));
        let mut text = format!("scope {name};\n\n");
        for import in part_imports(index) {
            text.push_str(&format!("const part_{import} := scope \"part_{import}\";\n"));
        }
        if index.is_some() {
            text.push_str("const main := scope \"main\";\n");
        }
        text.push_str(&format!(
            "\nconst add := fn(a: u32, b: u32) -> u32 {{\n    return a + b;\n}};\n\n\
             const add := fn(a: u8) -> u8 {{ return a; }};\n\nconst Pair := struct {{ a: u32; }};\n\n\
             const LIMIT := {};\n",
            index.unwrap_or(99)
        ));
        text
    };
    for index in std::iter::once(None).chain((0..PART_COUNT).map(Some)) {
        let path = index.map_or(PathBuf::from(ROOT_PATH), part_path);
        platform.files.write(&path, file(index).as_bytes()).expect("the simulated file system writes");
    }
}

/// A load as a comparable value: per file in load order its path, round, read outcome, summary entries, signature
/// copies and diagnostic codes.
fn load_outcome(platform: &Platform, schedule: Seed) -> Result<Vec<String>, String> {
    let layout =
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") };
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let executor = SimulatedExecutor::with_clock(schedule, platform.clock.clone());
    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile)
    }));
    session.end();
    let loaded = loaded.map_err(|_| format!("the load crashed under schedule {schedule:?}"))?;
    let database = &loaded.database;
    let mut outcome = Vec::new();
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        let summary = database.file_summary(file);
        let status = match database.text(file) {
            SourceText::Read(bytes) => format!("read {}", bytes.len()),
            SourceText::Failed(error) => format!("failed {error}"),
        };
        let mut line = format!("{} round {} {status}", database.path(file).display(), loaded_file.round);
        for &declaration in &summary.declarations {
            let key = database.declaration_key(declaration);
            let signature = database.signature_syntax(declaration).map(|syntax| syntax.source.clone());
            line.push_str(&format!(" | {} {} {:?}", key.name, key.ordinal, signature.map(String::from_utf8)));
        }
        let codes: Vec<Code> = loaded.diagnostics(file).iter().map(|diagnostic| diagnostic.code).collect();
        line.push_str(&format!(" | {codes:?}"));
        outcome.push(line);
    }
    Ok(outcome)
}

#[test]
fn load_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    project_write(&reference_platform);
    let reference = load_outcome(&reference_platform, Seed(0)).expect("the fault-free load runs");
    assert_eq!(reference.len(), PART_COUNT + 1, "every file loads: {reference:#?}");
    let test = SeededTest { target: "simulation", name: "load_schedules", seeds_full: 100 };
    let mut failed_reads = 0;
    seeded_run(&test, |seed| {
        if load_outcome(&reference_platform, seed)? != reference {
            return Err(format!("the load differs under schedule {seed:?}"));
        }
        let faulted = Platform::simulated(seed, Faults::STANDARD);
        project_write(&faulted);
        let outcome = load_outcome(&faulted, seed)?;
        let path_of = |line: &str| line.split(' ').next().unwrap_or_default().to_owned();
        let loaded: Vec<String> = outcome.iter().map(|line| path_of(line)).collect();
        let vanished = reference.iter().map(|line| path_of(line)).filter(|path| !loaded.contains(path)).count();
        let unresolved = outcome.iter().map(|line| line.matches("ImportUnresolved").count()).sum::<usize>();
        if unresolved > vanished {
            return Err(format!("{unresolved} imports unresolved but {vanished} files vanished under {seed:?}"));
        }
        let failed = outcome.iter().any(|line| line.contains(" failed "));
        failed_reads += vanished + outcome.iter().filter(|line| line.contains(" failed ")).count();
        if vanished > 0 && unresolved == 0 && !failed {
            return Err(format!("{vanished} files vanished with no import's diagnostic or failed read under {seed:?}"));
        }
        for line in &outcome {
            let path = path_of(line);
            // A file that vanished between the import and its read is the importer's N0007, beside its own codes.
            let line = &line
                .replace(", ImportUnresolved", "")
                .replace("ImportUnresolved, ", "")
                .replace("[ImportUnresolved]", "[]");
            if line.contains(" failed ") {
                if !line.ends_with(&format!("| {:?}", [Code::ReadFailed])) {
                    return Err(format!("{path} failed to read without exactly its one N0002: {line}"));
                }
            } else if !reference.contains(line) {
                let expected = reference.iter().find(|reference| reference.starts_with(&format!("{path} ")));
                let same_but_round = expected.is_some_and(|expected| {
                    let without_round = |text: &str| text.split(" read ").nth(1).map(str::to_owned);
                    without_round(expected) == without_round(line)
                });
                if !same_but_round {
                    return Err(format!("{path} read but loads differently under {seed:?}: {line}"));
                }
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed_reads);
}

#[test]
fn format_schedules() {
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let corpus = format_corpus_write(&reference_platform);
    let paths: Vec<PathBuf> = corpus.iter().map(|(path, _)| path.clone()).collect();
    let stem = |index: usize| format!("file_{index}");
    let reference: Vec<Result<Vec<u8>, Refusal>> =
        corpus.iter().enumerate().map(|(index, (_, bytes))| file_format(bytes, &stem(index))).collect();
    let refused: Vec<String> =
        reference.iter().filter_map(|output| output.as_ref().err()).map(|refusal| refusal.to_string()).collect();
    assert!(refused.is_empty(), "every file formats: {refused:?}");
    let test = SeededTest { target: "simulation", name: "format_schedules", seeds_full: 100 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        let outputs = stage_run(&reference_platform, seed, paths.clone(), file_format);
        for (index, output) in outputs.iter().enumerate() {
            match output {
                Ok((_, formatted)) if *formatted == reference[index] => {}
                _ => return Err(format!("file {index} formats differently under schedule {seed:?}")),
            }
        }
        let faulted = Platform::simulated(seed, Faults::STANDARD);
        format_corpus_write(&faulted);
        for (index, output) in stage_run(&faulted, seed, paths.clone(), file_format).into_iter().enumerate() {
            let Ok((bytes, formatted)) = output else {
                failed += 1;
                continue;
            };
            if !corpus[index].1.starts_with(&bytes) {
                return Err(format!("file {index} reads bytes that are not a prefix of its own under {seed:?}"));
            }
            let expected = if bytes.len() == corpus[index].1.len() {
                reference[index].clone()
            } else {
                file_format(&bytes, &stem(index))
            };
            if formatted != expected {
                return Err(format!("file {index} formats differently after a faulted read under {seed:?}"));
            }
            if let Ok(output) = &formatted
                && file_format(output, &stem(index)).as_ref() != Ok(output)
            {
                return Err(format!("file {index} formats again to something else under {seed:?}"));
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// `nya format` over the corpus and one file that does not parse, from the seed's schedule: its exit code, output and
/// error text.
fn format_command_run(platform: &Platform, seed: Seed) -> (u8, Vec<u8>, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments = ["format", "/project", "-compiler_seed", &seed.0.to_string()].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    (code, console.output(), String::from_utf8_lossy(&console.error()).into_owned())
}

/// `nya format` over a directory writes what the formatter gives under every schedule, with one output; under faulted
/// reads and writes every file is as it was or formatted whole, nothing stays beside one, a run exiting 0 or 1 failed
/// no write, and the next run without faults finishes the work.
#[test]
fn format_command_schedules() {
    let broken = (PathBuf::from("/project/broken.nl"), b"scope broken;\nconst a := (;\n".to_vec());
    let project = |platform: &Platform| {
        let mut files: Vec<(PathBuf, Vec<u8>)> = format_corpus_write(platform);
        platform.files.write(&broken.0, &broken.1).expect("the simulated file system writes");
        files.push(broken.clone());
        files
    };
    // A file with syntax errors stays as it was.
    let expected = |(path, bytes): &(PathBuf, Vec<u8>)| {
        let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        if file_parse(bytes, &stem).has_errors() {
            return bytes.clone();
        }
        file_format(bytes, &stem).expect("every file formats")
    };
    let reference_platform = Platform::simulated(Seed(0), Faults::NONE);
    let wanted: Vec<Vec<u8>> = project(&reference_platform).iter().map(expected).collect();
    let reference = format_command_run(&reference_platform, Seed(0));
    assert_eq!(reference.0, 1, "the broken file fails the run: {}", reference.2);
    let test = SeededTest { target: "simulation", name: "format_command_schedules", seeds_full: 100 };
    seeded_run(&test, |seed| {
        let platform = Platform::simulated(seed, Faults::NONE);
        let files = project(&platform);
        if format_command_run(&platform, seed) != reference {
            return Err(format!("the command's result differs under schedule {seed:?}"));
        }
        let texts = |platform: &Platform| -> Vec<Option<Vec<u8>>> {
            files.iter().map(|(path, _)| platform.files.read(path).ok()).collect()
        };
        let all: Vec<Option<Vec<u8>>> = wanted.iter().cloned().map(Some).collect();
        if texts(&platform) != all {
            return Err(format!("the files differ from the formatter's output under schedule {seed:?}"));
        }
        let simulated = Platform::simulated(seed, Faults::STANDARD);
        project(&simulated);
        let (code, _, error) = format_command_run(&simulated, seed);
        let write_failed = fault_first(&simulated, &CHANGE_ERRORS).is_some();
        // A file that is not read again right before its rename is not written either.
        let read_failures = [FaultKind::ReadError, FaultKind::ReadShort, FaultKind::FileMissing, FaultKind::ListError];
        let read_failed = fault_first(&simulated, &read_failures).is_some();
        if !matches!(code, 1 | 3) || write_failed && code != 3 || code == 3 && !write_failed && !read_failed {
            return Err(format!("exit {code} with a failed write {write_failed} under {seed:?}: {error}"));
        }
        for ((path, original), (now, wanted)) in files.iter().zip(texts(&simulated).iter().zip(&wanted)) {
            if now.as_ref() != Some(original) && now.as_ref() != Some(wanted) {
                return Err(format!("{} is neither its old text nor its formatted one under {seed:?}", path.display()));
            }
        }
        let count = simulated.files.read_dir(Path::new("/project")).map_err(|error| error.to_string())?.len();
        if count != files.len() {
            return Err(format!("{count} files stand in /project, not {}, under {seed:?}", files.len()));
        }
        let healthy = Platform::simulated(seed, Faults::NONE);
        for ((path, _), bytes) in files.iter().zip(texts(&simulated)) {
            healthy.files.write(path, &bytes.unwrap_or_default()).map_err(|error| error.to_string())?;
        }
        let (code, _, error) = format_command_run(&healthy, seed);
        if code != 1 || texts(&healthy) != all {
            return Err(format!("the next run does not finish the work under {seed:?}: exit {code}: {error}"));
        }
        Ok(())
    });
}

/// A command that rewrites files, `nya format` or `nya fix`, whose process ends at a change it makes: `files_check` tells
/// a file that is neither its old text nor its new one whole, and `finish` runs the command again over what was left.
struct EndedCommand<'case> {
    platform_build: &'case dyn Fn() -> Platform,
    run: &'case dyn Fn(&Platform),
    files_check: &'case dyn Fn(&Platform) -> Result<(), String>,
    finish: &'case dyn Fn(&Platform) -> Result<(), String>,
}

impl EndedCommand<'_> {
    /// Ends the process, or its power, at each change in turn and gives how many changes the whole run makes.
    fn every_change_end(&self) -> Result<u64, String> {
        for change in 0.. {
            for power_loss in [false, true] {
                let platform = (self.platform_build)();
                platform.faults.end_schedule(ScheduledEnd { change, power_loss });
                (self.run)(&platform);
                if !platform.faults.is_ended() {
                    return Ok(change);
                }
                let fired = platform.faults.fired();
                let at = |failure: String| format!("change {change}, {fired:?}: {failure}");
                (self.files_check)(&platform).map_err(at)?;
                platform.faults.restart();
                (self.finish)(&platform).map_err(at)?;
            }
        }
        unreachable!("a run makes finitely many changes")
    }
}

/// `nya format` ended at any change it makes, by a signal or with the machine, leaves every file its old text or its
/// formatted one, and the next run finishes the work.
#[test]
fn format_command_ended_at_every_change_leaves_whole_files() {
    let test = SeededTest::new("simulation", "format_command_ended_at_every_change_leaves_whole_files", 4);
    seeded_run(&test, |seed| {
        let platform_build = || {
            let platform = Platform::simulated(seed, Faults::NONE);
            for (path, before, _) in FORMAT_FILES {
                platform.files.write(Path::new(path), before.as_bytes()).expect("the simulated file system writes");
            }
            platform
        };
        let run = |platform: &Platform| drop(format_command_run(platform, seed));
        let finish = |platform: &Platform| {
            let (code, _, error) = format_command_run(platform, seed);
            let formatted = FORMAT_FILES.iter().all(|(path, _, after)| {
                platform.files.read(Path::new(path)).is_ok_and(|text| text == after.as_bytes())
            });
            if code != 0 || !formatted {
                return Err(format!("the next run does not finish the work: exit {code}: {error}"));
            }
            Ok(())
        };
        let files_check = |platform: &Platform| whole_files_check(platform, &FORMAT_FILES);
        let changes =
            EndedCommand { platform_build: &platform_build, run: &run, files_check: &files_check, finish: &finish }
                .every_change_end()?;
        // A write, its sync and a rename for each file, then one sync of their directory.
        if changes != 3 * FORMAT_FILES.len() as u64 + 1 {
            Err(format!("the run makes {changes} changes"))
        } else {
            Ok(())
        }
    });
}

/// Files among which someone else saves `path` right before the read or write numbered `at`.
struct SavedDuringRun {
    files: Arc<dyn FileSystem>,
    at: u64,
    path: &'static str,
    operations: AtomicU64,
}

impl SavedDuringRun {
    fn operation_count(&self) -> io::Result<()> {
        if self.operations.fetch_add(1, Ordering::Relaxed) == self.at {
            self.files.write(Path::new(self.path), SAVED.as_bytes())?;
        }
        Ok(())
    }
}

impl FileSystem for SavedDuringRun {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        self.operation_count()?;
        self.files.read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.operation_count()?;
        self.files.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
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

/// What someone else saves, and its formatted form for a save made before the run reads the file.
const SAVED: &str = "scope saved;\nconst saved:=4;\n";
const SAVED_FORMATTED: &str = "scope saved;\nconst saved := 4;\n";

/// One of the files is saved at a moment of the run the seed draws: the save stands, as it was or formatted, the run
/// exits 3 and names the file when it had read it before, the other files are formatted, and nothing stays beside them.
#[test]
fn format_command_keeps_a_save_made_between_the_read_and_the_rename() {
    const OPERATIONS: u64 = 3 * FORMAT_FILES.len() as u64;
    let test = SeededTest::new(
        "simulation",
        "format_command_keeps_a_save_made_between_the_read_and_the_rename",
        8 * OPERATIONS,
    );
    let mut refused = 0;
    seeded_run(&test, |seed| {
        let platform = Platform::simulated(seed, Faults::NONE);
        for (path, before, _) in FORMAT_FILES {
            platform.files.write(Path::new(path), before.as_bytes()).expect("the simulated file system writes");
        }
        let mut random = Random::from_seed(seed);
        let (saved_path, _, _) = FORMAT_FILES[random.below(FORMAT_FILES.len() as u64) as usize];
        let at = random.below(OPERATIONS);
        let files =
            SavedDuringRun { files: platform.files.clone(), at, path: saved_path, operations: AtomicU64::new(0) };
        let (code, output, _) = format_command_run(&Platform { files: Arc::new(files), ..platform.clone() }, seed);
        let output = String::from_utf8_lossy(&output);
        let told = output.contains(&format!("`{saved_path}` was not written: it changed during the run"));
        if code != if told { 3 } else { 0 } {
            return Err(format!("exit {code} where {saved_path} is saved at {at}: {output}"));
        }
        refused += u64::from(told);
        for (path, _, after) in FORMAT_FILES {
            let text = platform.files.read(Path::new(path)).map_err(|error| error.to_string())?;
            let is_right = if path == saved_path {
                text == SAVED.as_bytes() || !told && text == SAVED_FORMATTED.as_bytes()
            } else {
                text == after.as_bytes()
            };
            if !is_right {
                let text = String::from_utf8_lossy(&text);
                return Err(format!("{path} holds {text:?} where {saved_path} is saved at {at}: {output}"));
            }
        }
        let count = platform.files.read_dir(Path::new("/project")).map_err(|error| error.to_string())?.len();
        if count == FORMAT_FILES.len() { Ok(()) } else { Err(format!("{count} files stand in /project")) }
    });
    assert!(refused > 0 || seeds_pick(&test, &RealEnvironment::new()).len() == 1, "no seed saves a file already read");
}

const FORMAT_FILES: [(&str, &str, &str); 3] = [
    ("/project/first.nl", "scope first;\nconst a:=1;\n", "scope first;\nconst a := 1;\n"),
    ("/project/second.nl", "scope second;\nconst b:=2;\n", "scope second;\nconst b := 2;\n"),
    ("/project/third.nl", "scope third;\nconst c:=3;\n", "scope third;\nconst c := 3;\n"),
];

/// Names a file that holds neither its text before nor the one after, whole.
fn whole_files_check(platform: &Platform, files: &[(&str, &str, &str)]) -> Result<(), String> {
    for (path, before, after) in files {
        let text = platform.files.read(Path::new(path)).map_err(|error| error.to_string())?;
        if text != before.as_bytes() && text != after.as_bytes() {
            return Err(format!("{path} holds neither text: {:?}", String::from_utf8_lossy(&text)));
        }
    }
    Ok(())
}

/// Hello and a program of every form week 4 checks, beside the checkout's `std/`, under one seed's schedule: per
/// file, its path, its diagnostics' codes with every label's file and bytes, and each function's statements and the
/// functions it calls, or the crash.
fn check_outcome(platform: &Platform, schedule: Seed) -> Result<Vec<String>, String> {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let executor = SimulatedExecutor::with_clock(schedule, platform.clock.clone());
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let loaded = loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile);
        let database = &loaded.database;
        let mut lines = Vec::new();
        for loaded_file in &loaded.files {
            let file = loaded_file.file;
            let mut line = format!("{}", database.path(file).display());
            for diagnostic in loaded.diagnostics(file).iter().chain(&database.file_check_diagnostics(file)) {
                line.push_str(&format!(" | {}", diagnostic.code));
                for Label { span, .. } in &diagnostic.labels {
                    let named = database.path(database.diagnostic_file(file, span.file));
                    line.push_str(&format!(" {}:{}..{}", named.display(), span.start, span.end));
                }
            }
            for &declaration in &database.file_summary(file).declarations {
                if let Some(input) = database.function_input(declaration) {
                    let callees = input.body.callees.iter().map(|&callee| database.instance_symbol(callee));
                    let callees: Vec<String> = callees.collect();
                    line.push_str(&format!(" | {} {:?} {callees:?}", input.symbol, input.body.statements));
                }
            }
            lines.push(line);
        }
        lines
    }));
    session.end();
    outcome.map_err(|_| format!("the check crashed under schedule {schedule:?}"))
}

const CHECK_SOURCE: &str = "scope main;\n\nconst io := scope \"std/io\";\nconst meta := scope \"std/meta\";\n\nconst LIMIT := 7;\nconst PAIRS: Pair[2] = .{ .{ left = LIMIT * 2, right = 1 }, .{ left = 3, right = LIMIT } };\n\n\
    const Pair := struct {\n    left: u32;\n    right: u64;\n};\n\n\
    const sum := fn(pair: Pair) -> u64 {\n    return u64.(pair.left) + pair.right + PAIRS[1].right;\n};\n\n\
    const wrong := fn(count: u64) -> u8 {\n    return u8.(count);\n};\n\n\
    const wrong_text := fn() {\n    io.println(5);\n};\n\n\
    const swapped := fn(pair: *mut Pair) -> Pair {\n    let before: Pair = pair;\n    pair.right = 1;\n    \
    *pair = .{ right = u64.(before.left), left = pair.left };\n    return pair;\n};\n\n\
    const turns := fn(count: u64) -> u64 {\n    let mut turn: u64 = 0;\n    return block:found {\n        \
    loop limit iterations LIMIT {\n            turn = turn + 1;\n            switch turn {\n                \
    case n if n > count: { break found n; };\n                case _: {};\n            }\n        }\n    };\n};\n\n\
    const mixed := fn(lanes: f32x4, scale: f32) -> f64 {\n    let mut sum: f64 = 0;\n    \
    defer sum = 0;\n    let turned: f32x2 = .{ scale, lanes.w };\n    let list: f32[2] = .{ 0.5, scale };\n    \
    let cleared := meta.zero(Pair);\n    sum = (lanes.xy * turned).y + list[cleared.right];\n    return sum;\n};\n\n\
    const main := fn() {\n    const text_same := fn(text: String) -> String {\n        return text;\n    };\n    \
    io.println(text_same(\"hello, world\"));\n};\n";

/// The instructions of each module of the program at `ROOT_PATH`, which the IR verifier accepts, under one seed's
/// schedule; `None` when a read failed, which leaves nothing to lower.
fn lower_outcome(platform: &Platform, schedule: Seed) -> Result<Option<Vec<String>>, String> {
    // A read is a fault point only inside a session.
    let _session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let executor = SimulatedExecutor::with_clock(schedule, platform.clock.clone());
    let mut loaded = loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile);
    loaded.database.code_hasher_install(lower::function_hash);
    let database = &loaded.database;
    for loaded_file in &loaded.files {
        let file = loaded_file.file;
        if !loaded.diagnostics(file).is_empty() || !database.file_check_diagnostics(file).is_empty() {
            return Ok(None);
        }
    }
    loaded.database.functions_lower(&executor);
    let modules = lower::program_lower(&loaded, Path::new(ROOT_PATH), |path| path.display().to_string());
    let mut lines = Vec::new();
    for module in &modules {
        module_verify(module).map_err(|error| format!("the IR breaks a rule under schedule {schedule:?}: {error}"))?;
        lines.extend(module.items().iter().map(|item| format!("{} {}", module.name, item.line())));
    }
    Ok(Some(lines))
}

/// A program of three files under seeded schedules lowers to one IR, which verifies; under the standard faults it
/// lowers to the same or, a read having failed, to nothing.
#[test]
fn lower_schedules() {
    let written = |platform: Platform| {
        let platform = std_write(platform);
        for (path, text) in board_program::program_files(2) {
            let path = Path::new("/project").join(path);
            platform.files.write(&path, text.as_bytes()).expect("the simulated file system writes");
        }
        platform
    };
    let platform = written(Platform::simulated(Seed(0), Faults::NONE));
    let reference = lower_outcome(&platform, Seed(0)).expect("the fault-free program lowers");
    assert!(reference.as_ref().is_some_and(|lines| !lines.is_empty()), "the program checks clean");
    let test = SeededTest { target: "simulation", name: "lower_schedules", seeds_full: 40 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        if lower_outcome(&platform, seed)? != reference {
            return Err(format!("the IR differs under schedule {seed:?}"));
        }
        match lower_outcome(&written(Platform::simulated(seed, Faults::STANDARD)), seed)? {
            None => failed += 1,
            lowered if lowered != reference => return Err(format!("the IR differs under the faults of {seed:?}")),
            _ => {}
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// The checker over `std/` and a program under seeded schedules gives one outcome, the one of the first schedule;
/// under the standard faults it never crashes, and a file that failed to read gives its one diagnostic and the
/// checker none for it.
#[test]
fn check_schedules() {
    let reference_platform = std_write(Platform::simulated(Seed(0), Faults::NONE));
    reference_platform.files.write(Path::new(ROOT_PATH), CHECK_SOURCE.as_bytes()).expect("the file system writes");
    let reference = check_outcome(&reference_platform, Seed(0)).expect("the fault-free check runs");
    assert!(
        reference[0].contains(&format!("{} ", Code::ConversionInvalid)),
        "the narrowing is one error: {reference:?}"
    );
    let io_path = Path::new(STD_PATH).join("io.nl");
    let io_source = reference_platform.files.read(&io_path).expect("std/io reads");
    let parameter = "text: String";
    let declared = [b"pub const println := fn(", parameter.as_bytes()].concat();
    let start = io_source.windows(declared.len()).position(|window| window == declared).expect("println's text")
        + declared.len()
        - parameter.len();
    assert!(
        reference[0].contains(&format!(" {}:{start}..{}", io_path.display(), start + parameter.len())),
        "the mismatched argument names its parameter in std/io: {reference:?}"
    );
    let test = SeededTest::new("simulation", "check_schedules", 100);
    let mut failed = 0;
    seeded_run(&test, |seed| {
        if check_outcome(&reference_platform, seed)? != reference {
            return Err(format!("the check differs under schedule {seed:?}"));
        }
        let faulted = std_write(Platform::simulated(seed, Faults::STANDARD));
        faulted.files.write(Path::new(ROOT_PATH), CHECK_SOURCE.as_bytes()).expect("the file system writes");
        for line in check_outcome(&faulted, seed)? {
            if !line.contains(&Code::ReadFailed.to_string()) {
                continue;
            }
            failed += 1;
            if line.matches(" | N").count() != 1 {
                return Err(format!("a failed read gives more than its one diagnostic under {seed:?}: {line}"));
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

const USES_PATHS: [&str; 2] = [ROOT_PATH, "/project/money.nl"];
const USES_SOURCES: [&str; 2] = [
    "scope main;\n\nconst money := scope \"money\";\nconst .{ Price } := scope \"money\";\n\n\
    const (_ * _) := fn(count: u32, price: money.Price) -> money.Price {\n    return price * count;\n};\n\n\
    const Price.half := fn(price: Price) -> u8 {\n    return 1;\n};\n\n\
    const pick := fn(value: u16) -> u8 {\n    return 1;\n};\n\n\
    const pick := fn(value: b8) -> u64 {\n    return 2;\n};\n\n\
    const f := fn(price: money.Price, small: u8, wide: u32) -> u64 {\n    \
    let total := (3 * price) + (price * (wide + small));\n    return pick(total == price) + pick(small);\n};\n\n\
    const wrong := fn(price: money.Price) -> u8 {\n    return pick(price);\n};\n",
    "scope money;\n\npub const Price := struct {\n    cents: u32;\n};\n\n\
    pub const Price.half := fn(price: Price) -> Price {\n    return price;\n};\n\n\
    pub const Price.(_ + _) := fn(left: Price, right: Price) -> Price {\n    return left;\n};\n\n\
    pub const Price.(_ * _) := fn(price: Price, count: u32) -> Price {\n    return price;\n};\n\n\
    pub const Price.(_ == _) := fn(left: Price, right: Price) -> b8 {\n    return left.cents == right.cents;\n};\n",
];

/// Bodies of overloaded calls and operators over two files, one attaching a name the other's scope already attaches,
/// give one outcome under every seeded schedule: the choice at each use, one error at the use nothing fits and one at
/// the attachment no use reaches. Under the standard faults the check never crashes.
#[test]
fn uses_schedules() {
    let written = |platform| {
        let platform = std_write(platform);
        for (path, source) in USES_PATHS.iter().zip(USES_SOURCES) {
            platform.files.write(Path::new(path), source.as_bytes()).expect("the file system writes");
        }
        platform
    };
    let reference_platform = written(Platform::simulated(Seed(0), Faults::NONE));
    let reference = check_outcome(&reference_platform, Seed(0)).expect("the fault-free check runs");
    assert_eq!(reference[0].matches(" | N").count(), 2, "one use and one attachment are errors: {reference:?}");
    for code in [Code::NameTaken, Code::ArgumentsInvalid] {
        assert!(reference[0].contains(&format!("{code} ")), "{code}: {reference:?}");
    }
    let chosen = [
        "main.(_ * _)(u32, money.Price) -> money.Price",
        "money.Price.(_ * _)(money.Price, u32) -> money.Price",
        "money.Price.(_ + _)(money.Price, money.Price) -> money.Price",
        "money.Price.(_ == _)(money.Price, money.Price) -> b8",
        "main.pick(b8) -> u64",
        "main.pick(u16) -> u8",
    ];
    for symbol in chosen {
        assert!(reference[0].contains(symbol), "`f` calls {symbol}: {reference:?}");
    }
    let test = SeededTest::new("simulation", "uses_schedules", 100);
    let mut failed = 0;
    seeded_run(&test, |seed| {
        if check_outcome(&reference_platform, seed)? != reference {
            return Err(format!("the resolution differs under schedule {seed:?}"));
        }
        let faulted = check_outcome(&written(Platform::simulated(seed, Faults::STANDARD)), seed)?;
        failed += faulted.iter().filter(|line| line.contains(&Code::ReadFailed.to_string())).count();
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

/// A program of the control forms over two files, so its expansions share copies across jobs.
const EXPAND_SOURCES: [(&str, &str); 2] = [
    (
        "/project/main.nl",
        "scope main;\n\nconst other := scope \"other\";\n\nconst main := fn() {\n    for row in 0..count {\n        \
         if row == 2 and ready {\n            continue row;\n        }\n    }\n};\n\nconst drain := fn() {\n    while \
         pending limit iterations 8 {\n        if ready {\n            break;\n        }\n    }\n};\n",
    ),
    (
        "/project/other.nl",
        "scope other;\n\nconst pick := fn() {\n    let .some(value) := found else {\n        return;\n    };\n    if \
         let .some(level) := value and level > 1 {\n        use(level);\n    }\n};\n",
    ),
];

/// Every declaration's core text and diagnostics, expanded as jobs of the schedule, by file and place; a file that
/// failed to read has none.
fn expand_outcome(platform: &Platform, schedule: Seed) -> Vec<String> {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    // The simulated files fail inside a trace session alone.
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let executor = SimulatedExecutor::with_clock(schedule, platform.clock.clone());
    let loaded = loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile);
    let database = &loaded.database;
    let declarations: Vec<_> = EXPAND_SOURCES
        .iter()
        .filter_map(|(path, _)| database.file(Path::new(path)))
        .filter(|&file| matches!(database.text(file), SourceText::Read(_)))
        .flat_map(|file| database.file_summary(file).declarations.clone())
        .collect();
    let handles: Vec<_> = declarations.into_iter().map(|declaration| (database.clone(), declaration)).collect();
    let work = Arc::new(|(database, declaration): (Database, Declaration)| {
        let expanded = database.expanded(declaration);
        let text = expanded.as_ref().and_then(|expanded| expanded.body_text()).unwrap_or_default();
        let uses = database.expansion(declaration).map_or(0, |expansion| expansion.uses.len());
        format!("{} {uses} {text}", database.function_symbol(declaration))
    });
    let results = map(&executor, handles, work);
    session.end();
    results.into_iter().map(|line| line.unwrap_or_else(|crash| panic!("an expansion crashed: {crash:?}"))).collect()
}

/// The expansion under seeded schedules gives one core text per function, whichever job makes a copy the others share,
/// and under the standard faults it never crashes.
#[test]
fn expand_schedules() {
    let written = |platform: Platform| {
        for (path, text) in EXPAND_SOURCES {
            platform.files.write(Path::new(path), text.as_bytes()).expect("the file system writes");
        }
        platform
    };
    let reference_platform = written(std_write(Platform::simulated(Seed(0), Faults::NONE)));
    let reference = expand_outcome(&reference_platform, Seed(0));
    assert_eq!(reference.iter().filter(|line| line.contains("switch")).count(), 3, "three functions: {reference:?}");
    let test = SeededTest::new("simulation", "expand_schedules", 100);
    let mut failed = 0;
    seeded_run(&test, |seed| {
        let outcome = expand_outcome(&reference_platform, seed);
        if outcome != reference {
            return Err(format!("the expansion differs under schedule {seed:?}: {outcome:?}"));
        }
        // A file that failed to read has no line, and without `language/core` the forms stay as written.
        let faulted = written(std_write(Platform::simulated(seed, Faults::STANDARD)));
        failed += usize::from(expand_outcome(&faulted, seed) != reference);
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

const FOLD_SOURCE: &str = "scope main;\n\nconst ops := scope \"ops\";\n\n\
    const clean := fn(left: u64, right: u64) -> b8 {\n    return left + right * 2 < left <+> 1;\n};\n\n\
    const mixed := fn(left: u64, right: u64) -> b8 {\n    return left & right == 0;\n};\n";
const FOLD_LIBRARY: &str = "scope ops;\n\n@precedence(.add)\n\
    pub const (_ <+> _) := fn(left: u64, right: u64) -> u64 {\n    return left;\n};\n";

/// A program with an operator of its own library, beside the checkout's `std/`, on `platform`.
fn fold_write(platform: Platform) -> Platform {
    let platform = std_write(platform);
    for (path, text) in [(ROOT_PATH, FOLD_SOURCE), ("/project/ops.nl", FOLD_LIBRARY)] {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the file system writes");
    }
    platform
}

/// Per file under one seed's schedule: its path, its load's and its fold's diagnostics by code and position, and each
/// chain's tree; or the crash.
fn fold_outcome(platform: &Platform, schedule: Seed) -> Result<Vec<String>, String> {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let executor = SimulatedExecutor::new(schedule);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let loaded = loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile);
        let database = &loaded.database;
        let mut lines = Vec::new();
        for loaded_file in &loaded.files {
            let file = loaded_file.file;
            let mut line = format!("{}", database.path(file).display());
            for diagnostic in loaded.diagnostics(file).iter().chain(&database.file_fold_diagnostics(file)) {
                let start = diagnostic.primary().map_or(0, |label| label.span.start);
                line.push_str(&format!(" | {} {start}", diagnostic.code));
            }
            for &declaration in &database.file_summary(file).declarations {
                let Some(syntax) = database.declaration_syntax(declaration) else { continue };
                let folded = database.expression_fold(declaration);
                for root in folded.chains.iter().filter_map(|chain| chain.root) {
                    line.push_str(&format!(" | {}", folded.text(&syntax, root)));
                }
            }
            lines.push(line);
        }
        lines
    }));
    outcome.map_err(|_| format!("the fold crashed under schedule {schedule:?}"))
}

/// The fold over `std/` and a program under seeded schedules gives one outcome; under the standard faults it never
/// crashes, and a program one of whose files failed to read gets no fold error but the one its own text holds, R-380.
#[test]
fn fold_schedules() {
    let reference_platform = fold_write(Platform::simulated(Seed(0), Faults::NONE));
    let reference = fold_outcome(&reference_platform, Seed(0)).expect("the fault-free fold runs");
    let root = &reference[0];
    assert!(root.contains("(left + (right * 2)) < (left <+> 1)"), "the library's operator folds: {root}");
    assert_eq!(root.matches(" | N").count(), 1, "`&` beside `==` is one error: {root}");
    let test = SeededTest::new("simulation", "fold_schedules", 100);
    seeded_run(&test, |seed| {
        if fold_outcome(&reference_platform, seed)? != reference {
            return Err(format!("the fold differs under schedule {seed:?}"));
        }
        let outcome = fold_outcome(&fold_write(Platform::simulated(seed, Faults::STANDARD)), seed)?;
        if !outcome.iter().any(|line| line.contains(&Code::ReadFailed.to_string())) {
            return Ok(());
        }
        for line in &outcome {
            let precedence = [Code::OperatorUnknown, Code::PrecedenceInvalid, Code::ChainInvalid];
            if precedence.iter().any(|code| line.contains(&code.to_string())) {
                return Err(format!("a failed read gives a fold error of its own under {seed:?}: {line}"));
            }
        }
        Ok(())
    });
}

/// Each name and type of every declaration under a schedule, one line each, and the paths of the files that failed to
/// read, or the crash.
fn names_outcome(platform: &Platform, schedule: Seed) -> Result<(Vec<String>, Vec<String>), String> {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let executor = SimulatedExecutor::new(schedule);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let loaded = loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile);
        // Every declaration asked from the executor's jobs first, in the schedule's order, over one shared database.
        let jobs: Vec<_> = loaded
            .database
            .files()
            .iter()
            .flat_map(|&file| loaded.database.file_summary(file).declarations.clone())
            .map(|declaration| (loaded.database.clone(), declaration))
            .collect();
        let asked = map(
            &executor,
            jobs,
            Arc::new(|(database, declaration): (frontend::database::Database, _)| {
                database.declaration_names(declaration).names.len()
            }),
        );
        assert!(asked.iter().all(Result::is_ok), "no job crashes");
        let unread = loaded
            .files
            .iter()
            .filter(|loaded_file| {
                loaded.diagnostics(loaded_file.file).iter().any(|diagnostic| diagnostic.code == Code::ReadFailed)
            })
            .map(|loaded_file| loaded.database.path(loaded_file.file).display().to_string())
            .collect();
        (names_dump(&loaded).into_iter().map(|(_, line)| line).collect(), unread)
    }));
    session.end();
    outcome.map_err(|_| format!("the queries crashed under schedule {schedule:?}"))
}

/// What the checker resolved every name to is one answer under every schedule; under the standard faults the queries
/// never crash, and a file that failed to read answers nothing.
#[test]
fn query_schedules() {
    let reference_platform = std_write(Platform::simulated(Seed(0), Faults::NONE));
    reference_platform.files.write(Path::new(ROOT_PATH), CHECK_SOURCE.as_bytes()).expect("the file system writes");
    let reference = names_outcome(&reference_platform, Seed(0)).expect("the fault-free queries run");
    assert!(reference.0.iter().any(|line| line.ends_with(" uses main.LIMIT")), "the constant's use: {reference:?}");
    let test = SeededTest::new("simulation", "query_schedules", 100);
    let mut failed = 0;
    seeded_run(&test, |seed| {
        if names_outcome(&reference_platform, seed)? != reference {
            return Err(format!("the names differ under schedule {seed:?}"));
        }
        let faulted = std_write(Platform::simulated(seed, Faults::STANDARD));
        faulted.files.write(Path::new(ROOT_PATH), CHECK_SOURCE.as_bytes()).expect("the file system writes");
        let (lines, unread) = names_outcome(&faulted, seed)?;
        failed += unread.len();
        match lines.iter().find(|line| unread.iter().any(|path| line.starts_with(&format!("{path} ")))) {
            Some(line) => Err(format!("a file that failed to read answers under {seed:?}: {line}")),
            None => Ok(()),
        }
    });
    failed_reads_assert(&test, failed);
}

/// What `nya fix` meets: a run over three files makes 21 changes, so most runs meet one and some fail again while they
/// undo.
const FIX_FAULTS: Faults = Faults::NONE
    .with(FaultKind::WriteError, 40)
    .with(FaultKind::WriteTorn, 40)
    .with(FaultKind::DiskFull, 20)
    .with(FaultKind::RenameError, 150)
    .with(FaultKind::SyncError, 30)
    .with(FaultKind::SyncLost, 30);
const FIX_FILES: [(&str, &str, &str); 3] = [
    (
        ROOT_PATH,
        "const left := scope \"left\";\nconst right := scope \"right\";\n",
        "scope main;\n\nconst left := scope \"left\";\nconst right := scope \"right\";\n",
    ),
    ("/project/left.nl", "const one := 1;\n", "scope left;\n\nconst one := 1;\n"),
    ("/project/right.nl", "scope right;\n;\n;\n;\nconst two := 2;\n", "scope right;\n\n\n\nconst two := 2;\n"),
];

fn fix_command_run(platform: &Platform, seed: Seed) -> (u8, Vec<u8>, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments = ["fix", ROOT_PATH, "-compiler_seed", &seed.0.to_string()].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    (code, console.output(), String::from_utf8_lossy(&console.error()).into_owned())
}

/// `nya fix` over three files writes one result under every schedule; under failing writes and renames it writes all
/// of them or none, and at a failed end each file's old text stands in place or under the name the message gives, with
/// nothing else beside the files; under failing reads each file is whole, old or fixed.
#[test]
fn fix_command_schedules() {
    let project = |platform: Platform| {
        let platform = std_write(platform);
        for (path, before, _) in FIX_FILES {
            platform.files.write(Path::new(path), before.as_bytes()).expect("the simulated file system writes");
        }
        platform
    };
    let reference = fix_command_run(&project(Platform::simulated(Seed(0), Faults::NONE)), Seed(0));
    assert_eq!((reference.0, reference.2.as_str()), (0, ""), "{}", String::from_utf8_lossy(&reference.1));
    // Which files hold their fixed text; an error for one that holds neither text or for a file beside them other than
    // the `kept` number.
    let fixed = |platform: &Platform, kept: usize, seed: Seed| -> Result<Vec<bool>, String> {
        let count = platform.files.read_dir(Path::new("/project")).map_err(|error| error.to_string())?.len();
        if count != FIX_FILES.len() + kept {
            return Err(format!("{count} files stand in /project, {kept} of them named, under {seed:?}"));
        }
        let mut fixed = Vec::new();
        for (path, before, after) in FIX_FILES {
            // A read that a fault fails is asked again.
            let text = (0..64).find_map(|_| platform.files.read(Path::new(path)).ok()).unwrap_or_default();
            if text != before.as_bytes() && text != after.as_bytes() {
                return Err(format!("{path} holds neither its old text nor its fixed one under {seed:?}"));
            }
            fixed.push(text == after.as_bytes());
        }
        Ok(fixed)
    };
    // Every file is fixed after exit 0; after a failure each has its old text in place or in the file the message
    // names.
    let all_or_named = |platform: &Platform, code: u8, output: &[u8], seed: Seed| -> Result<(), String> {
        let output = String::from_utf8_lossy(output);
        let old = FIX_FILES.map(|(path, _, _)| {
            let (_, rest) = output.split_once(&format!("`{path}` could not be put back, and its old text is in `"))?;
            rest.split_once('`').map(|(old, _)| PathBuf::from(old))
        });
        let fixed = fixed(platform, old.iter().flatten().count(), seed)?;
        for (((path, before, _), old), fixed) in FIX_FILES.iter().zip(&old).zip(fixed) {
            if fixed != (code == 0 || old.is_some()) {
                return Err(format!("{path} is fixed {fixed} after exit {code} under {seed:?}: {output}"));
            }
            if let Some(old) = old
                && platform.files.read(old).ok().as_deref() != Some(before.as_bytes())
            {
                return Err(format!("the old text of {path} is not in {} under {seed:?}", old.display()));
            }
        }
        Ok(())
    };
    let test = SeededTest::new("simulation", "fix_command_schedules", 100);
    seeded_run(&test, |seed| {
        let platform = project(Platform::simulated(seed, Faults::NONE));
        if fix_command_run(&platform, seed) != reference || fixed(&platform, 0, seed)? != [true; 3] {
            return Err(format!("the command's result differs under schedule {seed:?}"));
        }
        let faulted = project(Platform::simulated(seed, FIX_FAULTS));
        let (code, output, error) = fix_command_run(&faulted, seed);
        let write_failed = fault_first(&faulted, &CHANGE_ERRORS).is_some();
        if code != if write_failed { 3 } else { 0 } {
            return Err(format!("exit {code} with a failed write {write_failed} under {seed:?}: {error}"));
        }
        all_or_named(&faulted, code, &output, seed)?;
        let unread = project(Platform::simulated(seed, Faults::STANDARD));
        let (code, output, error) = fix_command_run(&unread, seed);
        match code {
            0 | 3 => all_or_named(&unread, code, &output, seed),
            1 => fixed(&unread, 0, seed).map(drop),
            _ => Err(format!("exit {code} under failing reads of {seed:?}: {error}")),
        }
    });
}

/// Names a file of a program of two versions, some files fixed and some not, that is fixed without its old text beside
/// it, the one way back to the program as it was.
fn old_texts_check(platform: &Platform, files: &[(&str, &str, &str)]) -> Result<(), String> {
    let beside = platform.files.read_dir(Path::new("/project")).map_err(|error| error.to_string())?;
    let texts: Vec<Vec<u8>> = beside.iter().filter_map(|path| platform.files.read(path).ok()).collect();
    let holds = |text: &str| texts.iter().any(|held| held == text.as_bytes());
    if files.iter().all(|(_, _, after)| holds(after)) {
        return Ok(());
    }
    match files.iter().find(|(_, before, after)| holds(after) && !holds(before)) {
        Some((path, _, _)) => Err(format!("{path} is fixed and its old text is gone, the program not fixed whole")),
        None => Ok(()),
    }
}

/// `nya fix` ended at any change it makes, by a signal or with the machine, leaves every file its old text or its fixed
/// one, a program of two versions with every old text, and the next run finishes the work.
#[test]
fn fix_command_ended_at_every_change_leaves_whole_files() {
    let test = SeededTest::new("simulation", "fix_command_ended_at_every_change_leaves_whole_files", 4);
    seeded_run(&test, |seed| {
        let platform_build = || {
            let platform = std_write(Platform::simulated(seed, Faults::NONE));
            for (path, before, _) in FIX_FILES {
                platform.files.write(Path::new(path), before.as_bytes()).expect("the simulated file system writes");
            }
            platform
        };
        let run = |platform: &Platform| drop(fix_command_run(platform, seed));
        let finish = |platform: &Platform| {
            let (code, _, error) = fix_command_run(platform, seed);
            let fixed = FIX_FILES.iter().all(|(path, _, after)| {
                platform.files.read(Path::new(path)).is_ok_and(|text| text == after.as_bytes())
            });
            if code != 0 || !fixed {
                return Err(format!("the next run does not finish the work: exit {code}: {error}"));
            }
            Ok(())
        };
        let files_check = |platform: &Platform| {
            whole_files_check(platform, &FIX_FILES)?;
            old_texts_check(platform, &FIX_FILES)
        };
        let changes =
            EndedCommand { platform_build: &platform_build, run: &run, files_check: &files_check, finish: &finish }
                .every_change_end()?;
        // For each file both texts written and synced, a rename and the old text removed; their directory is synced
        // before the first rename and after the last.
        if changes != 6 * FIX_FILES.len() as u64 + 2 { Err(format!("the run makes {changes} changes")) } else { Ok(()) }
    });
}

const INTERPRET_SOURCE: &str = "scope main;\n\nconst io := scope \"std/io\";\n\n\
    const Pair := struct {\n    left: u32;\n    right: u64;\n};\n\n\
    const sum := fn(pair: Pair) -> u64 {\n    return u64.(pair.left) + pair.right;\n};\n\n\
    const twice := fn(pair: Pair) -> u64 {\n    return sum(pair) * 2;\n};\n\n\
    const fourfold := fn(pair: Pair) -> u64 {\n    return twice(pair) + twice(pair);\n};\n\n\
    const main := fn() {\n    io.println(\"hello, world\");\n};\n";

/// An evaluation with the functions of its call stack by name, since an instance's id follows the schedule that
/// interned it.
#[derive(PartialEq, Debug)]
struct NamedEvaluation {
    /// Without its call stack.
    evaluation: Evaluation,
    calls: Vec<String>,
}

/// Names the functions of the evaluation's call stack.
fn evaluation_named(database: &Database, mut evaluation: Evaluation) -> NamedEvaluation {
    let calls = evaluation.outcome.as_mut().map_or_else(|failure| std::mem::take(&mut failure.calls), |_| Vec::new());
    let calls = calls.iter().map(|call| {
        let name = &database.declaration_key(call.instance.declaration(database)).name;
        format!("{name} at {} x{}", call.site, call.count)
    });
    let calls = calls.collect();
    NamedEvaluation { evaluation, calls }
}

/// What `sum`, `twice` and `fourfold` give for each pair, one job per call on a clone of the loaded program's
/// database, or the crash a faulted load leads to.
fn interpret_outcome(platform: &Platform, schedule: Seed) -> Result<Vec<Option<NamedEvaluation>>, String> {
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let executor = SimulatedExecutor::new(schedule);
    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        loader::load(platform, &executor, layout, Path::new(ROOT_PATH), spirv_compile)
    }))
    .map_err(|_| format!("the load crashed under schedule {schedule:?}"))?;
    // A salsa handle moves to its job behind a lock, as it is `Send` and not `Sync`.
    let database = Mutex::new(loaded.database.clone());
    let calls: Vec<(&str, u64)> = ["sum", "twice", "fourfold"]
        .into_iter()
        .flat_map(|name| [1, 7, 1, u64::MAX].map(|right| (name, right)))
        .collect();
    let work = Arc::new(move |(name, right): (&str, u64)| {
        let database = database.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let file = database.file(Path::new(ROOT_PATH))?;
        let summary = database.file_summary(file);
        let found = summary.declarations.iter().find(|&&found| database.declaration_key(found).name == name);
        let instance = Instance::of(&database, *found?);
        let FunctionCode::Bytecode(bytecode) = database.function_bytecode(instance) else { return None };
        let mut pair = vec![Some(3), Some(0), Some(0), Some(0), None, None, None, None];
        pair.extend(right.to_le_bytes().map(Some));
        let arguments = arguments_join(&bytecode, &[pair]).expect("a pair is sixteen bytes");
        Some(evaluation_named(&database, Evaluation::clone(&database.evaluation(instance, arguments))))
    });
    map(&executor, calls, work)
        .into_iter()
        .map(|result| result.map_err(|crash| format!("an evaluation crashed under {schedule:?}: {}", crash.message)))
        .collect()
}

/// Evaluations on clones of one database, two of them equal, give what the first schedule gives under every seeded
/// one; under the standard faults each gives that or, its program not read, nothing or a function in error, never a
/// crash.
#[test]
fn interpret_schedules() {
    let written = |platform: Platform| {
        let platform = std_write(platform);
        platform.files.write(Path::new(ROOT_PATH), INTERPRET_SOURCE.as_bytes()).expect("the file system writes");
        platform
    };
    let reference_platform = written(Platform::simulated(Seed(0), Faults::NONE));
    let reference = interpret_outcome(&reference_platform, Seed(0)).expect("the fault-free run ends");
    let numbers: Vec<Option<u64>> = reference
        .iter()
        .map(|evaluation| {
            let value = evaluation.as_ref()?.evaluation.outcome.as_ref().ok()?;
            Some(u64::from_le_bytes(value.bytes().try_into().ok()?))
        })
        .collect();
    let expected = [4, 10, 4].into_iter().map(Some).chain([None]);
    let expected: Vec<Option<u64>> =
        [1, 2, 4].into_iter().flat_map(|times| expected.clone().map(move |sum| sum.map(|sum| sum * times))).collect();
    assert_eq!(numbers, expected, "the last sum of each overflows");
    let test = SeededTest::new("simulation", "interpret_schedules", 100);
    seeded_run(&test, |seed| {
        if interpret_outcome(&reference_platform, seed)? != reference {
            return Err(format!("an evaluation differs under schedule {seed:?}"));
        }
        let faulted = written(Platform::simulated(seed, Faults::STANDARD));
        for (index, evaluation) in interpret_outcome(&faulted, seed)?.into_iter().enumerate() {
            let broken = evaluation.as_ref().is_none_or(|named| {
                named.evaluation.outcome.as_ref().is_err_and(|failure| matches!(failure.cause, Cause::Broken(_)))
            });
            if !broken && evaluation != reference[index] {
                return Err(format!("call {index} gives {evaluation:?} after a faulted load under {seed:?}"));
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

/// The OS error's text a failed change reports.
fn fault_text(fault: &FaultFired) -> String {
    io::Error::from_raw_os_error(fault.kind.error_code()).to_string()
}

/// The first of `kinds` that fired.
fn fault_first(platform: &Platform, kinds: &[FaultKind]) -> Option<FaultFired> {
    platform.faults.fired().into_iter().find(|fault| kinds.contains(&fault.kind))
}

/// What the scripted linker does when it is run: `Refused` does not start, `ObjectsRefused` exits 1 over the program's
/// objects and links its control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LinkerOutcome {
    Refused,
    ObjectsRefused,
    Exit(i32),
    Signal,
}

/// Every outcome, each met by every seed.
const LINKER_OUTCOMES: [LinkerOutcome; 5] = [
    LinkerOutcome::Refused,
    LinkerOutcome::ObjectsRefused,
    LinkerOutcome::Exit(1),
    LinkerOutcome::Signal,
    LinkerOutcome::Exit(0),
];

const LINKER_STDERR: &str = "ld: scripted failure";
/// What `CODEGEN_EXECUTABLE_PATH` holds before each link.
const LAST_EXECUTABLE: &[u8] = b"the last build";
/// What the path of each object holds before each link.
const LAST_OBJECT: &[u8] = b"the last object";

/// A linker that gives `outcome` and, when it succeeds, writes an empty executable at its `-o` path into `files`, as
/// `cc` does; a write that fails there fails the linker.
fn linker_script(outcome: LinkerOutcome, files: Arc<dyn FileSystem>) -> Box<ProcessScript> {
    let failed = |code| ProcessOutput { code, stdout: Vec::new(), stderr: format!("{LINKER_STDERR}\n").into_bytes() };
    Box::new(move |command| {
        let control = command.arguments.iter().any(|argument| argument == CONTROL_MAIN);
        match outcome {
            LinkerOutcome::ObjectsRefused if control => Ok(failed(Some(0))),
            LinkerOutcome::ObjectsRefused => Ok(failed(Some(1))),
            LinkerOutcome::Refused => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: no such file or directory", command.program.display()),
            )),
            LinkerOutcome::Exit(0) => {
                let output = command.arguments.iter().skip_while(|argument| *argument != "-o").nth(1);
                let output = output.ok_or_else(|| io::Error::other("the linker was given no `-o` path"))?;
                if files.write(Path::new(output), &[]).is_err() {
                    return Ok(failed(Some(1)));
                }
                Ok(ProcessOutput { code: Some(0), stdout: Vec::new(), stderr: Vec::new() })
            }
            LinkerOutcome::Exit(code) => Ok(failed(Some(code))),
            LinkerOutcome::Signal => Ok(failed(None)),
        }
    })
}

/// Whether an error names the path `fault` met: its own, or for a file written beside an object that object's.
fn fault_path_is_named<Names>(fault: &FaultFired, names: Names, objects: &[PathBuf]) -> bool
where
    Names: Fn(&Path) -> bool,
{
    let is_object = fault.at.extension().is_some_and(|extension| extension == "o");
    let is_beside = is_object && !objects.contains(&fault.at);
    if is_beside { objects.iter().any(|path| names(path)) } else { names(&fault.at) }
}

/// Links `objects` on the simulated platform of `seed` whose linker gives `outcome` and whose writes, renames and starts
/// of a program fail at the seeded rates, and checks the result against the fault met: a failed write or rename is the
/// write error naming its path, or the object's that was written beside it, a linker that did not start or failed is
/// the error naming `cc`, every failure leaves the last build's executable, no object is ever a part of one, and a link
/// that succeeds wrote every object.
fn link_check(seed: Seed, outcome: LinkerOutcome, objects: &[Object]) -> Result<(), String> {
    let simulated = Platform::simulated(seed, LINK_FAULTS);
    let script = linker_script(outcome, simulated.files.clone());
    let processes = Arc::new(SimulatedProcesses::scripted(simulated.faults.clone(), script));
    let platform = Platform { processes, ..simulated };
    let output = Path::new(CODEGEN_EXECUTABLE_PATH);
    let object_paths: Vec<PathBuf> =
        objects.iter().map(|object| Path::new(CODEGEN_OBJECT_DIRECTORY).join(format!("{}.o", object.name))).collect();
    let last_objects = object_paths.iter().map(|path| (path.as_path(), LAST_OBJECT));
    for (path, bytes) in last_objects.chain([(output, LAST_EXECUTABLE)]) {
        platform.files.write(path, bytes).map_err(|error| error.to_string())?;
    }
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let linked =
        executable_link(&platform, objects, &Libraries::default(), Path::new(CODEGEN_OBJECT_DIRECTORY), output);
    session.end();
    // After a linker that failed the objects are put in place all the same, and its failure stands.
    let is_hidden = |fault: &FaultFired| outcome != LinkerOutcome::Exit(0) && object_paths.contains(&fault.at);
    let met = fault_first(&platform, &[&CHANGE_ERRORS[..], &[FaultKind::SpawnError]].concat());
    let is_faultless = met.is_none();
    let fault = met.filter(|fault| !is_hidden(fault));
    let is_failed = |linked: &Result<(), LinkError>| {
        matches!(linked, Err(LinkError::Failed { code: Some(1), .. } | LinkError::Refused { .. }))
    };
    let expected = match (&fault, outcome) {
        // A linker that failed is asked again, and a start that fails then leaves the first answer.
        (
            Some(FaultFired { kind: FaultKind::SpawnError, .. }),
            LinkerOutcome::ObjectsRefused | LinkerOutcome::Exit(1),
        ) if is_failed(&linked) => true,
        (Some(FaultFired { kind: FaultKind::SpawnError, .. }), _) => {
            matches!(&linked, Err(LinkError::Spawn { tool, .. }) if tool == LINKER)
        }
        // The linker's own write, at the name it links under.
        (Some(fault), _) if fault.at.extension().is_some_and(|extension| extension == "link") => is_failed(&linked),
        (Some(fault), _) => matches!(&linked, Err(LinkError::Write { path, message })
            if fault_path_is_named(fault, |named| *named == *path, &object_paths)
                && message.contains(&fault_text(fault))),
        (None, LinkerOutcome::Refused) => {
            matches!(&linked, Err(LinkError::Spawn { tool, message }) if tool == LINKER && message.contains(LINKER))
        }
        (None, LinkerOutcome::ObjectsRefused) => matches!(&linked, Err(LinkError::Refused { tool, stderr })
            if tool == LINKER && stderr.contains(LINKER_STDERR)),
        (None, LinkerOutcome::Exit(0)) => linked.is_ok(),
        (None, LinkerOutcome::Exit(code)) => {
            matches!(&linked, Err(LinkError::Failed { tool, code: Some(given), stderr })
            if tool == LINKER && *given == code && stderr.contains(LINKER_STDERR))
        }
        (None, LinkerOutcome::Signal) => matches!(&linked, Err(LinkError::Failed { tool, code: None, stderr })
            if tool == LINKER && stderr.contains(LINKER_STDERR)),
    };
    if !expected {
        return Err(format!("a linker giving {outcome:?} with the fault {fault:?} gave {linked:?}"));
    }
    let executable = platform.files.read(output).map_err(|error| error.to_string())?;
    // A rename may report an error after it took effect, which leaves the new executable whole.
    let is_rename_doubtful = fault.as_ref().is_some_and(|fault| fault.at == output);
    let is_last = executable == LAST_EXECUTABLE;
    let is_expected = if linked.is_ok() { !is_last } else { is_last || is_rename_doubtful && executable.is_empty() };
    if !is_expected {
        return Err(format!("a link giving {linked:?} left the executable {}", executable.escape_ascii()));
    }
    for (object, path) in objects.iter().zip(&object_paths) {
        let bytes = platform.files.read(path).map_err(|error| error.to_string())?;
        if bytes != object.bytes && (is_faultless || bytes != LAST_OBJECT) {
            return Err(format!("{} does not hold its object", path.display()));
        }
    }
    Ok(())
}

/// Code generation over the corpus, as `debug` builds it and in two files a module as `release` does, on a
/// `SimulatedExecutor` gives the objects of one thread under every schedule seed; linking the first on the simulated
/// platform under the seed's write faults, once for each outcome of a scripted linker, gives the error of the fault
/// met, each naming its path or the linker, and leaves the last executable when it fails.
#[test]
fn codegen_schedules() {
    let corpus = codegen_corpus();
    let halves: Vec<_> = corpus.iter().flat_map(|module| module_halves(module)).collect();
    let generated = |executor: &dyn Executor, modules: &[Arc<Module>], options: &CodegenOptions| {
        objects_bytes(modules_generate(executor, modules.to_vec(), options))
    };
    let (debug, release) = (CodegenOptions::host(), CodegenOptions::release());
    let one_thread = ThreadExecutor::new(1);
    let debug_reference = generated(&one_thread, &corpus, &debug).expect("the corpus generates");
    let release_reference = generated(&one_thread, &halves, &release).expect("the corpus in two files generates");
    let test = SeededTest { target: "simulation", name: "codegen_schedules", seeds_full: 40 };
    seeded_run(&test, |seed| {
        let objects = generated(&SimulatedExecutor::new(seed), &corpus, &debug)?;
        if objects != debug_reference {
            return Err(format!("the objects under schedule {seed:?} differ from one thread's"));
        }
        if generated(&SimulatedExecutor::new(seed), &halves, &release)? != release_reference {
            return Err(format!("the objects of `release` under schedule {seed:?} differ from one thread's"));
        }
        LINKER_OUTCOMES.iter().try_for_each(|outcome| link_check(seed, *outcome, &objects))
    });
}

/// Every row of the target table generates the same objects under any schedule as on one thread, R-012, R-015.
#[test]
fn codegen_schedules_for_every_target() {
    let corpus = codegen_corpus();
    let references: Vec<(CodegenOptions, Vec<Object>)> = TARGETS
        .iter()
        .map(|target| {
            let options = CodegenOptions { target: target.options(), ..CodegenOptions::host() };
            let objects = objects_bytes(modules_generate(&ThreadExecutor::new(1), corpus.clone(), &options));
            (options, objects.unwrap_or_else(|error| panic!("the corpus generates for {}: {error}", target.name)))
        })
        .collect();
    let test = SeededTest { target: "simulation", name: "codegen_schedules_for_every_target", seeds_full: 24 };
    seeded_run(&test, |seed| {
        let (options, reference) = &references[seed.0 as usize % references.len()];
        let objects = objects_bytes(modules_generate(&SimulatedExecutor::new(seed), corpus.clone(), options))?;
        if objects == *reference {
            return Ok(());
        }
        Err(format!("the objects for {} under schedule {seed:?} differ from one thread's", options.target.triple))
    });
}

/// `nya build -target` for each row but the host's under seeded write faults: a failed object write is one error
/// naming its path and ends the build with exit 3, and a build without one leaves every object byte-equal to a
/// faultless build's and stops at P8's link.
#[test]
fn cross_target_write_faults() {
    let source = Platform::real().files.read(Path::new("examples/hello/main.nl")).expect("hello reads");
    let source = String::from_utf8(source).expect("hello is UTF-8");
    let object_paths = |target: &str| {
        let directory = Path::new(CODEGEN_OBJECT_DIRECTORY).join(target);
        ["main.o", "std-_io.o"].map(|name| directory.join(name))
    };
    // The exit code, what both streams said, the objects written and the path whose write failed: a diagnostic goes to
    // standard output, an unsupported phase's end to standard error.
    let build = |seed: Seed, target: &str, faults: Faults| {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform_with(seed, &[(MAIN_PATH, &source)]) };
        platform.faults.rates_set(faults);
        let code = cli::run(&["build", MAIN_PATH, "-target", target].map(str::to_owned), &platform);
        let objects = object_paths(target).map(|path| platform.files.read(&path).ok());
        let text = [console.output(), console.error()].concat();
        (code, String::from_utf8_lossy(&text).into_owned(), objects, fault_first(&platform, &CHANGE_ERRORS))
    };
    let host = backend::codegen_llvm::Target::host();
    let references: Vec<_> = TARGETS
        .iter()
        .filter(|target| Some(*target) != host)
        .map(|target| {
            let (code, error, objects, _) = build(Seed(0), target.name, Faults::NONE);
            assert!(code == 2 && error.contains(CROSS_LINK_PHASE), "{} reaches the link: {error}", target.name);
            assert!(objects.iter().all(Option::is_some), "{} writes each object", target.name);
            (target.name, objects)
        })
        .collect();
    let test = SeededTest { target: "simulation", name: "cross_target_write_faults", seeds_full: 40 };
    seeded_run(&test, |seed| {
        let (target, reference) = &references[seed.0 as usize % references.len()];
        for faults in CROSS_FAULTS {
            let (code, error, objects, failed) = build(seed, target, faults);
            let expected = match &failed {
                Some(fault) => {
                    code == 3
                        && fault.at.starts_with(Path::new(CODEGEN_OBJECT_DIRECTORY).join(target))
                        && fault_path_is_named(
                            fault,
                            |path| {
                                let failed = format!("{} could not be written: {}", path.display(), fault_text(fault));
                                error.contains(&failed)
                            },
                            &object_paths(target),
                        )
                        && !error.contains(CROSS_LINK_PHASE)
                }
                None => {
                    faults != CROSS_FAULTS[1] && code == 2 && error.contains(CROSS_LINK_PHASE) && objects == *reference
                }
            };
            if !expected {
                return Err(format!("{target} with the failed write {failed:?} exits {code}: {error}"));
            }
        }
        Ok(())
    });
}

/// The shaders of one simulated build.
const SHADER_SCHEDULE_COUNT: u64 = 12;

/// The SPIR-V back end over a corpus of generated entries on a `SimulatedExecutor` gives the modules, counts and trap
/// sites of one thread under every schedule seed.
#[test]
fn shader_schedules() {
    let mut random = Random::from_seed(CODEGEN_CORPUS_SEED);
    let corpus: Vec<_> = (0..SHADER_SCHEDULE_COUNT)
        .map(|index| Arc::new(shader_random(&mut random, "generated", index % 2 == 1, DEPTH_DRIVEN)))
        .collect();
    let reference = shaders_generate(&ThreadExecutor::new(1), corpus.clone(), Form::Combined);
    assert!(reference.iter().all(Result::is_ok), "the corpus compiles");
    let test = SeededTest { target: "simulation", name: "shader_schedules", seeds_full: 40 };
    seeded_run(&test, |seed| {
        let shaders = shaders_generate(&SimulatedExecutor::new(seed), corpus.clone(), Form::Combined);
        if shaders != reference {
            return Err(format!("the shaders under schedule {seed:?} differ from one thread's"));
        }
        Ok(())
    });
}
// --------------------------------------------------------------------------------------------- nya bind, R-227, R-304

const BIND_HEADER_PATH: &str = "/project/include/generated/main.h";
const BIND_INCLUDED_PATH: &str = "/project/include/generated/types.h";

/// A generated header, split over two files, binds to the files of one thread under every schedule; under the seed's
/// read faults it binds to the same files or, where a read failed or came short, ends in an error, and a header no
/// target reads whole never gives an interface.
#[test]
fn bind_schedules() {
    let test = SeededTest { target: "simulation", name: "bind_schedules", seeds_full: 200 };
    seeded_run(&test, |seed| {
        let types = header_random(&mut Random::from_seed(seed));
        let main = "#include <generated/types.h>\n#define MAIN_LIMIT 4\nint main_read(int count);\n";
        let platform = Platform::simulated(seed, Faults::NONE);
        let write = |platform: &Platform| {
            platform.files.write(Path::new(BIND_HEADER_PATH), main.as_bytes()).expect("the header writes");
            platform.files.write(Path::new(BIND_INCLUDED_PATH), types.as_bytes()).expect("the header writes");
        };
        write(&platform);
        let header = Path::new(BIND_HEADER_PATH);
        let reference = header_bind(&platform, &ThreadExecutor::new(1), header).map_err(|error| error.to_string())?;
        if reference.interfaces.is_empty() {
            return Err(format!("the header does not bind: {:?}\n{types}", reference.diagnostics));
        }
        let scheduled =
            header_bind(&platform, &SimulatedExecutor::new(seed), header).map_err(|error| error.to_string())?;
        if scheduled != reference {
            return Err(format!("the binding under schedule {seed:?} differs from one thread's"));
        }
        let faulty = Platform::simulated(seed, Faults::STANDARD);
        write(&faulty);
        let bound = header_bind(&faulty, &SimulatedExecutor::new(seed), header).map_err(|error| error.to_string())?;
        let has_error = bound.diagnostics.iter().any(|found| found.severity == Severity::Error);
        if has_error != bound.interfaces.is_empty() {
            return Err(format!("an error gives no interface and only one does: {:?}", bound.diagnostics));
        }
        if !has_error && bound.interfaces != reference.interfaces {
            return Err("a fault changed the interface without an error".to_owned());
        }
        Ok(())
    });
}
// ------------------------------------------------------------------------------------- hot reload, R-019, R-353

const HOT_SOURCE_PATH: &str = "/project/main.nl";
const HOT_TRACE_PATH: &str = "/project/out/trace.json";
const HOT_STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const HOT_LIBRARY_PATH: &str = "/toolchain";
const HOT_EXIT_CODE: u8 = 7;
/// The `arguments` of a `socket_refused` log event name its socket: the agent's 0.
const SOCKET_AGENT: u64 = 0;
/// The stable symbol of `step` in `hot_source`, R-025.
const STEP_SYMBOL: &str = "main.step() -> void";
/// `step` prints its version and `main` calls it between safe points, then C's `exit` with `HOT_EXIT_CODE`, the
/// program the simulated steps model.
fn hot_source(version: &str) -> Vec<u8> {
    format!(
        "scope main;\n\nconst io := scope \"std/io\";\nconst hot := scope \"std/hot\";\n\n\
@c_import(.{{ library = \"c\" }})\nconst exit: fn(status: s32) -> noreturn;\n\n\
const step := fn() {{\n    io.println(\"{version}\");\n}};\n\n\
const main := fn() {{\n    hot.safe_point();\n    step();\n    hot.safe_point();\n    exit({HOT_EXIT_CODE});\n}};\n"
    )
    .into_bytes()
}

/// A simulated platform of `seed` holding the checkout's `std/` at `HOT_STD_PATH`, under `NYA_LIB`, the old
/// program at `HOT_SOURCE_PATH`, its console captured and its agent link `program`.
fn hot_platform(seed: Seed, program: Arc<SimulatedProgram>) -> (Platform, Arc<SimulatedConsole>) {
    let platform = Platform::simulated(seed, Faults::NONE);
    let environment =
        SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), HOT_LIBRARY_PATH.to_owned())], 1);
    let console = Arc::new(SimulatedConsole::new());
    let platform =
        Platform { environment: Arc::new(environment), console: console.clone(), agent: program, ..platform };
    checkout::std_write(platform.files.as_ref(), Path::new(HOT_STD_PATH));
    platform.files.write(Path::new(HOT_SOURCE_PATH), &hot_source("old")).expect("the simulated file system writes");
    (platform, console)
}

/// `nya watch` over the old program, its JSON events and trace asked: the exit code and every event.
fn hot_watch(platform: &Platform, console: &SimulatedConsole) -> Result<(u8, Vec<serde_json::Value>), String> {
    let line = ["watch", HOT_SOURCE_PATH, "-format", "json", "-compiler_trace", HOT_TRACE_PATH].map(str::to_owned);
    let code = cli::run(&line, platform);
    let output = String::from_utf8(console.output()).map_err(|error| error.to_string())?;
    let events = output.lines().map(serde_json::from_str).collect::<Result<Vec<serde_json::Value>, _>>();
    Ok((code, events.map_err(|error| format!("a line is not one JSON event: {error}"))?))
}

/// The `arguments` of the trace's `socket_refused` log events at `warn`, R-353, in trace order.
fn trace_refusals(platform: &Platform) -> Result<Vec<[u64; 2]>, String> {
    let trace = platform.files.read(Path::new(HOT_TRACE_PATH)).map_err(|error| format!("no trace: {error}"))?;
    let trace: serde_json::Value = serde_json::from_slice(&trace).map_err(|error| error.to_string())?;
    let events = trace["traceEvents"].as_array().ok_or("the trace has no traceEvents array")?;
    events
        .iter()
        .filter(|event| event["ph"] == "i" && event["name"] == "socket_refused" && event["args"]["level"] == "warn")
        .map(|event| {
            let arguments = &event["args"]["arguments"];
            match (arguments[0].as_u64(), arguments[1].as_u64()) {
                (Some(socket), Some(presented)) => Ok([socket, presented]),
                _ => Err(format!("a refusal's arguments are two numbers: {event}")),
            }
        })
        .collect()
}

#[test]
fn r353_simulated_agent_link_injects_tokenless_connections_closed_and_logged() {
    let test = SeededTest {
        target: "simulation",
        name: "r353_simulated_agent_link_injects_tokenless_connections_closed_and_logged",
        seeds_full: 16,
    };
    let wrong_token = b"0123456789abcdef0123456789abcdef".to_vec();
    seeded_run(&test, |seed| {
        let program = Arc::new(SimulatedProgram::new(vec![
            ProgramStep::SafePoint { thread: 0 },
            ProgramStep::Intruder { presented: Vec::new() },
            ProgramStep::Intruder { presented: wrong_token.clone() },
            ProgramStep::Wait { milliseconds: 10 },
            ProgramStep::SafePoint { thread: 0 },
            ProgramStep::Exit { code: HOT_EXIT_CODE },
        ]));
        let (platform, console) = hot_platform(seed, program.clone());
        let (code, _) = hot_watch(&platform, &console)?;
        if code != HOT_EXIT_CODE {
            return Err(format!("nya watch exits {code}, not the program's {HOT_EXIT_CODE}: the program runs on"));
        }
        let observations = program.observations();
        let closed =
            vec![ProgramObservation::IntruderClosed { step: 1 }, ProgramObservation::IntruderClosed { step: 2 }];
        if observations != closed {
            return Err(format!("both intruders are closed, the program saw {observations:?}"));
        }
        let expected = vec![[SOCKET_AGENT, 0], [SOCKET_AGENT, wrong_token.len() as u64]];
        match trace_refusals(&platform)? {
            refusals if refusals == expected => Ok(()),
            refusals => {
                Err(format!("each refused connection is logged once as {expected:?}, the trace holds {refusals:?}"))
            }
        }
    });
}

/// The `watch` events of `kind`, in event order, R-352.
fn watch_events_of<'events>(events: &'events [serde_json::Value], kind: &str) -> Vec<&'events serde_json::Value> {
    events.iter().filter(|event| event["event"] == "watch" && event["kind"] == kind).collect()
}

/// Thread 1 runs beside the main thread; the edit is saved, and once it is pending the main thread reaches a safe
/// point while thread 1 calls `step` and reaches none for `wait` ms, then reaches one and calls `step` again.
fn held_steps(wait: u64) -> Vec<ProgramStep> {
    let call = || ProgramStep::Call { thread: 1, symbol: STEP_SYMBOL.to_owned() };
    vec![
        ProgramStep::ThreadStart { thread: 1 },
        ProgramStep::SafePoint { thread: 0 },
        ProgramStep::SafePoint { thread: 1 },
        ProgramStep::Save { path: PathBuf::from(HOT_SOURCE_PATH), bytes: hot_source("new") },
        ProgramStep::PatchAwait,
        ProgramStep::SafePoint { thread: 0 },
        call(),
        ProgramStep::Wait { milliseconds: wait },
        ProgramStep::SafePoint { thread: 1 },
        call(),
        ProgramStep::Exit { code: HOT_EXIT_CODE },
    ]
}

/// One run of `held_steps(wait)`: the patch waits for thread 1's safe point, and a `held` event naming thread 1 at
/// 1000 ms comes before the `applied` one exactly when `held` is set.
fn held_check(seed: Seed, wait: u64, held: bool) -> Result<(), String> {
    let program = Arc::new(SimulatedProgram::new(held_steps(wait)));
    let (platform, console) = hot_platform(seed, program.clone());
    let (code, events) = hot_watch(&platform, &console)?;
    if code != HOT_EXIT_CODE {
        return Err(format!("nya watch exits {code}, not the program's {HOT_EXIT_CODE}"));
    }
    let applied = watch_events_of(&events, "applied");
    let [applied] = applied.as_slice() else {
        return Err(format!("one revision is applied after a {wait} ms hold: {events:?}"));
    };
    let revision = applied["revision"].as_u64().ok_or("the applied event carries its revision")?;
    match program.observations().as_slice() {
        [
            ProgramObservation::Called { step: 6, revision: before },
            ProgramObservation::Called { step: 9, revision: after },
        ] if *before != revision && *after == revision => {}
        observations => {
            return Err(format!(
                "thread 1 runs the old step until its own safe point and revision {revision} after: {observations:?}"
            ));
        }
    }
    let held_events = watch_events_of(&events, "held");
    let held_seen = match held_events.as_slice() {
        [] => false,
        [event] if event["threads"] == serde_json::json!([1]) && event["time_ms"].as_f64() == Some(1000.0) => true,
        other => return Err(format!("a held event names thread 1 at 1000 ms, after a {wait} ms hold: {other:?}")),
    };
    if held_seen != held {
        return Err(format!(
            "after a {wait} ms hold the held event is {}: {events:?}",
            if held { "missing" } else { "early" }
        ));
    }
    let position = |kind: &str| events.iter().position(|event| event["event"] == "watch" && event["kind"] == kind);
    if held && position("held") > position("applied") {
        return Err(format!("the held event comes before the patch applies: {events:?}"));
    }
    Ok(())
}

#[test]
fn r019_simulated_patch_waits_for_every_thread_and_names_a_held_one_after_one_second() {
    let test = SeededTest {
        target: "simulation",
        name: "r019_simulated_patch_waits_for_every_thread_and_names_a_held_one_after_one_second",
        seeds_full: 16,
    };
    seeded_run(&test, |seed| {
        held_check(seed, 999, false)?;
        held_check(seed, 1001, true)
    });
}

// ------------------------------------------------------------------------------------ whole-program waits, R-015

const WAITS_DIRECTORY: &str = "target/simulation/r015_waits";
const WAITS_LEAF_COUNT: u64 = 8;
/// What the waits program prints: `main` writes as many bytes as the leaves count, one each.
const WAITS_OUTPUT: &[u8] = b"leaves!\n";
const WAITS_EXECUTABLE: &str = "out/bin/main";
const WAITS_TRACE: &str = "out/trace.json";

/// The real environment with the program's directory as the current directory, so its root file's imports resolve
/// from that directory whether the project root of a single file is its directory or where `nya` runs.
struct ProgramEnvironment {
    real: Arc<dyn Environment>,
    directory: PathBuf,
}

impl Environment for ProgramEnvironment {
    fn arguments(&self) -> io::Result<Vec<String>> {
        self.real.arguments()
    }

    fn variable(&self, name: &str) -> Option<String> {
        self.real.variable(name)
    }

    fn thread_count(&self) -> usize {
        self.real.thread_count()
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        Ok(self.directory.clone())
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        self.real.executable_path()
    }

    fn temporary_directory(&self) -> PathBuf {
        self.real.temporary_directory()
    }
}

/// The real platform running in the program's directory, its absolute path.
fn waits_platform() -> (Platform, PathBuf) {
    let real = Platform::real();
    let directory = real.environment.current_directory().expect("the current directory reads").join(WAITS_DIRECTORY);
    let environment = Arc::new(ProgramEnvironment { real: real.environment.clone(), directory: directory.clone() });
    (Platform { environment, ..real }, directory)
}

/// Writes a program of `WAITS_LEAF_COUNT` leaf files that import nothing and a `main.nl` that imports and calls each,
/// and returns the root's path.
fn waits_program_write(platform: &Platform, directory: &Path) -> PathBuf {
    let mut imports = String::new();
    let mut total = String::from("0");
    for index in 0..WAITS_LEAF_COUNT {
        let leaf =
            format!("scope leaf_{index};\n\npub const count := fn(total: u64) -> u64 {{\n    return total + 1;\n}};\n");
        platform.files.write(&directory.join(format!("leaf_{index}.nl")), leaf.as_bytes()).expect("a leaf writes");
        imports.push_str(&format!("const leaf_{index} := scope \"leaf_{index}\";\n"));
        total = format!("leaf_{index}.count({total})");
    }
    let main = format!(
        "scope main;\n\n{imports}\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn() {{\n    let total := {total};\n    let written := write(1, \"leaves!\\n\", total);\n}};\n"
    );
    let root = directory.join("main.nl");
    platform.files.write(&root, main.as_bytes()).expect("main writes");
    root
}

/// The time in microseconds of the first or the last event of span `name` in phase `phase`, `B` or `E`, over every
/// thread of the trace: the array holds each thread's events in turn, so only `ts` orders them.
fn span_time(events: &[serde_json::Value], name: &str, phase: &str, last: bool) -> Option<f64> {
    let times = events.iter().filter(|event| event["name"] == name && event["ph"] == phase);
    let times = times.filter_map(|event| event["ts"].as_f64());
    if last { times.reduce(f64::max) } else { times.reduce(f64::min) }
}

/// One cold `nya build` of the waits program under schedule `seed`: whether a file module's code generation began
/// before the last file finished lexing. Fails when the link began before every module's code generation ended.
fn waits_build(platform: &Platform, directory: &Path, root: &Path, seed: Seed) -> Result<bool, String> {
    files_remove(platform.files.as_ref(), &directory.join("out")).map_err(|error| error.to_string())?;
    let trace_path = directory.join(WAITS_TRACE);
    let seed_text = seed.0.to_string();
    let words = [
        "build",
        &root.to_string_lossy(),
        "-compiler_seed",
        &seed_text,
        "-compiler_trace",
        &trace_path.to_string_lossy(),
        "-format",
        "json",
    ]
    .map(str::to_owned);
    let console = Arc::new(harness::sim::SimulatedConsole::new());
    let code = cli::run(&words, &Platform { console: console.clone(), ..platform.clone() });
    if code != 0 {
        return Err(format!("nya build exited {code}: {}", String::from_utf8_lossy(&console.output())));
    }
    let trace = platform.files.read(&trace_path).map_err(|error| format!("no trace: {error}"))?;
    let trace: serde_json::Value = serde_json::from_slice(&trace).map_err(|error| error.to_string())?;
    let events = trace["traceEvents"].as_array().ok_or("the trace has no traceEvents array")?;
    let codegen_first_begin = span_time(events, "codegen", "B", false).ok_or("the build generated no file module")?;
    let codegen_last_end = span_time(events, "codegen", "E", true).ok_or("a code generation span never ended")?;
    let lex_last_end = span_time(events, "lex", "E", true).ok_or("the build lexed no file")?;
    let link_first_begin = span_time(events, "link", "B", false).ok_or("the build never linked")?;
    if link_first_begin < codegen_last_end {
        return Err(format!("the link began before code generation ended, under schedule {seed:?}"));
    }
    Ok(codegen_first_begin < lex_last_end)
}

/// The link waits on the whole program, and no stage before it waits on every file. A program with no `meta.tagged`
/// constant, no `@check` function and no `build.nl`, so the link is the one whole-program wait Parallelism lists that
/// it meets: under 100 schedule seeds the link begins after every file module's code generation has ended, while some
/// seed begins a file module's code generation before the last file has lexed; and the last seed's executable prints
/// what its source says, so the build linked a real program.
#[test]
fn r015_only_the_link_waits_on_the_whole_program() {
    let (platform, directory) = waits_platform();
    files_remove(platform.files.as_ref(), &directory).expect("the last run's files are removed");
    let root = waits_program_write(&platform, &directory);
    let mut builds = 0;
    let mut interleaved = 0;
    let test =
        SeededTest { target: "simulation", name: "r015_only_the_link_waits_on_the_whole_program", seeds_full: 100 };
    seeded_run(&test, |seed| {
        let codegen_before_lex_ended = waits_build(&platform, &directory, &root, seed)?;
        builds += 1;
        interleaved += u64::from(codegen_before_lex_ended);
        Ok(())
    });
    assert!(
        builds < 2 || interleaved > 0,
        "under {} schedule seeds no file module's code generation began before every file had lexed",
        builds
    );
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: directory.join(WAITS_EXECUTABLE),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
        })
        .expect("the executable runs");
    assert_eq!((output.code, output.stdout.as_slice()), (Some(0), WAITS_OUTPUT));
}

// ------------------------------------------------------------------------------------------------ hot reload model

const WATCH_ENTRY_PATH: &str = "/project/main.nl";
const WATCH_TRACE_PATH: &str = "/project/out/trace.json";
const WATCH_STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const WATCH_LIBRARY_PATH: &str = "/toolchain";
const WATCH_SAVE_NS: u64 = 100_000_000;
const WATCH_EXIT_NS: u64 = 600_000_000;
const WATCH_SAFE_POINT_INTERVAL_NS: u64 = 1_000_000;
/// How long a thread that never reaches a safe point holds a patch pending before `nya watch` names it, R-019.
const WATCH_HELD_NS: u64 = 1_000_000_000;
/// The program's end before and after the save's pending patch has been held a second: the pending patch comes at or
/// after the save, so a session ending this soon after the save ends before any `held`.
const WATCH_HELD_EXIT_EARLY_NS: u64 = WATCH_SAVE_NS + WATCH_HELD_NS - 50_000_000;
const WATCH_HELD_EXIT_LATE_NS: u64 = WATCH_SAVE_NS + 2 * WATCH_HELD_NS;
/// The stuck thread's index, in start order from the main thread at 0.
const WATCH_STUCK_THREAD: u64 = 1;
const WATCH_GENERATION_SYMBOL: &str = "main.generation() -> u32";
/// The log event of the agent closing a connection that presented no token, R-353.
const WATCH_REFUSED_LOG: &str = "socket_refused";
/// The log events of the link to the agent: closed with the revision pending as its first argument, opened again by
/// `nya watch`, and a revision, its first argument, swapped in at a safe point.
const WATCH_LINK_CLOSED_LOG: &str = "hot.link_closed";
const WATCH_RECONNECTED_LOG: &str = "hot.reconnected";
const WATCH_APPLIED_LOG: &str = "hot.applied";

/// A program whose every loop pass is a safe point and calls `generation`, returning `{generation}`.
const WATCH_PROGRAM: &str = "scope main;

const hot := scope \"std/hot\";

const generation := fn() -> u32 {
    return {generation};
};

const main := fn() {
    loop limit none {
        hot.safe_point();
        let current := generation();
    }
};
";

fn watch_program(generation: u32) -> Vec<u8> {
    WATCH_PROGRAM.replace("{generation}", &generation.to_string()).into_bytes()
}

struct WatchRun {
    exit_code: u8,
    events: Vec<serde_json::Value>,
    trace: serde_json::Value,
}

impl WatchRun {
    /// The `pending` and `applied` events, each its kind and revision.
    fn revisions(&self) -> Vec<(String, u64)> {
        self.revisions_of(&["pending", "applied"])
    }

    /// The `watch` events of `kinds`, each its kind and revision, in order.
    fn revisions_of(&self, kinds: &[&str]) -> Vec<(String, u64)> {
        self.events
            .iter()
            .filter(|event| event["event"] == "watch" && kinds.iter().any(|kind| event["kind"] == *kind))
            .map(|event| {
                (event["kind"].as_str().unwrap_or_default().to_owned(), event["revision"].as_u64().unwrap_or(0))
            })
            .collect()
    }

    fn applied_symbols(&self) -> Vec<Vec<String>> {
        self.events
            .iter()
            .filter(|event| event["event"] == "watch" && event["kind"] == "applied")
            .map(|event| {
                event["symbols"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|symbol| symbol["symbol"].as_str().map(str::to_owned))
                    .collect()
            })
            .collect()
    }

    /// The link's log events in trace order, each its name and first argument, 0 for `hot.reconnected`.
    fn hot_link_events(&self) -> Vec<(String, u64)> {
        let names = [WATCH_LINK_CLOSED_LOG, WATCH_RECONNECTED_LOG, WATCH_APPLIED_LOG];
        let mut events: Vec<(f64, String, u64)> = self.trace["traceEvents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| event["ph"] == "i")
            .filter_map(|event| {
                let name = event["name"].as_str().filter(|name| names.contains(name))?;
                let argument =
                    if name == WATCH_RECONNECTED_LOG { 0 } else { event["args"]["arguments"][0].as_u64()? };
                Some((event["ts"].as_f64()?, name.to_owned(), argument))
            })
            .collect();
        events.sort_by(|one, two| one.0.total_cmp(&two.0));
        events.into_iter().map(|(_, name, argument)| (name, argument)).collect()
    }

    fn logs_named(&self, name: &str) -> usize {
        let events = self.trace["traceEvents"].as_array().into_iter().flatten();
        events.filter(|event| event["ph"] == "i" && event["name"] == name).count()
    }
}

/// Two program threads, each with a safe point every `WATCH_SAFE_POINT_INTERVAL_NS`, calling `generation` and
/// returning 0 at `WATCH_EXIT_NS`.
fn watch_program_model() -> harness::sim::ProgramModel {
    harness::sim::ProgramModel {
        safe_point_intervals_ns: vec![Some(WATCH_SAFE_POINT_INTERVAL_NS); 2],
        calls: vec![WATCH_GENERATION_SYMBOL.to_owned()],
        exit_at_ns: WATCH_EXIT_NS,
        exit_code: 0,
    }
}

/// `nya watch` over the hot reload simulation of `seed`: `WATCH_PROGRAM` returning 1 as the entry beside `std/`, one
/// save to 2 at `WATCH_SAVE_NS`, and `program` running it.
fn watch_simulated(
    seed: Seed,
    faults: Faults,
    program: harness::sim::ProgramModel,
    agent_faults: harness::sim::AgentFaults,
) -> Result<WatchRun, String> {
    let save = harness::sim::SimulatedSave {
        at_ns: WATCH_SAVE_NS,
        path: PathBuf::from(WATCH_ENTRY_PATH),
        text: watch_program(2),
    };
    let platform = Platform::simulated_watch(seed, faults, program, agent_faults, vec![save]);
    let console = Arc::new(harness::sim::SimulatedConsole::new());
    let environment = harness::sim::SimulatedEnvironment::new(
        Vec::new(),
        vec![("NYA_LIB".to_owned(), WATCH_LIBRARY_PATH.to_owned())],
        1,
    );
    let platform = Platform { console: console.clone(), environment: Arc::new(environment), ..platform };
    checkout::std_write(platform.files.as_ref(), Path::new(WATCH_STD_PATH));
    platform.files.write(Path::new(WATCH_ENTRY_PATH), &watch_program(1)).map_err(|error| error.to_string())?;
    let arguments = ["watch", WATCH_ENTRY_PATH, "-format", "json", "-compiler_trace", WATCH_TRACE_PATH];
    let exit_code = cli::run(&arguments.map(str::to_owned), &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str(line).map_err(|error| format!("a line is no JSON event: {error}")))
        .collect::<Result<Vec<serde_json::Value>, String>>()?;
    let trace = platform.files.read(Path::new(WATCH_TRACE_PATH)).map_err(|error| format!("no trace: {error}"))?;
    let trace = serde_json::from_slice(&trace).map_err(|error| error.to_string())?;
    Ok(WatchRun { exit_code, events, trace })
}

/// The seeded test of one hot reload scenario, its budget the simulation tier's.
fn watch_seeded(name: &'static str, seeds_full: u64) -> SeededTest {
    SeededTest { target: "simulation", name, seeds_full }
}

#[test]
fn r018_hot_reload_simulation_gives_one_event_sequence_per_seed() {
    seeded_run(&watch_seeded("r018_hot_reload_simulation_gives_one_event_sequence_per_seed", 100), |seed| {
        let first = watch_simulated(seed, Faults::STANDARD, watch_program_model(), Default::default())?;
        let second = watch_simulated(seed, Faults::STANDARD, watch_program_model(), Default::default())?;
        if first.events.last().map(|event| &event["event"]) != Some(&serde_json::Value::from("summary")) {
            return Err("the session's last event is no summary".to_owned());
        }
        if (first.exit_code, &first.events) != (second.exit_code, &second.events) {
            return Err("two sessions of one seed gave different events".to_owned());
        }
        let clean = watch_simulated(seed, Faults::NONE, watch_program_model(), Default::default())?;
        let revision = clean.revisions().first().map_or(0, |(_, revision)| *revision);
        let expected = vec![("pending".to_owned(), revision), ("applied".to_owned(), revision)];
        if clean.exit_code != 0 || clean.revisions() != expected {
            return Err(format!("without faults the save is one applied revision: {:?}", clean.events));
        }
        if clean.applied_symbols() != [vec![WATCH_GENERATION_SYMBOL.to_owned()]] {
            return Err(format!("the revision patched `generation` alone: {:?}", clean.applied_symbols()));
        }
        Ok(())
    });
}

#[test]
fn r353_simulated_connection_without_token_is_closed_and_logged() {
    let faults =
        harness::sim::AgentFaults { tokenless_connection_at_ns: Some(WATCH_SAVE_NS / 2), ..Default::default() };
    let run = watch_simulated(Seed(1), Faults::NONE, watch_program_model(), faults).expect("the session runs");
    assert_eq!(run.exit_code, 0, "nya watch exits with the program's code: {:?}", run.events);
    assert_eq!(run.logs_named(WATCH_REFUSED_LOG), 1, "the connection without the token is logged once");
    let revision = run.revisions().first().map_or(0, |(_, revision)| *revision);
    assert_eq!(
        run.revisions(),
        [("pending".to_owned(), revision), ("applied".to_owned(), revision)],
        "the token holder's link carries the next save"
    );
}

#[test]
fn r018_simulated_agent_loss_keeps_old_code_and_watch_reconnects() {
    let faults = harness::sim::AgentFaults { link_closed_at_pending: Some(1), ..Default::default() };
    let run = watch_simulated(Seed(2), Faults::NONE, watch_program_model(), faults).expect("the session runs");
    assert_eq!(run.exit_code, 0, "nya watch exits with the program's code: {:?}", run.events);
    let pending = run.revisions_of(&["pending"]);
    let revision = pending.first().map_or(0, |(_, revision)| *revision);
    assert!(
        !pending.is_empty() && pending.iter().all(|(_, pending_revision)| *pending_revision == revision),
        "the one save is one revision, however often its patch is sent: {pending:?}"
    );
    assert_eq!(
        run.revisions_of(&["applied"]),
        [("applied".to_owned(), revision)],
        "the patch lost with the link is applied once, never dropped and never twice"
    );
    assert_eq!(run.applied_symbols(), [vec![WATCH_GENERATION_SYMBOL.to_owned()]], "the applied patch is the lost one");
    let link_events = run.hot_link_events();
    assert_eq!(
        link_events,
        [
            (WATCH_LINK_CLOSED_LOG.to_owned(), revision),
            (WATCH_RECONNECTED_LOG.to_owned(), 0),
            (WATCH_APPLIED_LOG.to_owned(), revision),
        ],
        "the link closed with the revision pending, the program kept its old code until the reconnect, and the \
         revision applied over the new link"
    );
}

/// The `held` events, each its revision, the threads it names and how long, in virtual milliseconds, its revision
/// had been pending.
fn held_events(run: &WatchRun) -> Vec<(u64, Vec<u64>, Option<f64>)> {
    run.events
        .iter()
        .filter(|event| event["event"] == "watch" && event["kind"] == "held")
        .map(|event| {
            let threads = event["threads"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_u64);
            (event["revision"].as_u64().unwrap_or(0), threads.collect(), event["time_ms"].as_f64())
        })
        .collect()
}

#[test]
fn r019_simulated_thread_without_safe_point_holds_the_patch_and_watch_names_it_after_one_second() {
    let stuck = |exit_at_ns: u64| harness::sim::ProgramModel {
        safe_point_intervals_ns: vec![Some(WATCH_SAFE_POINT_INTERVAL_NS), None],
        exit_at_ns,
        ..watch_program_model()
    };
    let early = watch_simulated(Seed(3), Faults::NONE, stuck(WATCH_HELD_EXIT_EARLY_NS), Default::default())
        .expect("the early session runs");
    let late = watch_simulated(Seed(3), Faults::NONE, stuck(WATCH_HELD_EXIT_LATE_NS), Default::default())
        .expect("the late session runs");
    for run in [&early, &late] {
        assert_eq!(run.exit_code, 0, "nya watch exits with the program's code: {:?}", run.events);
        assert_eq!(run.revisions_of(&["applied"]), [], "a thread that never reaches a safe point holds the patch");
        assert_eq!(run.logs_named(WATCH_APPLIED_LOG), 0, "no safe point swapped the patch in");
    }
    let pending = late.revisions_of(&["pending"]);
    assert_eq!(pending.len(), 1, "the save is one pending revision: {:?}", late.events);
    assert_eq!(held_events(&early), [], "no thread is named before the patch was held a second");
    let held = held_events(&late);
    assert!(
        !held.is_empty()
            && held.iter().all(|(revision, threads, _)| (*revision, threads.as_slice())
                == (pending[0].1, [WATCH_STUCK_THREAD].as_slice())),
        "after one second `nya watch` names the thread holding the pending revision, and only it: {held:?}"
    );
    let held_ms_min = WATCH_HELD_NS as f64 / 1_000_000.0;
    assert!(
        held.iter().all(|(_, _, waited_ms)| waited_ms.is_some_and(|waited_ms| waited_ms >= held_ms_min)),
        "no `held` event comes before its revision has been pending one second of virtual time: {held:?}"
    );
}

// ------------------------------------------------------------------------------------------- language server session

const SESSION_FILES: u32 = 6;
const SESSION_STEPS: u64 = 48;
const SESSION_ENTRY_PATH: &str = "/project/main.nl";

/// `file_<index>.nl`: `value` returning `{value}` below `{comments}` comment lines, and `twice` calling it.
fn session_file(index: u32, value: u64, comments: u64) -> String {
    let mut text = format!("scope file_{index};\n");
    for comment in 0..comments {
        text.push_str(&format!("\n// note {comment}\n"));
    }
    text.push_str(&format!(
        "\npub const value := fn() -> u32 {{\n    return {value};\n}};\n\npub const twice := fn() -> u32 {{\n    \
         return value() + value();\n}};\n"
    ));
    text
}

/// `main.nl`, importing every file and summing their `twice`, one call per line from 0-based line `SESSION_FILES + 5`.
fn session_main() -> String {
    let mut text = "scope main;\n\n".to_owned();
    for index in 0..SESSION_FILES {
        text.push_str(&format!("const file_{index} := scope \"file_{index}\";\n"));
    }
    text.push_str("\nconst main := fn() {\n    let mut total: u32 = 0;\n");
    for index in 0..SESSION_FILES {
        text.push_str(&format!("    total += file_{index}.twice();\n"));
    }
    text.push_str("};\n");
    text
}

fn session_uri(path: &str) -> String {
    format!("file://{path}")
}

fn session_file_path(index: u32) -> String {
    format!("/project/file_{index}.nl")
}

/// One JSON-RPC message framed as LSP's base protocol frames it.
fn lsp_frame(message: &serde_json::Value) -> Vec<u8> {
    let body = message.to_string();
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(body.as_bytes());
    frame
}

/// The framed messages of `bytes`, in order, or what broke the framing.
fn lsp_messages(bytes: &[u8]) -> Result<Vec<serde_json::Value>, String> {
    let mut messages = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let header_end =
            rest.windows(4).position(|window| window == b"\r\n\r\n").ok_or("a message has no header end")?;
        let header = String::from_utf8_lossy(&rest[..header_end]);
        let length: usize = header
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .and_then(|length| length.trim().parse().ok())
            .ok_or_else(|| format!("a header has no Content-Length: {header:?}"))?;
        let body = rest.get(header_end + 4..header_end + 4 + length).ok_or("a message is cut short")?;
        messages.push(serde_json::from_slice(body).map_err(|error| format!("a message is no JSON: {error}"))?);
        rest = &rest[header_end + 4 + length..];
    }
    Ok(messages)
}

/// A session's files, each its path and text.
type SessionFiles = Vec<(String, String)>;

/// A session's exit code and each response's result by its request's id.
type SessionAnswers = (u8, std::collections::BTreeMap<u64, serde_json::Value>);

/// A request of the session: `textDocument/definition` at a position, or `textDocument/documentSymbol` of a file.
#[derive(Clone)]
enum SessionRequest {
    Definition { path: String, line: u64, character: u64 },
    Symbols { path: String },
}

impl SessionRequest {
    fn message(&self, id: u64) -> serde_json::Value {
        match self {
            SessionRequest::Definition { path, line, character } => serde_json::json!({
                "jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
                "params": { "textDocument": { "uri": session_uri(path) },
                            "position": { "line": line, "character": character } },
            }),
            SessionRequest::Symbols { path } => serde_json::json!({
                "jsonrpc": "2.0", "id": id, "method": "textDocument/documentSymbol",
                "params": { "textDocument": { "uri": session_uri(path) } },
            }),
        }
    }
}

/// The opening messages of a session over `files`: `initialize`, `initialized` and a `didOpen` per file.
fn session_open(files: &[(String, String)]) -> Vec<serde_json::Value> {
    let mut messages = vec![
        serde_json::json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize",
                            "params": { "processId": null, "rootUri": "file:///project", "capabilities": {} } }),
        serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    ];
    for (path, text) in files {
        messages.push(serde_json::json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
            "textDocument": { "uri": session_uri(path), "languageId": "nya", "version": 1, "text": text } } }));
    }
    messages
}

/// `nya lsp -compiler_threads 1` on the simulated platform of `seed` with `files` on disk, fed `messages` and then
/// `shutdown` and `exit`: its exit code and each response's result by id. One thread keeps `file_parse`'s LRU at one
/// file, Incremental model and queries, so every request or edit reaching another file evicts the last one parsed.
fn lsp_requests_answered(
    seed: Seed,
    files: &[(String, String)],
    messages: &[serde_json::Value],
) -> Result<SessionAnswers, String> {
    let mut input = Vec::new();
    for message in messages {
        input.extend(lsp_frame(message));
    }
    input.extend(lsp_frame(&serde_json::json!({ "jsonrpc": "2.0", "id": u64::MAX, "method": "shutdown" })));
    input.extend(lsp_frame(&serde_json::json!({ "jsonrpc": "2.0", "method": "exit" })));
    let console = Arc::new(harness::sim::SimulatedConsole::with_input(input));
    let platform = Platform { console: console.clone(), ..Platform::simulated(seed, Faults::NONE) };
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).map_err(|error| error.to_string())?;
    }
    let code = cli::run(&["lsp", "-compiler_threads", "1"].map(str::to_owned), &platform);
    let mut results = std::collections::BTreeMap::new();
    for message in lsp_messages(&console.output())? {
        // A server-to-client request, `client/registerCapability` among them, carries an `id` and a `method`; only a
        // response, which has no `method`, answers one of the session's requests.
        if message.get("method").is_some() {
            continue;
        }
        if let Some(id) = message["id"].as_u64() {
            if message.get("error").is_some() {
                return Err(format!("request {id} failed: {message}"));
            }
            results.insert(id, message["result"].clone());
        }
    }
    Ok((code, results))
}

/// R-003: a seeded session of body edits, comment lines shifting declarations, and requests across more files than
/// `file_parse`'s LRU holds answers every request as a fresh database over the same files does, so no handle into an
/// evicted parse outlives it.
#[test]
fn r003_language_server_session_under_file_parse_eviction_equals_a_fresh_database() {
    let test = SeededTest {
        target: "simulation",
        name: "r003_language_server_session_under_file_parse_eviction_equals_a_fresh_database",
        seeds_full: 100,
    };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut states: Vec<(u64, u64)> = (0..SESSION_FILES).map(|index| (u64::from(index), 0)).collect();
        let texts = |states: &[(u64, u64)]| -> Vec<(String, String)> {
            let mut files = vec![(SESSION_ENTRY_PATH.to_owned(), session_main())];
            for (index, (value, comments)) in (0u32..).zip(states) {
                files.push((session_file_path(index), session_file(index, *value, *comments)));
            }
            files
        };
        let initial = texts(&states);
        let mut messages = session_open(&initial);
        let mut requests: Vec<(u64, SessionRequest, SessionFiles)> = Vec::new();
        let mut versions = vec![1u64; SESSION_FILES as usize];
        for step in 0..SESSION_STEPS {
            let index = random.below(u64::from(SESSION_FILES)) as u32;
            match random.below(4) {
                0 | 1 => {
                    let state = &mut states[index as usize];
                    if random.below(2) == 0 {
                        state.0 += 1
                    } else {
                        state.1 = random.below(3)
                    }
                    versions[index as usize] += 1;
                    let path = session_file_path(index);
                    let text = session_file(index, state.0, state.1);
                    messages.push(serde_json::json!({ "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": { "textDocument": { "uri": session_uri(&path), "version": versions[index as usize] },
                                    "contentChanges": [{ "text": text }] } }));
                }
                2 => {
                    let line = u64::from(SESSION_FILES + 5 + index);
                    let character = "    total += file_".len() as u64 + index.to_string().len() as u64 + 1;
                    let request = SessionRequest::Definition { path: SESSION_ENTRY_PATH.to_owned(), line, character };
                    messages.push(request.message(step + 1));
                    requests.push((step + 1, request, texts(&states)));
                }
                _ => {
                    let request = SessionRequest::Symbols { path: session_file_path(index) };
                    messages.push(request.message(step + 1));
                    requests.push((step + 1, request, texts(&states)));
                }
            }
        }
        let (code, results) = lsp_requests_answered(seed, &initial, &messages)?;
        if code != 0 {
            return Err(format!("nya lsp exited {code} after shutdown and exit"));
        }
        for (id, request, files) in &requests {
            let mut fresh_messages = session_open(files);
            fresh_messages.push(request.message(*id));
            let (fresh_code, fresh) = lsp_requests_answered(seed, files, &fresh_messages)?;
            if fresh_code != 0 {
                return Err(format!("the fresh server exited {fresh_code}"));
            }
            if !results.contains_key(id) || results.get(id) != fresh.get(id) {
                return Err(format!(
                    "request {id} answered {:?}, a fresh database {:?}",
                    results.get(id),
                    fresh.get(id)
                ));
            }
        }
        Ok(())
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
// ------------------------------------------------------------------------------------- the build's message loop

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const PROJECT_ROOT: &str = "/project";

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, and `files` under the
/// project root.
fn project_platform(files: &[(&str, &str)]) -> Platform {
    let simulated = Platform::simulated(Seed(0), Faults::NONE);
    let environment =
        harness::sim::SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..simulated };
    checkout::std_write(platform.files.as_ref(), Path::new(STD_PATH));
    for (path, text) in files {
        platform
            .files
            .write(&Path::new(PROJECT_ROOT).join(path), text.as_bytes())
            .expect("the simulated file system writes");
    }
    platform
}

/// `nya <words> -format json` on `platform`: the exit code and every JSON event.
fn command_events(platform: &Platform, words: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(harness::sim::SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    (code, events)
}

/// The texts of the handler's `message <n>: <text>` reports, in the order `n` gives, which is the order the loop
/// received them, whatever order the diagnostics are printed in.
fn loop_messages(events: &[serde_json::Value]) -> Result<Vec<String>, String> {
    let mut numbered: Vec<(u64, String)> = Vec::new();
    for event in events.iter().filter(|event| event["event"] == "diagnostic") {
        let message = event["message"].as_str().unwrap_or_default();
        let Some((number, text)) = message.strip_prefix("message ").and_then(|rest| rest.split_once(": ")) else {
            return Err(format!("a diagnostic the handler did not report: {event}"));
        };
        let number = number.parse().map_err(|_| format!("no message number in {message}"))?;
        numbered.push((number, text.to_owned()));
    }
    numbered.sort();
    Ok(numbered.into_iter().map(|(_, text)| text).collect())
}

const SEQUENCE_BUILD: &str = r#"scope build;

const .{ build, meta, text } := scope "std";
const probe := scope "src/probe";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
    let wanted: build.Subscription = .{ kinds = .{ .file, .declaration, .checked }, tags = .{ probe.Probe } };
    let mut index: u64 = 0;
    let mut anchor: ?meta.Span = .none;
    for message in build.messages(builder, game, wanted) {
        switch message {
            case .file(file): {
                if text.starts_with(file.path, "src/") {
                    anchor = .some(file.span);
                    build.report(builder, meta.Diagnostic.error(file.span, f"message {index}: file {file.path}"));
                    index = index + 1;
                }
            };
            case .declaration(declaration): {
                if let .some(found) := meta.tag_find(declaration, probe.Probe) {
                    let reported := f"message {index}: declaration {found.name}";
                    build.report(builder, meta.Diagnostic.error(declaration.span, reported));
                    index = index + 1;
                }
            };
            case .checked: {
                if let .some(span) := anchor {
                    build.report(builder, meta.Diagnostic.error(span, f"message {index}: checked"));
                    index = index + 1;
                }
            };
            case _: {};
        }
    }
};
"#;

const SEQUENCE_MAIN: &str = r#"scope main;

const a := scope "src/a";
const b := scope "src/b";
const probe := scope "src/probe";

#probe.Probe.{ name = "main.first" }
const first := fn() -> u64 {
    return a.value() + b.value();
};

#probe.Probe.{ name = "main.second" }
const second := fn() -> u64 {
    return first() + 1;
};

const main := fn() {
    _ = second();
};
"#;

const SEQUENCE_A: &str = r#"scope a;

const probe := scope "src/probe";

#probe.Probe.{ name = "a.value" }
const value := fn() -> u64 {
    return 1;
};
"#;

const SEQUENCE_B: &str = r#"scope b;

const a := scope "src/a";
const probe := scope "src/probe";

#probe.Probe.{ name = "b.value" }
const value := fn() -> u64 {
    return a.value() + 1;
};
"#;

const SEQUENCE_PROBE: &str = "scope probe;\n\nconst Probe := struct { name: String; };\n";

/// The canonical order of R-260: files depth first from the root, imports in line order, then the tagged
/// declarations file by file in source order, then `.checked`.
const SEQUENCE_EXPECTED: &[&str] = &[
    "file src/main.nl",
    "file src/a.nl",
    "file src/probe.nl",
    "file src/b.nl",
    "declaration main.first",
    "declaration main.second",
    "declaration a.value",
    "declaration b.value",
    "checked",
];

/// The message loop receives one sequence, the canonical one, under 100 schedule seeds, R-260.
#[test]
fn r260_message_sequence_identical_across_100_schedules() {
    let platform = project_platform(&[
        ("build.nl", SEQUENCE_BUILD),
        ("src/main.nl", SEQUENCE_MAIN),
        ("src/a.nl", SEQUENCE_A),
        ("src/b.nl", SEQUENCE_B),
        ("src/probe.nl", SEQUENCE_PROBE),
    ]);
    let test = SeededTest::new("simulation", "r260_message_sequence_identical_across_100_schedules", 100);
    seeded_run(&test, |seed| {
        let seed_text = seed.0.to_string();
        let (code, events) = command_events(&platform, &["check", PROJECT_ROOT, "-compiler_seed", &seed_text]);
        let messages = loop_messages(&events)?;
        if code != 1 || messages != SEQUENCE_EXPECTED {
            return Err(format!("exit {code} with the sequence {messages:?}"));
        }
        Ok(())
    });
}

const LATE_BUILD: &str = r#"scope build;

const .{ build, meta, text } := scope "std";

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 2 });
    let mut index: u64 = 0;
    let mut anchor: ?meta.Span = .none;
    let mut checked_count: u64 = 0;
    for message in build.messages(builder, game) {
        switch message {
            case .file(file): {
                if text.starts_with(file.path, "src/") {
                    anchor = .some(file.span);
                }
                if text.ends_with(file.path, "late.nl") {
                    build.report(builder, meta.Diagnostic.error(file.span, f"message {index}: file {file.path}"));
                    index = index + 1;
                }
            };
            case .checked: {
                checked_count = checked_count + 1;
                if let .some(span) := anchor {
                    build.report(builder, meta.Diagnostic.error(span, f"message {index}: checked"));
                    index = index + 1;
                }
                if checked_count == 1 {
                    build.add_scope(builder, "generated/bindings", meta.scope_make(.{ ("answer", 42) }));
                }
            };
            case _: {};
        }
    }
};
"#;

const LATE_MAIN: &str = r#"scope main;

const late := scope "src/late";

const main := fn() {
    _ = late.value();
};
"#;

const LATE_FILE: &str = r#"scope late;

const bindings := scope "generated/bindings";

const value := fn() -> u64 {
    return bindings.answer;
};
"#;

/// The file importing the generated path arrives in the round after the one whose handler added it.
const LATE_EXPECTED: &[&str] = &["checked", "file src/late.nl", "checked"];
/// A run taking longer than this is a hang.
const LATE_HANG_NS: u64 = 60_000_000_000;

/// A file importing a scope that the handler adds at `.checked` stays pending through the first round and arrives in
/// the second, never hung, under 100 schedule seeds, R-260. Each seed runs watched, so a hang fails the test instead of
/// stopping it; `NYA_SEED` narrows the run to one seed, and every failure prints its replay line.
#[test]
fn r260_late_generated_import_stays_pending_never_hung_under_100_schedules() {
    let test =
        SeededTest::new("simulation", "r260_late_generated_import_stays_pending_never_hung_under_100_schedules", 100);
    let seeds = seeds_pick(&test, &RealEnvironment::new());
    let replay = |index: usize| format!("NYA_SEED={} cargo test --test {} {}", seeds[index].0, test.target, test.name);
    let platform =
        project_platform(&[("build.nl", LATE_BUILD), ("src/main.nl", LATE_MAIN), ("src/late.nl", LATE_FILE)]);
    let failures: Arc<Mutex<Vec<(usize, String)>>> = Arc::default();
    let run_failures = failures.clone();
    let run_seeds = seeds.clone();
    let work = Arc::new(move |index: usize| {
        let seed_text = run_seeds[index].0.to_string();
        let (code, events) = command_events(&platform, &["check", PROJECT_ROOT, "-compiler_seed", &seed_text]);
        let outcome = loop_messages(&events);
        let expected: Vec<String> = LATE_EXPECTED.iter().map(|text| (*text).to_owned()).collect();
        if code != 1 || outcome != Ok(expected) {
            let failure = format!("exit {code} with the sequence {outcome:?}");
            run_failures.lock().unwrap_or_else(PoisonError::into_inner).push((index, failure));
        }
    });
    let watched = harness::jobs::watched_run(work, 0, seeds.len(), &RealClock::new(), LATE_HANG_NS)
        .expect("the watched thread starts");
    if let Some(hang) = watched.hang {
        panic!("seed {} hung past {LATE_HANG_NS} ns\n{}", seeds[hang.index].0, replay(hang.index));
    }
    if let Some(panic) = watched.panics.first() {
        panic!("seed {} panicked: {}\n{}", seeds[panic.index].0, panic.message, replay(panic.index));
    }
    if let Some((index, failure)) = failures.lock().unwrap_or_else(PoisonError::into_inner).first() {
        panic!("seed {} failed: {failure}\n{}", seeds[*index].0, replay(*index));
    }
}

const LSP_HELPER_PATH: &str = "/project/helper.nl";
const LSP_HELPER_URI: &str = "file:///project/helper.nl";
/// What the simulated client types: programs with and without `helper`, errors, characters past ASCII, an import of
/// no file and one a later phase resolves.
const LSP_MAIN_TEXTS: &[&str] = &[
    "scope main;\n\nconst helper := scope \"helper\";\n\nconst main := fn() -> u8 {\n    return helper.one();\n};\n",
    "scope main;\n\nconst helper := scope \"helper\";\n\nconst main := fn() -> u8 {\n    return helper.two();\n};\n",
    "// \u{1d11e}\nscope main;\n\nconst helper := scope \"helper\";\nconst none := scope \"none\";\n",
    "scope main;\n\nconst main := fn() -> u8 {\n    let \u{e4} := 1;\n    return 300;\n};\n",
    "scope main;\n\nconst main := fn() -> u8 {\n    return 1;\n};\n",
];
const LSP_HELPER_TEXTS: &[&str] = &[
    "scope helper;\n\npub const one := fn() -> u8 {\n    return 1;\n};\n",
    "scope helper;\n\npub const one := fn() -> u16 {\n    return 1;\n};\n",
    "scope helper;\n\npub const one := fn() -> u8 {\n    return missing;\n};\n",
    "scope helper;\n\nconst one := fn( -> u8 {\n",
];
const LSP_STEPS_MAX: u64 = 10;

/// `nya check`'s diagnostics or the client's, each a code, a message and a line from 1, sorted.
type LspReported = Vec<(String, String, u64)>;

/// A seeded session over `main.nl` and `helper.nl`: opens, changes to another text and lines inserted above the
/// scope line, which move every diagnostic below them, closes and saves on disk the client's
/// watcher reports. Gives what the client shows at the end, `main.nl`'s last text, and whether `helper.nl` is open.
fn lsp_schedule(platform: &Platform, seed: Seed) -> (Transcript, String, bool) {
    let mut random = Random::from_seed(seed);
    let pick = |random: &mut Random, texts: &[&'static str]| texts[random.below(texts.len() as u64) as usize];
    let mut script = Script::new();
    let mut main = pick(&mut random, LSP_MAIN_TEXTS).to_owned();
    let mut helper: Option<&str> = None;
    script.open(MAIN_URI, 1, &main);
    for version in 2..random.below(LSP_STEPS_MAX) as i32 + 2 {
        match (random.below(5), helper) {
            (0, Some(open)) => {
                let text = pick(&mut random, LSP_HELPER_TEXTS);
                script.edit(LSP_HELPER_URI, version, open, text);
                helper = Some(text);
            }
            (0, None) => {
                let text = pick(&mut random, LSP_HELPER_TEXTS);
                script.open(LSP_HELPER_URI, version, text);
                helper = Some(text);
            }
            (1, Some(_)) => {
                script.close(LSP_HELPER_URI);
                helper = None;
            }
            (1, None) => {
                let changes = json!([{ "uri": LSP_HELPER_URI, "type": 2 }]);
                script.notify("workspace/didChangeWatchedFiles", json!({ "changes": changes }));
            }
            (draw, _) => {
                let text = match draw {
                    2 => pick(&mut random, LSP_MAIN_TEXTS).to_owned(),
                    _ => format!("// \u{20ac}\n\n{main}"),
                };
                script.edit(MAIN_URI, version, &main, &text);
                main = text;
            }
        }
    }
    let at = main.floor_char_boundary(random.below(main.len() as u64) as usize);
    let places = script.place(MAIN_URI, &main, at);
    let transcript = script.run(platform, seed);
    for id in places {
        if let Err(error) = transcript.response(id) {
            panic!("byte {at} of {main:?} has no answer under {seed:?}: {error}");
        }
    }
    // The server reads an open document's text before the disk's, so the check after it reads the texts saved.
    if platform.files.write(Path::new(MAIN_PATH), main.as_bytes()).is_err()
        || helper.is_some_and(|text| platform.files.write(Path::new(LSP_HELPER_PATH), text.as_bytes()).is_err())
    {
        panic!("the simulated file system writes");
    }
    (transcript, main, helper.is_some())
}

/// What the client shows at a session's end, over every file.
fn lsp_shown(transcript: &Transcript) -> LspReported {
    let mut last: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for params in transcript.publishes() {
        let diagnostics = params["diagnostics"].as_array().cloned().unwrap_or_default();
        last.insert(params["uri"].to_string(), diagnostics);
    }
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let line = |diagnostic: &Value| diagnostic["range"]["start"]["line"].as_u64().map_or(0, |line| line + 1);
    let mut shown: LspReported =
        last.values().flatten().map(|each| (text(&each["code"]), text(&each["message"]), line(each))).collect();
    shown.sort();
    shown
}

const LSP_CIRCLE_MAIN: &str = "scope main;\n\nconst helper := scope \"helper\";\n\npub const most: u8 = 7;\n\n\
                               const main := fn() -> u8 {\n    return helper.one();\n};\n";
/// `helper.nl` as it is opened, edited and opened again, each with an error of its own, in the file or in `main.nl`.
const LSP_CIRCLE_HELPERS: [&str; 3] = [
    "scope helper;\n\nconst main := scope \"main\";\n\npub const one := fn() -> u8 {\n    return missing;\n};\n",
    "scope helper;\n\nconst main := scope \"main\";\n\npub const one := fn() -> u16 {\n    return main.most;\n};\n",
    "scope helper;\n\nconst main := scope \"main\";\n\npub const one := fn() -> u8 {\n    return main.gone;\n};\n",
];
const LSP_APART_URI: &str = "file:///project/apart.nl";
const LSP_APART: &str = "scope apart;\n\nconst value: u8 = 300;\n";
const LSP_CRASHES: &str = "/project/out/crash/compiler";
/// Where the last request asks, `helper.one` in `main.nl`.
const LSP_CIRCLE_ASKED: &str = "one()";
const LSP_CIRCLE_MAIN_EDITED: &str = "scope main;\n\nconst helper := scope \"helper\";\n\n\
                                      const main := fn() -> u8 {\n    return helper.gone();\n};\n";
/// A program that `RefusedFile` keeps from its memory, and one that is opened last.
const LSP_HUGE_PATH: &str = "/project/huge.nl";
const LSP_HUGE_URI: &str = "file:///project/importer.nl";
const LSP_HUGE: &str = "scope importer;\n\nconst huge := scope \"huge\";\n";
const LSP_LATE_URI: &str = "file:///project/late.nl";
const LSP_LATE: &str = "scope late;\n\nconst value: u8 = 400;\n";
/// The messages of `CircleSession::play`, and the probes of the `shutdown` and the `exit` behind them.
const LSP_CIRCLE_MESSAGES: usize = 20;
const LSP_END_PROBES: u64 = 2;
const LSP_CIRCLE_THREADS: usize = 8;
/// One probe in so many is also refused twice, and beside a program that stays refused.
const LSP_CIRCLE_SAMPLE: u64 = 17;

/// Files of which the machine has never the memory to read one, `LSP_HUGE_PATH`.
struct RefusedFile(Arc<dyn FileSystem>);

impl FileSystem for RefusedFile {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        if path == Path::new(LSP_HUGE_PATH) {
            std::panic::panic_any(OutOfMemory { wanted_bytes: LSP_HUGE.len(), taken_bytes: 0 });
        }
        self.0.read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.0.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.0.entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.0.entry_kind(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.0.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.0.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.0.rename(from, to)
    }
}

/// The last message of a session; `Requests` are hover, completion, definition and references at one place.
#[derive(Clone, Copy, Debug)]
enum LastMessage {
    Hover,
    Requests,
    Close(&'static str),
    Edit,
    Open,
}

/// A session over two files that import each other and one apart from them, with the text of each open document, and
/// those whose change was skipped.
struct CircleSession {
    script: Script,
    open: BTreeMap<&'static str, &'static str>,
    skipped: BTreeSet<&'static str>,
}

impl CircleSession {
    /// `has_huge` for one beside a program that stays refused.
    fn new(has_huge: bool) -> Self {
        let mut session = Self { script: Script::new(), open: BTreeMap::new(), skipped: BTreeSet::new() };
        if has_huge {
            session.open(LSP_HUGE_URI, LSP_HUGE);
        }
        session
    }

    fn open(&mut self, uri: &'static str, text: &'static str) {
        self.script.open(uri, 1, text);
        self.open.insert(uri, text);
        self.skipped.remove(uri);
    }

    fn close(&mut self, uri: &'static str) {
        self.script.close(uri);
        self.open.remove(uri);
        self.skipped.remove(uri);
    }

    fn edit(&mut self, uri: &'static str, after: &'static str) {
        self.script.edit(uri, 2, self.open[uri], after);
        self.open.insert(uri, after);
    }

    /// What the reader of the frames sends for a change that the machine had no memory for.
    fn skip(&mut self, uri: &'static str) {
        self.script.notify("$/nya/documentSkipped", json!({ "uri": uri, "message": "skipped" }));
        self.open.remove(uri);
        self.skipped.insert(uri);
    }

    /// The session's first messages: each file opened, edited, saved, closed, opened, skipped and opened again, a
    /// request after each.
    fn play(messages: usize, has_huge: bool) -> Self {
        let [opened, edited, reopened] = LSP_CIRCLE_HELPERS;
        let mut session = Self::new(has_huge);
        for message in 0..messages {
            let script = &mut session.script;
            match message {
                0 => session.open(MAIN_URI, LSP_CIRCLE_MAIN),
                1 => drop(script.symbols(MAIN_URI)),
                2 => session.open(LSP_APART_URI, LSP_APART),
                3 => drop(script.hints(LSP_APART_URI)),
                4 => session.open(LSP_HELPER_URI, opened),
                5 => drop(script.actions(LSP_HELPER_URI)),
                6 => session.edit(LSP_HELPER_URI, edited),
                7 => drop(script.signature_help(MAIN_URI, LSP_CIRCLE_MAIN, LSP_CIRCLE_MAIN.len() - 5)),
                8 => script.notify("textDocument/didSave", json!({ "textDocument": { "uri": LSP_HELPER_URI } })),
                9 => drop(script.formatting(LSP_HELPER_URI)),
                10 => session.close(LSP_HELPER_URI),
                11 => drop(script.semantic_tokens(MAIN_URI)),
                12 => session.close(LSP_APART_URI),
                13 => drop(script.hints(MAIN_URI)),
                14 => session.open(LSP_HELPER_URI, reopened),
                15 => drop(script.actions(LSP_HELPER_URI)),
                16 => session.skip(LSP_HELPER_URI),
                17 => drop(script.symbols(MAIN_URI)),
                18 => session.open(LSP_HELPER_URI, opened),
                _ => drop(script.symbols(LSP_HELPER_URI)),
            }
        }
        session
    }

    /// Adds its last message and gives the ids of its requests.
    fn end(&mut self, last: LastMessage) -> Vec<i32> {
        let asked_at = LSP_CIRCLE_MAIN.find(LSP_CIRCLE_ASKED).expect("`main` calls it");
        match last {
            LastMessage::Hover => return vec![self.script.hover(MAIN_URI, LSP_CIRCLE_MAIN, asked_at)],
            LastMessage::Requests => return self.script.place(MAIN_URI, LSP_CIRCLE_MAIN, asked_at).to_vec(),
            LastMessage::Close(uri) => self.close(uri),
            LastMessage::Edit => self.edit(MAIN_URI, LSP_CIRCLE_MAIN_EDITED),
            LastMessage::Open => self.open(LSP_LATE_URI, LSP_LATE),
        }
        Vec::new()
    }

    /// Runs it with the memory refused at the probes that `probe` and `second` others come before.
    fn run(self, probe: u64, second: u64) -> CircleRun {
        let files = [(MAIN_PATH, LSP_CIRCLE_MAIN), (LSP_HELPER_PATH, LSP_CIRCLE_HELPERS[1]), (LSP_HUGE_PATH, "")];
        let platform = platform_with(Seed(0), &files);
        let platform = Platform { files: Arc::new(RefusedFile(platform.files.clone())), ..platform };
        let probes_before: Arc<[AtomicU64]> = Arc::new([probe, second].map(AtomicU64::new));
        let refusal = FaultProbe::Refusal(probes_before.clone());
        let clock = platform.clock.clone();
        let session = session_begin(SessionOptions { clock, fault_probe: Some(refusal), log_level: Level::Error });
        let request_count = self.script.request_count();
        let transcript = self.script.run_crashing(&platform, Seed(0));
        drop(session.end());
        let probes = probe.wrapping_sub(probes_before[0].load(Ordering::Relaxed)).wrapping_sub(LSP_END_PROBES);
        CircleRun { transcript, request_count, probes, platform }
    }
}

/// A session that ended, with the probes it met before its `shutdown`.
struct CircleRun {
    transcript: Transcript,
    request_count: i32,
    probes: u64,
    platform: Platform,
}

/// A session's first messages and its last one, with what a fresh server says of the documents open then.
struct CircleEnd {
    messages: usize,
    last: LastMessage,
    has_huge: bool,
    shown: BTreeMap<String, Value>,
    answers: Vec<Result<Value, String>>,
}

impl CircleEnd {
    fn new(messages: usize, last: LastMessage, has_huge: bool) -> Self {
        let mut session = CircleSession::play(messages, has_huge);
        let _asked = session.end(last);
        let mut fresh = CircleSession::new(false);
        session.open.iter().for_each(|(&uri, &text)| fresh.open(uri, text));
        session.skipped.iter().for_each(|&uri| fresh.skip(uri));
        let asked =
            if matches!(last, LastMessage::Hover | LastMessage::Requests) { fresh.end(last) } else { Vec::new() };
        let transcript = fresh.run(u64::MAX, u64::MAX).transcript;
        let answers = asked.into_iter().map(|id| lsp_answer(&transcript, id)).collect();
        Self { messages, last, has_huge, shown: lsp_shown_by_file(&transcript), answers }
    }
}

/// The answer to request `id`; every refusal of memory reads the same, whose text holds what else was in use.
fn lsp_answer(transcript: &Transcript, id: i32) -> Result<Value, String> {
    let refusal_same = |error: &str| if error.contains(LSP_REFUSAL) { LSP_REFUSAL } else { error }.to_owned();
    transcript.response(id).cloned().map_err(refusal_same)
}

const LSP_REFUSAL: &str = "no memory for";

/// What is wrong at the end of a session where the memory is refused at `probe` and at `second`: the client shows what
/// a fresh server shows of the documents open then and nothing of any other, the last requests are answered as by the
/// fresh server, and each request is answered once.
fn lsp_refused_session_judge(end: &CircleEnd, probe: u64, second: u64) -> Result<(), String> {
    let mut session = CircleSession::play(end.messages, end.has_huge);
    let asked = session.end(end.last);
    let run = session.run(probe, second);
    let place = format!("after {} messages and {:?}, probes {probe} and {second}", end.messages, end.last);
    let shown = lsp_shown_by_file(&run.transcript);
    if shown != end.shown {
        return Err(format!("{place} the client shows {shown:?}, of a fresh server {:?}", end.shown));
    }
    let answers: Vec<_> = asked.into_iter().map(|id| lsp_answer(&run.transcript, id)).collect();
    if answers != end.answers {
        return Err(format!("{place} the answers are {answers:?}, of a fresh server {:?}", end.answers));
    }
    let mut answered = run.transcript.answered();
    answered.sort();
    // The last is the `shutdown`.
    let mut requests: Vec<String> = (0..=run.request_count).map(|id| id.to_string()).collect();
    requests.sort();
    if answered != requests {
        return Err(format!("{place} the answers to {requests:?} are {answered:?}"));
    }
    let reports = run.platform.files.read_dir(Path::new(LSP_CRASHES)).unwrap_or_default();
    for report in reports {
        let text = run.platform.files.read(&report).map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&text);
        if !text.contains(LSP_REFUSAL) {
            return Err(format!("{place} another crash: {text}"));
        }
    }
    Ok(())
}

/// Judges each session of `cases`, a session's end and the two probes refused.
fn lsp_refused_sessions_judge(cases: Vec<(Arc<CircleEnd>, u64, u64)>) {
    assert!(cases.len() > 100, "the session meets probes");
    let count = cases.len();
    let judge = |(end, probe, second): (Arc<CircleEnd>, u64, u64)| lsp_refused_session_judge(&end, probe, second);
    let judged = map(&ThreadExecutor::new(LSP_CIRCLE_THREADS), cases, Arc::new(judge));
    let mut wrong = judged.into_iter().filter_map(|judged| judged.expect("no session panics").err());
    if let Some(first) = wrong.next() {
        panic!("{} of {count} sessions, the first {first}", 1 + wrong.count());
    }
}

/// The probes that the message `messages` of a session meets, its jobs with it.
fn lsp_message_probes(messages: usize, has_huge: bool) -> Range<u64> {
    let probes_of = |messages| CircleSession::play(messages, has_huge).run(u64::MAX, u64::MAX).probes;
    probes_of(messages - 1)..probes_of(messages)
}

/// Wherever a session is refused memory once, its next message makes the client whole again: a hover, and at every other
/// probe one of more requests, a close, an edit and an opening.
#[test]
fn a_session_refused_memory_at_any_probe_is_whole_after_the_next_message() {
    let mut cases = Vec::new();
    for messages in 1..=LSP_CIRCLE_MESSAGES {
        let closed =
            if [5..=10, 15..=20].iter().any(|open| open.contains(&messages)) { LSP_HELPER_URI } else { MAIN_URI };
        let end = |last| Arc::new(CircleEnd::new(messages, last, false));
        let asked = end(LastMessage::Hover);
        let others = [LastMessage::Close(closed), LastMessage::Edit, LastMessage::Open, LastMessage::Requests].map(end);
        for probe in lsp_message_probes(messages, false) {
            cases.push((asked.clone(), probe, u64::MAX));
            if probe % 2 == 0 {
                cases.push((others[(probe / 2 % 4) as usize].clone(), probe, u64::MAX));
            }
        }
    }
    lsp_refused_sessions_judge(cases);
}

/// The same where the message after the refusal is refused memory too, and beside a program that is refused at every
/// message, which shows its refusal at the end.
#[test]
fn a_session_refused_memory_twice_or_beside_a_refused_program_is_whole_after_the_next_message() {
    let mut cases = Vec::new();
    for messages in 1..LSP_CIRCLE_MESSAGES {
        let twice = Arc::new(CircleEnd::new(messages + 1, LastMessage::Hover, false));
        for probe in lsp_message_probes(messages, false).filter(|probe| probe % LSP_CIRCLE_SAMPLE == 0) {
            let probes = CircleSession::play(messages + 1, false).run(probe, u64::MAX).probes;
            let after = probes.saturating_sub(probe + 1).max(1);
            cases.push((twice.clone(), probe, probe + 1 + probe * 7 % after));
        }
        let beside = Arc::new(CircleEnd::new(messages, LastMessage::Hover, true));
        for probe in lsp_message_probes(messages, true).filter(|probe| probe % LSP_CIRCLE_SAMPLE == 0) {
            cases.push((beside.clone(), probe, u64::MAX));
        }
    }
    lsp_refused_sessions_judge(cases);
}

/// The diagnostics the client shows at a session's end by file, those with none left out.
fn lsp_shown_by_file(transcript: &Transcript) -> BTreeMap<String, Value> {
    let mut last = BTreeMap::new();
    for params in transcript.publishes() {
        last.insert(params["uri"].to_string(), params["diagnostics"].clone());
    }
    for diagnostic in last.values_mut().filter_map(Value::as_array_mut).flatten() {
        if diagnostic["message"].to_string().contains(LSP_REFUSAL) {
            diagnostic["message"] = json!(LSP_REFUSAL);
        }
    }
    last.retain(|_, diagnostics| diagnostics.as_array().is_some_and(|found| !found.is_empty()));
    last
}

/// The language server under seeded edits and schedules shows at the end what `nya check` reports for the same texts,
/// R-081, one outcome for a seed; under the standard faults, whose failed reads it reports, no job panics. Each law
/// that must hold once in a run does over the seeds.
#[test]
fn language_server_schedules() {
    let test = SeededTest::new("simulation", "language_server_schedules", 60);
    // Every one of the tables at first, so one that no run read is named too.
    let once = |name, is_once: bool| is_once.then_some(name);
    let server_laws =
        ServerState::LAWS.iter().filter_map(|law| once(law.name, matches!(law.check, LawCheck::Sometimes(_))));
    let loaded_laws =
        FrontendState::LAWS.iter().filter_map(|law| once(law.name, matches!(law.check, LawCheck::Sometimes(_))));
    let mut never_met: BTreeSet<&str> = server_laws.chain(loaded_laws).collect();
    let mut runs = 0;
    seeded_run(&test, |seed| {
        let saved = LSP_HELPER_TEXTS[seed.0 as usize % LSP_HELPER_TEXTS.len()];
        let session = |seed| {
            let platform = platform_with(seed, &[(MAIN_PATH, ""), (LSP_HELPER_PATH, saved)]);
            (lsp_schedule(&platform, seed), platform)
        };
        let ((transcript, main, helper_open), platform) = session(seed);
        transcript.crash_free();
        let mut checked = check_run(&platform, MAIN_PATH, &[]).1;
        if helper_open && !main.contains("scope \"helper\"") {
            checked.extend(check_run(&platform, LSP_HELPER_PATH, &[]).1);
        }
        checked.sort();
        let shown = lsp_shown(&transcript);
        if shown != checked {
            return Err(format!("the client shows {shown:?}, `nya check` reports {checked:?}, over {main:?}"));
        }
        let messages = |transcript: &Transcript| format!("{:?}", transcript.messages);
        if messages(&session(seed).0.0) != messages(&transcript) {
            return Err(format!("two sessions of {seed:?} differ"));
        }
        runs += 1;
        never_met.retain(|name| !platform.invariants.laws_met().contains(name));
        let faulted = std_write(Platform::simulated(seed, Faults::STANDARD));
        let _written = faulted.files.write(Path::new(LSP_HELPER_PATH), saved.as_bytes());
        let mut script = Script::new();
        script.open(MAIN_URI, 1, LSP_MAIN_TEXTS[0]);
        script.edit(MAIN_URI, 2, LSP_MAIN_TEXTS[0], LSP_MAIN_TEXTS[2]);
        script.notify("textDocument/didSave", json!({ "textDocument": { "uri": MAIN_URI } }));
        script.place(MAIN_URI, LSP_MAIN_TEXTS[2], LSP_MAIN_TEXTS[2].len() / 2);
        script.run(&faulted, seed).crash_free();
        Ok(())
    });
    // A run of fewer seeds than the budget, a replay, may miss one.
    assert!(runs < test.seeds_full as usize || never_met.is_empty(), "never held: {never_met:?}");
}
