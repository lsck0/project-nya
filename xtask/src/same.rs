//! `cargo xtask same`: the bytes `nya` gives before and after a change that must not alter them, as each step of a
//! refactor. It is no step of the gate, since a feature changes output rightly, and it records nothing, so nothing goes
//! stale: both compilers run each time.
//!
//! It takes a parent commit and compares it with the working tree. `same_run` works in this order:
//!
//! 1. `nya_pair_build`, `parent.rs`, builds the parent's `nya` and the change's, and `library_copy` copies the change's
//!    `lib/`, so that no run writes into the checkout.
//! 2. `corpus_list` lists the programs with the command lines each is compiled by: the scopes of `lib/`, headers to
//!    bind, the examples, the cases of the golden document, generated programs, and those with an error in every file.
//! 3. `programs_compare` takes them on several threads, each in a directory of its own. `program_files` gives a
//!    program's files, generated ones by the parent's `nya`.
//! 4. `command_compare` runs each command line with the parent's `nya` on one thread and with the change's on each
//!    count of threads, `Comparison::command_run`, both in the same directory and over the change's `lib/`.
//! 5. `runs_compare` compares how a run ended, both streams and every file left behind: objects, the executable with
//!    its notices, interfaces and sources rewritten in place. `line_normalize` takes out what differs between two runs
//!    of one compiler.
//! 6. A difference is one `ci: FAIL same` line, and both runs are kept under `target/same/differences/`. So is a run
//!    that says nothing of the compiler, `run_failure`: one past its limit, ended by a signal, or a wrong command line.
//! 7. `tally_print` says what was compared: how the programs end, how many stop early, and the objects.
//!
//! What it does not compare:
//!
//! - The compilers as they ship: both are built with the profile of the tests, `opt-level` 1 with assertions.
//! - Frames of the language server, and `nya run`, `nya version`, `nya test` and every other command not in
//!   `program_lines`, `header_programs` or `GOLDEN_COMMANDS`.
//! - Of a program with an error in `lib/`, as each that reads a part of it that holds forms not built yet: any stage past
//!   the dump `check`. A program with an error builds nothing.
//! - Dumps on 1 and 32 threads, in `--quick` and for golden cases and generated programs; `--quick` also leaves out most
//!   of the corpus, each file of `lib/` by itself, and every target but the host, whose objects alone it compares.
//! - Crash reports, which hold times. That a run crashed shows in its exit code.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::archives::{directory_remove, tree_copy};
use crate::change::Change;
use crate::ci::environment_enter;
use crate::counts::files_list;
use crate::parent::{changed_paths, nya_pair_build};
use crate::traceability::line_print;
use crate::{Failures, arguments_end, file_read, target_directory};

const STEP: &str = "same";
const GOLDEN_PATH: &str = "tests/golden/language.md";
const LIBRARY_PATH: &str = "lib";
/// What `nya` is built from.
const COMPILER_PATHS: &[&str] = &["crates", ".cargo", "Cargo.toml", "Cargo.lock", "devenv.nix", "devenv.lock"];
const EXAMPLES_PATH: &str = "examples";
const ASSETS_PATH: &str = "assets";
/// The headers that `nya bind` reads.
const HEADERS: &[BoundHeader] = &[
    BoundHeader { root: "tests/bind", copied: "box3d", header: "box3d/include/box3d/box3d.h" },
    BoundHeader { root: "vendor", copied: "sdl/include", header: "sdl/include/SDL3/SDL.h" },
    BoundHeader { root: "tests/bind", copied: "ufbx", header: "ufbx/ufbx.h" },
];
const MAIN_PATH: &str = "main.nl";
/// The files a case of the golden document may have its `main` in, in the order asked.
const GOLDEN_ROOTS: &[&str] = &[MAIN_PATH, "src/main.nl"];
/// The thread counts of the change's runs; the parent runs on one, so a difference between counts shows too.
const THREADS: &[usize] = &[1, 8, 32];
/// The one count of the quick form's dumps, and of the full form's checks of a scope of `lib/` by itself.
const THREADS_MANY: &[usize] = &[8];
/// The targets of `nya build -target`, R-012, whose objects the full form compares for a few programs. A name that the
/// compiler does not know fails the run as a wrong command line.
const TARGETS: &[&str] = &[
    "x86_64-linux",
    "aarch64-linux",
    "riscv64-linux",
    "aarch64-android",
    "x86_64-android",
    "riscv64-android",
    "x86_64-windows",
    "aarch64-windows",
    "wasm64-web",
];
/// The dumps of `nya check`, in the order of the stages.
const CHECK_DUMPS: &[&str] = &[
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
];
/// The last of `CHECK_DUMPS` that says anything where `lib/` holds an error.
const LIBRARY_ERROR_DUMP: &str = "check";
const BUILD_DUMPS: &[&str] = &["llvm", "llvm_passes"];
const MODES: &[&str] = &["debug", "release"];
const FORMATS: &[&str] = &["json", "short", "human"];
/// The cases that run the interpreter to its limit of steps, which takes twenty seconds each time: `nya check` in one
/// format alone.
const GOLDEN_LONG: &[&str] = &["s17_step_budget_exceeded"];
/// The commands of the golden document's own command lines that run here: they start no program and reach no network.
const GOLDEN_COMMANDS: &[&str] = &["bind", "build", "check", "fix", "format", "query"];
const OBJECTS_PATH: &str = "out/cache";
const EXECUTABLES_PATH: &str = "out/bin";
/// The exit code of a wrong command line, and of a form or a command that a later phase brings.
const USAGE_CODE: i32 = 2;
/// How long one run may take before it counts as hanging, as `timeout` reads it.
const RUN_LIMIT: &str = "600s";
/// After how many programs a run says how far it is.
const PROGRESS_STEP: usize = 500;
/// The differences printed and kept, the first ones found; those past them are counted.
const DIFFERENCES_KEPT: usize = 20;
/// How much of each file of a kept run is copied, since a dump of `lib/` takes hundreds of megabytes.
const KEPT_FILE_BYTES: u64 = 16 << 20;
/// How much of a differing line a failure quotes, in characters.
const QUOTE_LENGTH: usize = 160;

/// How many programs a run takes. `golden_step` is every how many cases of the golden document one is taken, `broken`
/// the generated programs with an error in every file, `targets_generated` and `targets_examples` those that are built
/// for each of `TARGETS` too, and `scopes_alone` whether each scope of `lib/` is checked by itself beside all of them
/// in one program. `large` is how `lib/` is compiled, whose tokens and trees are hundreds of megabytes, and
/// `generated_program` how the generated ones are, of which many have the same forms.
struct Extent {
    golden_step: usize,
    generated: u64,
    broken: u64,
    targets_generated: u64,
    targets_examples: bool,
    scopes_alone: bool,
    examples: Compilations,
    golden: Compilations,
    large: Compilations,
    generated_program: Compilations,
}

/// The formats a program is checked in and the stages dumped, both but the first format on `dump_threads`.
struct Compilations {
    formats: &'static [&'static str],
    check_dumps: &'static [&'static str],
    build_dumps: &'static [&'static str],
    dump_threads: &'static [usize],
}

/// Dumps on one count of threads: the report in one format and the objects are compared on every one.
const DUMPS_ONCE: Compilations = Compilations { dump_threads: THREADS_MANY, ..EVERY_COMPILATION };
const EVERY_COMPILATION: Compilations =
    Compilations { formats: FORMATS, check_dumps: CHECK_DUMPS, build_dumps: BUILD_DUMPS, dump_threads: THREADS };

const FULL: Extent = Extent {
    golden_step: 1,
    generated: 1_000,
    broken: 200,
    targets_generated: 4,
    targets_examples: true,
    scopes_alone: true,
    examples: EVERY_COMPILATION,
    golden: DUMPS_ONCE,
    large: EVERY_COMPILATION,
    generated_program: DUMPS_ONCE,
};
const QUICK: Extent = Extent {
    golden_step: 32,
    generated: 16,
    broken: 8,
    targets_generated: 0,
    targets_examples: false,
    scopes_alone: false,
    examples: DUMPS_ONCE,
    golden: DUMPS_ONCE,
    large: Compilations { formats: &["json"], check_dumps: &["check"], build_dumps: &[], dump_threads: THREADS_MANY },
    generated_program: DUMPS_ONCE,
};

// ------------------------------------------------------------------------------------------------------------ the run

/// `cargo xtask same [--quick] [--parent <commit>]`.
pub fn same_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    let root = Path::new(".");
    let mut arguments = Change::from_arguments(STEP, arguments, root)?;
    let quick = arguments.rest.iter().position(|argument| argument == "--quick");
    let extent = if quick.is_some() { &QUICK } else { &FULL };
    if let Some(index) = quick {
        arguments.rest.remove(index);
    }
    arguments_end(STEP, &arguments.rest)?;
    if let Some(code) = environment_enter()? {
        return Ok(code);
    }
    let Some(parent) = arguments.change.parent else {
        return Err(Failures::one(STEP, "parent", "the change has no parent commit"));
    };

    let root = std::env::current_dir().map_err(|error| Failures::one(STEP, "directory", error))?;
    let target = root.join(target_directory());
    let scratch = target.join(STEP);
    directory_empty(&scratch)?;
    let is_compiler = |path: &String| COMPILER_PATHS.iter().any(|part| Path::new(path).starts_with(part));
    if !changed_paths(&root, &parent)?.iter().any(is_compiler) {
        line_print("ci: same compares a compiler with itself: no file of it differs from the parent's");
    }
    let archives = target.join("archives");
    if !archives.exists() {
        line_print("ci: same links no program with C libraries: cargo xtask archives has not made target/archives");
    }
    let started = Instant::now();
    let pair = nya_pair_build(&root, &parent, &scratch)?;
    let built = started.elapsed();
    if file_bytes(&pair.parent)? == file_bytes(&pair.change)? {
        line_print("ci: same compares a compiler with itself: both executables hold the same bytes");
    }
    let library = library_copy(&root, &scratch)?;
    let programs = corpus_list(&root, &library, extent)?;
    let comparison = Comparison {
        parent: pair.parent,
        change: pair.change,
        library,
        archives,
        scratch: scratch.clone(),
        tally: Mutex::new(Tally::default()),
    };
    // Half of the processors: a run has threads of its own, and one over the whole of `lib/` takes 0.7 GB.
    let workers = std::thread::available_parallelism().map_or(1, |count| count.get().div_ceil(2));
    let started = Instant::now();
    comparison.programs_compare(&programs, workers)?;

    let tally = comparison.tally.into_inner().unwrap_or_else(PoisonError::into_inner);
    line_print(&format!(
        "ci: same {} programs, {} runs against {}, built in {} s, compared in {} s",
        programs.len(),
        tally.runs,
        &parent[..parent.len().min(12)],
        built.as_secs(),
        started.elapsed().as_secs(),
    ));
    tally_print(&tally);
    let failures = tally_failures(tally);
    if failures.lines.is_empty() {
        directory_remove(&scratch).map_err(step_failure)?;
    }
    failures.into_result().map(|()| ExitCode::SUCCESS)
}

/// The change's `lib/` in a directory of its own.
fn library_copy(root: &Path, scratch: &Path) -> Result<PathBuf, Failures> {
    let library = scratch.join(LIBRARY_PATH);
    tree_copy(&root.join(LIBRARY_PATH), &library).map_err(step_failure)?;
    Ok(library)
}

/// What the runs compared and found. `ends` counts the programs that end each way in their first command line, on the
/// parent. `stopped_by_library` are those whose first command line finds an error in `lib/`, and `stopped` those with
/// another error, a refusal or a crash. `objects` and `executables` are the files that a run of the parent's gave and
/// one of the change's was held against. `differences` are the first `DIFFERENCES_KEPT` in the order found, and
/// `differences_more` how many more there are.
#[derive(Default)]
struct Tally {
    runs: usize,
    ends: BTreeMap<String, usize>,
    stopped_by_library: usize,
    stopped: usize,
    objects: usize,
    executables: usize,
    differences: Vec<Difference>,
    differences_more: usize,
}

fn tally_print(tally: &Tally) {
    let ends: Vec<String> = tally.ends.iter().map(|(end, count)| format!("{count} with {end}")).collect();
    line_print(&format!("ci: same programs end on the parent: {}", ends.join(", ")));
    line_print(&format!(
        "ci: same {} programs stop at an error in lib/, past its check, and {} at one of their own or a refusal, before \
         any build",
        tally.stopped_by_library, tally.stopped,
    ));
    line_print(&format!("ci: same {} objects and {} executables compared", tally.objects, tally.executables));
}

/// The differences, those that are kept in the order of the programs. A run that compared no object fails too.
fn tally_failures(mut tally: Tally) -> Failures {
    let mut failures = Failures::default();
    tally.differences.sort();
    for difference in &tally.differences {
        failures.push(STEP, &difference.program, &difference.message);
    }
    if tally.differences_more > 0 {
        failures.push(STEP, "programs", format!("{} more differences", tally.differences_more));
    }
    if tally.objects == 0 {
        failures.push(STEP, "programs", "no program built, so no object was compared");
    }
    failures
}

// ------------------------------------------------------------------------------------------------------------- corpus

/// A program and the command lines it is compiled by.
struct Program {
    name: String,
    source: Source,
    lines: Vec<CommandLine>,
}

enum Source {
    Files(Vec<ProgramFile>),
    Generated(Generated),
}

/// The files `nya develop corpus` writes from the seed, `broken` with an error in each.
#[derive(Clone, Copy)]
struct Generated {
    seed: u64,
    broken: bool,
}

/// A file by its path from the program's directory.
#[derive(Clone)]
struct ProgramFile {
    path: PathBuf,
    bytes: Vec<u8>,
}

/// The words after `nya`, without `-compiler_threads`. `is_golden` says that the golden document wrote it, and so it may
/// mean a wrong one.
struct CommandLine {
    words: Vec<String>,
    threads: &'static [usize],
    needs: Reached,
    is_golden: bool,
}

/// How far the check of a program comes, by its first command line, and how far it must for another line to say more.
/// `LibraryError` is an error in `lib/`, `ProgramError` one in the program alone, or a refusal.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reached {
    LibraryError,
    ProgramError,
    Checked,
}

impl CommandLine {
    fn new(words: &[&str], threads: &'static [usize], needs: Reached) -> Self {
        Self { words: words.iter().map(|&word| word.to_owned()).collect(), threads, needs, is_golden: false }
    }
}

/// The programs of a run, those that take longest first.
fn corpus_list(root: &Path, library: &Path, extent: &Extent) -> Result<Vec<Program>, Failures> {
    let mut programs = library_programs(library, extent)?;
    programs.extend(header_programs(root)?);
    programs.extend(example_programs(root, extent)?);
    programs.extend(golden_programs(&file_read(GOLDEN_PATH)?, extent));
    programs.extend((0..extent.generated).map(|seed| {
        Program {
            name: format!("generated-{seed}"),
            source: Source::Generated(Generated { seed, broken: false }),
            lines: [
                program_lines(MAIN_PATH, &extent.generated_program),
                if seed < extent.targets_generated { target_lines(MAIN_PATH) } else { Vec::new() },
            ]
            .into_iter()
            .flatten()
            .collect(),
        }
    }));
    programs.extend((0..extent.broken).map(|seed| Program {
        name: format!("broken-{seed}"),
        source: Source::Generated(Generated { seed, broken: true }),
        lines: program_lines(MAIN_PATH, &extent.generated_program),
    }));
    Ok(programs)
}

/// Every command line that compiles a program for the host: `nya check` in each format, the first of which decides on the
/// rest, each dump, and the objects and the executable of both modes.
fn program_lines(main: &str, compilations: &Compilations) -> Vec<CommandLine> {
    let Compilations { formats, check_dumps, build_dumps, dump_threads } = *compilations;
    let mut lines = Vec::new();
    for (index, format) in formats.iter().enumerate() {
        let threads = if index == 0 { THREADS } else { dump_threads };
        lines.push(CommandLine::new(&["check", main, "-format", format], threads, Reached::LibraryError));
    }
    let mut needs = Reached::LibraryError;
    for stage in check_dumps {
        let words = ["check", main, "-format", "json", "-compiler_dump", stage];
        lines.push(CommandLine::new(&words, dump_threads, needs));
        if *stage == LIBRARY_ERROR_DUMP {
            needs = Reached::ProgramError;
        }
    }
    for mode in MODES {
        let words = ["build", main, mode, "-format", "json"];
        lines.push(CommandLine::new(&words, THREADS, Reached::Checked));
    }
    for stage in build_dumps {
        let words = ["build", main, "-format", "json", "-compiler_dump", stage];
        lines.push(CommandLine::new(&words, dump_threads, Reached::Checked));
    }
    lines
}

/// The builds for every target, of which one that is not the host's writes its objects and refuses the link.
fn target_lines(main: &str) -> Vec<CommandLine> {
    let mut lines = Vec::new();
    for target in TARGETS {
        for mode in MODES {
            let words = ["build", main, mode, "-format", "json", "-target", target];
            lines.push(CommandLine::new(&words, THREADS_MANY, Reached::Checked));
        }
    }
    lines
}

/// One program that imports every scope of `lib/`, and each file of `lib/` checked where it stands: a form of a later
/// phase ends the first at once in some dumps. Each has one command line, since a line takes seconds and the first one
/// of a program with an error in `lib/` leaves out the rest.
fn library_programs(library: &Path, extent: &Extent) -> Result<Vec<Program>, Failures> {
    let mut scopes = Vec::new();
    let mut alone = Vec::new();
    for path in files_under(library)? {
        if path.extension().is_none_or(|extension| extension != "nl") {
            continue;
        }
        let scope = path.with_extension("");
        let is_index = scope.file_name().is_some_and(|name| name == "index");
        let scope = if is_index { scope.parent().unwrap_or(&scope) } else { &scope };
        scopes.push(scope.to_string_lossy().into_owned());
        let shown = library.join(&path).to_string_lossy().into_owned();
        let words = ["check", &shown, "-format", "json"];
        let expand = [words.as_slice(), &["-compiler_dump", "expand"]].concat();
        alone.extend([words.as_slice(), &expand].map(|words| Program {
            name: format!("{LIBRARY_PATH}/{}", path.display()),
            source: Source::Files(Vec::new()),
            lines: vec![CommandLine::new(words, THREADS_MANY, Reached::LibraryError)],
        }));
    }

    let mut text = "scope main;\n\n".to_owned();
    for (index, scope) in scopes.iter().enumerate() {
        text.push_str(&format!("const scope_{index} := scope \"{scope}\";\n"));
    }
    text.push_str("\nconst main := fn() {};\n");
    let main = ProgramFile { path: MAIN_PATH.into(), bytes: text.into_bytes() };
    // It has errors as long as `lib/` holds forms that are not built yet, so `nya build` would say the same again.
    let lines = program_lines(MAIN_PATH, &extent.large).into_iter().filter(|line| line.needs != Reached::Checked);
    let source =
        |line| Program { name: LIBRARY_PATH.to_owned(), source: Source::Files(vec![main.clone()]), lines: vec![line] };
    let mut programs: Vec<Program> = lines.map(source).collect();
    if extent.scopes_alone {
        programs.extend(alone);
    }
    Ok(programs)
}

/// A header of a C library, by its path from `root`, and what of `root` is copied for it.
struct BoundHeader {
    root: &'static str,
    copied: &'static str,
    header: &'static str,
}

/// `nya bind` over the headers of C libraries, which writes interface files.
fn header_programs(root: &Path) -> Result<Vec<Program>, Failures> {
    let mut programs = Vec::new();
    for BoundHeader { root: directory, copied, header } in HEADERS {
        let lines = vec![
            CommandLine::new(&["bind", header, "-format", "json"], THREADS, Reached::LibraryError),
            CommandLine::new(
                &["bind", header, "-format", "json", "-compiler_dump", "bind"],
                THREADS_MANY,
                Reached::Checked,
            ),
        ];
        let source = Source::Files(files_read(&root.join(directory), Path::new(copied))?);
        programs.push(Program { name: format!("{directory}/{header}"), source, lines });
    }
    Ok(programs)
}

fn example_programs(root: &Path, extent: &Extent) -> Result<Vec<Program>, Failures> {
    let assets = files_read(root, Path::new(ASSETS_PATH))?;
    let examples = files_read(root, Path::new(EXAMPLES_PATH))?;
    let mut programs = Vec::new();
    for example in examples.iter().filter(|file| file.path.ends_with(MAIN_PATH)) {
        let directory = example.path.parent().unwrap_or(&example.path);
        let own = examples.iter().filter(|file| file.path.starts_with(directory));
        let main = example.path.to_string_lossy();
        let mut lines = program_lines(&main, &extent.examples);
        if extent.targets_examples {
            lines.extend(target_lines(&main));
        }
        programs.push(Program {
            name: directory.to_string_lossy().into_owned(),
            // An example embeds files of `assets/` by their place from its own.
            source: Source::Files(own.chain(&assets).cloned().collect()),
            lines,
        });
    }
    Ok(programs)
}

// --------------------------------------------------------------------------------------------------- golden document

/// A case of the golden document as far as it is compiled here: its files and the words of its `command:` line.
#[derive(Default)]
struct GoldenCase {
    id: String,
    files: Vec<ProgramFile>,
    command: Vec<String>,
}

/// The cases of the golden document that run here, of every phase: one whose forms are not built yet holds the refusal
/// of a phase.
fn golden_programs(document: &str, extent: &Extent) -> Vec<Program> {
    let mut programs = Vec::new();
    for case in golden_cases_parse(document).into_iter().step_by(extent.golden_step) {
        let has_file = |root: &&&str| case.files.iter().any(|file| file.path == Path::new(root));
        let mut lines = Vec::new();
        if let Some(main) = GOLDEN_ROOTS.iter().find(has_file) {
            lines = program_lines(main, &extent.golden);
        }
        if GOLDEN_LONG.contains(&case.id.as_str()) {
            lines.truncate(1);
        }
        if case.command.first().is_some_and(|name| GOLDEN_COMMANDS.contains(&name.as_str())) {
            let needs = Reached::LibraryError;
            lines.push(CommandLine { words: case.command, threads: THREADS, needs, is_golden: true });
        }
        if lines.is_empty() {
            continue;
        }
        programs.push(Program { name: format!("golden-{}", case.id), source: Source::Files(case.files), lines });
    }
    programs
}

/// Reads the cases; `tests/golden.rs` holds the document to its format. A file a remote serves or a link is left out.
fn golden_cases_parse(document: &str) -> Vec<GoldenCase> {
    let mut cases: Vec<GoldenCase> = Vec::new();
    let mut lines = document.lines();
    while let Some(line) = lines.next() {
        if let Some(metadata) = line.strip_prefix("<!-- case: ") {
            let id = metadata.split(" | ").next().unwrap_or_default().to_owned();
            cases.push(GoldenCase { id, ..GoldenCase::default() });
        }
        let Some(fence) = line.strip_prefix("```") else { continue };
        let block: Vec<&str> = lines.by_ref().take_while(|line| *line != "```").collect();
        let Some(case) = cases.last_mut() else { continue };
        if fence == "expected" {
            let command = block.iter().find_map(|line| line.strip_prefix("command: nya "));
            case.command = command.map(words_split).unwrap_or_default();
        } else if let Some((language, path)) = fence.split_once(" path=")
            && language != "link"
            && !path.contains(' ')
        {
            let bytes = block.iter().flat_map(|line| [line.as_bytes(), b"\n"]).flatten().copied().collect();
            case.files.push(ProgramFile { path: path.into(), bytes });
        }
    }
    cases
}

/// The words of a command line, quoted as a shell reads them.
fn words_split(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for character in line.chars() {
        match quote {
            Some(open) if open == character => quote = None,
            None if matches!(character, '"' | '\'') => quote = Some(character),
            None if character == ' ' => words.push(std::mem::take(&mut word)),
            _ => word.push(character),
        }
    }
    words.push(word);
    words.retain(|word| !word.is_empty());
    words
}

// ------------------------------------------------------------------------------------------------- generated programs

/// The lines of the generated program of a seed: from a file or two to about ten.
fn generated_lines(seed: u64) -> u64 {
    100 + seed * 37 % 700
}

/// One way to break a line: the text searched in it, and what takes its place.
#[derive(Clone, Copy)]
struct Break {
    searched: &'static str,
    replacement: &'static str,
}

const BREAKS: [Break; 3] = [
    Break { searched: ";", replacement: "" },
    Break { searched: " := ", replacement: " := missing_name + " },
    Break { searched: ": u64 = ", replacement: ": b8 = 1 + " },
];

/// Breaks one line of each file behind its `scope`, so that a report holds errors of many files. The seed chooses the
/// line and the error: a statement without its end, a name that does not exist, or a number of the wrong type.
fn files_break(files: &mut [ProgramFile], seed: u64) {
    for (index, file) in files.iter_mut().enumerate() {
        let text = String::from_utf8_lossy(&file.bytes).into_owned();
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let choice = seed as usize + index;
        let Break { searched, replacement } = BREAKS[choice % BREAKS.len()];
        let candidates: Vec<usize> = (1..lines.len()).filter(|&line| lines[line].contains(searched)).collect();
        if let Some(&line) = candidates.get(choice * 7 % candidates.len().max(1)) {
            lines[line] = lines[line].replacen(searched, replacement, 1);
        }
        file.bytes = lines.iter().flat_map(|line| [line.as_bytes(), b"\n"]).flatten().copied().collect();
    }
}

// --------------------------------------------------------------------------------------------------------- comparison

/// A program with its files written out, and the directory its runs are made in.
#[derive(Clone, Copy)]
struct ProgramUnit<'a> {
    program: &'a Program,
    files: &'a [ProgramFile],
    place: &'a Path,
}

/// One run of one compiler: the files it finds and the words after `nya`.
#[derive(Clone, Copy)]
struct Invocation<'a> {
    nya: &'a Path,
    files: &'a [ProgramFile],
    words: &'a [String],
}

/// The two compilers under comparison and what the runs found. Both compile `library`, the copy of the change's `lib/`.
struct Comparison {
    parent: PathBuf,
    change: PathBuf,
    library: PathBuf,
    archives: PathBuf,
    scratch: PathBuf,
    tally: Mutex<Tally>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Difference {
    program: String,
    message: String,
}

/// What a run of `nya` left: how it ended, and its streams and files in a directory of its own.
struct Run {
    status: ExitStatus,
    directory: PathBuf,
}

impl Run {
    fn stream(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }

    fn project(&self) -> PathBuf {
        self.directory.join("project")
    }
}

impl Comparison {
    fn tally(&self) -> MutexGuard<'_, Tally> {
        self.tally.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the programs in their order on `workers` threads.
    fn programs_compare(&self, programs: &[Program], workers: usize) -> Result<(), Failures> {
        let next = AtomicUsize::new(0);
        let broken = Mutex::new(Failures::default());
        std::thread::scope(|scope| {
            for worker in 0..workers {
                let (next, broken) = (&next, &broken);
                scope.spawn(move || {
                    let place = self.scratch.join(format!("worker-{worker}"));
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(program) = programs.get(index) else { break };
                        if index > 0 && index.is_multiple_of(PROGRESS_STEP) {
                            line_print(&format!("ci: same is at program {index} of {}", programs.len()));
                        }
                        if let Err(failures) = self.program_compare(program, &place) {
                            let mut broken = broken.lock().unwrap_or_else(PoisonError::into_inner);
                            broken.lines.extend(failures.lines);
                            next.store(programs.len(), Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        broken.into_inner().unwrap_or_else(PoisonError::into_inner).into_result()
    }

    /// Compares the program's lines in turn. The first one says which of the rest have more to say.
    fn program_compare(&self, program: &Program, place: &Path) -> Result<(), Failures> {
        let files = self.program_files(program, place)?;
        let Some((first, rest)) = program.lines.split_first() else { return Ok(()) };
        let unit = ProgramUnit { program, files: &files, place };
        let expected = self.command_compare(&unit, first)?;
        let reached = self.reached(&expected)?;
        {
            let mut tally = self.tally();
            *tally.ends.entry(expected.status.to_string()).or_default() += 1;
            match reached {
                Reached::LibraryError => tally.stopped_by_library += 1,
                Reached::ProgramError => tally.stopped += 1,
                Reached::Checked => {}
            }
        }
        for line in rest.iter().filter(|line| line.needs <= reached) {
            self.command_compare(&unit, line)?;
        }
        Ok(())
    }

    /// How far the run came. An error stands where its primary span does: one of the program's own may show a second
    /// place in `lib/`.
    fn reached(&self, run: &Run) -> Result<Reached, Failures> {
        if run.status.success() {
            return Ok(Reached::Checked);
        }
        let report = file_bytes(&run.stream("stdout"))?;
        let events = report.split(|&byte| byte == b'\n').filter_map(|line| serde_json::from_slice(line).ok());
        let is_in_library = |event: serde_json::Value| {
            let spans = event["spans"].as_array().cloned().unwrap_or_default();
            let primary = spans.iter().find(|span| span["primary"] == true);
            let file = primary.and_then(|span| span["file"].as_str());
            event["severity"] == "error" && file.is_some_and(|file| Path::new(file).starts_with(&self.library))
        };
        Ok(if events.into_iter().any(is_in_library) { Reached::LibraryError } else { Reached::ProgramError })
    }

    /// The program's files, those of a seed written by the parent's `nya`: what is compared is their compilation.
    fn program_files(&self, program: &Program, place: &Path) -> Result<Vec<ProgramFile>, Failures> {
        match &program.source {
            Source::Files(files) => Ok(files.clone()),
            Source::Generated(generated) => self.generated_files(program, *generated, place),
        }
    }

    /// The files `nya develop corpus` writes from the seed, `broken` in each.
    fn generated_files(
        &self,
        program: &Program,
        generated: Generated,
        place: &Path,
    ) -> Result<Vec<ProgramFile>, Failures> {
        let Generated { seed, broken } = generated;
        let lines = generated_lines(seed).to_string();
        let words = ["develop", "corpus", "-lines", &lines, "-seed", &seed.to_string()].map(str::to_owned);
        let run =
            self.command_run(&Invocation { nya: &self.parent, files: &[], words: &words }, &place.join("generated"))?;
        if !run.status.success() {
            return Err(Failures::one(STEP, &program.name, "nya develop corpus failed"));
        }
        let mut files = files_read(&run.project().join("out/corpus"), Path::new(""))?;
        if broken {
            files_break(&mut files, seed);
        }
        Ok(files)
    }

    /// Runs the line with both compilers and notes each count of threads at which they differ. Gives the parent's run.
    fn command_compare(&self, unit: &ProgramUnit, line: &CommandLine) -> Result<Run, Failures> {
        let ProgramUnit { program, files, place } = *unit;
        let parent = |words: &[String], directory: &str| {
            self.command_run(&Invocation { nya: &self.parent, files, words }, &place.join(directory))
        };
        let words_on = |threads: usize| {
            let threads = ["-compiler_threads".to_owned(), threads.to_string()];
            [line.words.as_slice(), &threads].concat()
        };
        let expected = parent(&words_on(1), "parent")?;
        if let Some(failure) = run_failure(&expected, line)? {
            let message = format!("`nya {}`: {failure} on the parent", words_on(1).join(" "));
            self.difference_keep(program, message, &[&expected])?;
            return Ok(expected);
        }
        for &threads in line.threads {
            let actual = self.command_run(
                &Invocation { nya: &self.change, files, words: &words_on(threads) },
                &place.join("change"),
            )?;
            let Some(what) = runs_compare(&expected, &actual)? else { continue };
            let on_as_many = parent(&words_on(threads), "parent_again")?;
            let whose = match runs_compare(&expected, &on_as_many)? {
                Some(_) => ", and the parent differs from itself there too",
                None => "",
            };
            let shown = words_on(threads).join(" ");
            self.difference_keep(program, format!("`nya {shown}`: {what}{whose}"), &[&expected, &actual])?;
        }
        let outputs = outputs_list(&expected.project())?;
        let compared = |part: &'static str| outputs.iter().filter(move |path| path.starts_with(part));
        let mut tally = self.tally();
        // `symbols.index` and every other file of the cache are compared, but are no object.
        let is_object = |path: &&PathBuf| path.extension().is_some_and(|extension| extension == "o");
        tally.objects += compared(OBJECTS_PATH).filter(is_object).count() * line.threads.len();
        // Beside an executable stand the notices of what it links, `<name>.licenses.txt`.
        let is_executable = |path: &&PathBuf| path.extension().is_none_or(|extension| extension != "txt");
        tally.executables += compared(EXECUTABLES_PATH).filter(is_executable).count() * line.threads.len();
        drop(tally);
        Ok(expected)
    }

    /// Runs `nya` over fresh files in the worker's one project directory, since objects and messages hold its path, and
    /// then moves what it left to `directory`.
    fn command_run(&self, invocation: &Invocation, directory: &Path) -> Result<Run, Failures> {
        let Invocation { nya, files, words } = *invocation;
        let failure = |error| Failures::one(STEP, directory.display(), error);
        directory_empty(directory)?;
        let project = directory.with_file_name("project");
        directory_empty(&project)?;
        for file in files {
            let path = project.join(&file.path);
            fs::create_dir_all(path.parent().unwrap_or(&project)).map_err(failure)?;
            fs::write(&path, &file.bytes).map_err(failure)?;
        }
        let mut command = Command::new("timeout");
        command.args(["--kill-after", "10s", RUN_LIMIT]).arg(nya).args(words).current_dir(&project);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("NYA_") {
                command.env_remove(name);
            }
        }
        command.env("NYA_LIB", &self.library).env("NYA_ARCHIVES", &self.archives);
        command.stdin(Stdio::null());
        command.stdout(fs::File::create(directory.join("stdout")).map_err(failure)?);
        command.stderr(fs::File::create(directory.join("stderr")).map_err(failure)?);
        let status = command.status().map_err(failure)?;
        self.tally().runs += 1;
        traces_empty(&project, words).map_err(failure)?;
        let run = Run { status, directory: directory.to_owned() };
        fs::rename(&project, run.project()).map_err(failure)?;
        Ok(run)
    }

    /// Notes a difference and keeps its runs, those of the first few.
    fn difference_keep(&self, program: &Program, message: String, runs: &[&Run]) -> Result<(), Failures> {
        let mut tally = self.tally();
        let index = tally.differences.len();
        if index == DIFFERENCES_KEPT {
            tally.differences_more += 1;
            return Ok(());
        }
        let kept = self.scratch.join("differences").join(index.to_string());
        let message = format!("{message}, kept in {}", kept.display());
        tally.differences.push(Difference { program: program.name.clone(), message });
        drop(tally);
        for run in runs {
            run_keep(&run.directory, &kept.join(run.directory.file_name().unwrap_or_default()))?;
        }
        Ok(())
    }
}

/// Copies what a run left, `KEPT_FILE_BYTES` of each file.
fn run_keep(from: &Path, to: &Path) -> Result<(), Failures> {
    for file in files_under(from)? {
        let destination = to.join(&file);
        let copied = fs::create_dir_all(destination.parent().unwrap_or(to)).and_then(|()| {
            let mut source = fs::File::open(from.join(&file))?.take(KEPT_FILE_BYTES);
            std::io::copy(&mut source, &mut fs::File::create(&destination)?)
        });
        copied.map_err(|error| Failures::one(STEP, destination.display(), error))?;
    }
    Ok(())
}

/// Why a run says nothing of the compiler, whatever the other one gives: it took longer than `RUN_LIMIT`, a signal ended
/// it, or its command line is wrong, which exits as a refusal of a later phase does.
fn run_failure(run: &Run, line: &CommandLine) -> Result<Option<String>, Failures> {
    if let Some(signal) = run.status.signal() {
        return Ok(Some(format!("ended by signal {signal}")));
    }
    // `timeout`'s own codes, the second when it had to kill.
    if matches!(run.status.code(), Some(124 | 137)) {
        return Ok(Some(format!("took longer than {RUN_LIMIT}")));
    }
    if run.status.code() != Some(USAGE_CODE) || line.is_golden {
        return Ok(None);
    }
    let error = String::from_utf8_lossy(&file_bytes(&run.stream("stderr"))?).into_owned();
    Ok((!error.contains("not supported yet")).then(|| format!("a wrong command line, {}", error.trim_end())))
}

/// The first thing in which two runs differ, `None` when they are the same.
fn runs_compare(expected: &Run, actual: &Run) -> Result<Option<String>, Failures> {
    if expected.status != actual.status {
        return Ok(Some(format!("{} on the parent, {} now", expected.status, actual.status)));
    }
    for stream in ["stdout", "stderr"] {
        if let Some(difference) = lines_compare(&expected.stream(stream), &actual.stream(stream))? {
            return Ok(Some(format!("{stream} {difference}")));
        }
    }
    let [expected_files, actual_files] = [outputs_list(&expected.project())?, outputs_list(&actual.project())?];
    if let Some(path) = expected_files.difference(&actual_files).next() {
        return Ok(Some(format!("{} is not written now", path.display())));
    }
    if let Some(path) = actual_files.difference(&expected_files).next() {
        return Ok(Some(format!("{} is written only now", path.display())));
    }
    for path in &expected_files {
        let [before, after] = [file_bytes(&expected.project().join(path))?, file_bytes(&actual.project().join(path))?];
        if before != after {
            let offset = before.iter().zip(&after).take_while(|(left, right)| left == right).count();
            let sizes = format!("{} bytes on the parent, {} now", before.len(), after.len());
            return Ok(Some(format!("{} differs from byte {offset}, {sizes}", path.display())));
        }
    }
    Ok(None)
}

/// Empties the file that `-compiler_trace` names, which holds the times of the run: that it was written stays compared.
fn traces_empty(project: &Path, words: &[String]) -> std::io::Result<()> {
    let Some(index) = words.iter().position(|word| word == "-compiler_trace") else { return Ok(()) };
    let Some(path) = words.get(index + 1).map(|name| project.join(name)) else { return Ok(()) };
    if path.is_file() {
        fs::write(&path, b"")?;
    }
    Ok(())
}

/// The files of a run that are compared, by their path from the project.
fn outputs_list(project: &Path) -> Result<BTreeSet<PathBuf>, Failures> {
    let is_crash_report = |path: &PathBuf| path.parent().is_some_and(|parent| parent.ends_with("out/crash/compiler"));
    Ok(files_under(project)?.into_iter().filter(|path| !is_crash_report(path)).collect())
}

/// Compares two streams line by line, since a dump of `lib/` takes hundreds of megabytes.
fn lines_compare(expected: &Path, actual: &Path) -> Result<Option<String>, Failures> {
    let open = |path: &Path| {
        fs::File::open(path).map(BufReader::new).map_err(|error| Failures::one(STEP, path.display(), error))
    };
    let mut readers = [open(expected)?, open(actual)?];
    let mut lines = [Vec::new(), Vec::new()];
    for number in 1_usize.. {
        for (reader, line) in readers.iter_mut().zip(&mut lines) {
            line.clear();
            reader.read_until(b'\n', line).map_err(|error| Failures::one(STEP, expected.display(), error))?;
        }
        let [before, after] = &lines;
        if before.is_empty() && after.is_empty() {
            break;
        }
        if before == after {
            continue;
        }
        let [before, after] = [before, after].map(|line| line_normalize(line));
        if before != after {
            let [before, after] = [before, after].map(|line| line.escape_ascii().to_string());
            return Ok(Some(format!("line {number}: {}", quote_both(&before, &after))));
        }
    }
    Ok(None)
}

/// Both lines from a little before the first character in which they differ.
fn quote_both(before: &str, after: &str) -> String {
    let same = before.chars().zip(after.chars()).take_while(|(left, right)| left == right).count();
    let quote = |line: &str| {
        if line.is_empty() {
            return "nothing".to_owned();
        }
        let part: String = line
            .trim_end_matches("\\n")
            .chars()
            .skip(same.saturating_sub(QUOTE_LENGTH / 4))
            .take(QUOTE_LENGTH)
            .collect();
        format!("`{part}`")
    };
    format!("{} on the parent, {} now", quote(before), quote(after))
}

/// What stands before a value that differs between two runs of one compiler: the milliseconds of a summary, the count of
/// threads and the seed of a replay line, and the hash that names a crash report, which holds times.
const VOLATILE_PREFIXES: &[&str] = &["\"time_ms\":", "-compiler_threads ", "-compiler_seed ", "out/crash/compiler/"];

/// The line with each such value left out.
fn line_normalize(line: &[u8]) -> Vec<u8> {
    let mut kept = Vec::with_capacity(line.len());
    let mut rest = line;
    while let Some((&byte, after)) = rest.split_first() {
        let Some(prefix) = VOLATILE_PREFIXES.iter().find(|prefix| rest.starts_with(prefix.as_bytes())) else {
            kept.push(byte);
            rest = after;
            continue;
        };
        kept.extend_from_slice(prefix.as_bytes());
        rest = &rest[prefix.len()..];
        rest = &rest[rest.iter().take_while(|byte| byte.is_ascii_hexdigit()).count()..];
    }
    kept
}

// -------------------------------------------------------------------------------------------------------------- files

fn step_failure(error: String) -> Failures {
    Failures::one(STEP, "files", error)
}

/// The files under a directory, sorted, by their path from it.
fn files_under(directory: &Path) -> Result<Vec<PathBuf>, Failures> {
    let mut files = Vec::new();
    files_list(directory, &mut files).map_err(step_failure)?;
    files.sort();
    let relative = |file: PathBuf| file.strip_prefix(directory).map(Path::to_path_buf).unwrap_or(file.clone());
    Ok(files.into_iter().map(relative).collect())
}

/// The files under `directory/part`, by their path from `directory`.
fn files_read(directory: &Path, part: &Path) -> Result<Vec<ProgramFile>, Failures> {
    let read = |path: PathBuf| {
        let path = part.join(path);
        file_bytes(&directory.join(&path)).map(|bytes| ProgramFile { path, bytes })
    };
    files_under(&directory.join(part))?.into_iter().map(read).collect()
}

fn file_bytes(path: &Path) -> Result<Vec<u8>, Failures> {
    fs::read(path).map_err(|error| Failures::one(STEP, path.display(), error))
}

fn directory_empty(directory: &Path) -> Result<(), Failures> {
    directory_remove(directory).map_err(step_failure)?;
    fs::create_dir_all(directory).map_err(|error| Failures::one(STEP, directory.display(), error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::scratch::{Scratch, program_write};

    /// A stand-in for `nya`: `check` prints a diagnostic and a summary, a dump two events, and `build` writes an object.
    /// `THREADS` is the count of the run, and `MODE` its build mode.
    const NYA: &str = r#"#!/bin/sh
case "$*" in *"-compiler_threads 8"*) THREADS=8 ;; *) THREADS=1 ;; esac
case "$*" in *" release "*|*" release") MODE=release ;; *) MODE=debug ;; esac
case "$*" in
    *-compiler_dump*)
        echo '{"event":"dump","item":"first"}'
        echo '{"event":"dump","item":"second"}'
        ;;
    build*)
        mkdir -p out/cache out/bin
        printf 'object %s' "$MODE" > out/cache/main.o
        echo linked > out/bin/main
        ;;
    *) echo '{"event":"diagnostic","message":"no type named `Point`"}' ;;
esac
echo "{\"event\":\"summary\",\"time_ms\":$$}"
"#;

    /// What a failing stand-in ends with, and what the failure of the run says of it.
    struct Alike<'text> {
        name: &'text str,
        end: &'text str,
        said: &'text str,
    }

    /// The two files of a diagnostic's spans, the primary one first.
    struct Spans {
        primary: &'static str,
        other: &'static str,
    }

    /// The name that a planted change links the executable under.
    struct Executable {
        name: &'static str,
        linked: &'static str,
    }

    /// What a comparison of the two scripts finds over one program, in a directory of the test's own.
    fn scripts_compare(scratch: &Scratch, parent: &str, change: &str) -> Tally {
        lines_compare_by_scripts(scratch, Scripts { parent, change }, program_lines(MAIN_PATH, &QUICK.examples))
    }

    /// The stand-ins of the parent and of the change.
    #[derive(Clone, Copy)]
    struct Scripts<'a> {
        parent: &'a str,
        change: &'a str,
    }

    /// The same, over the command lines given.
    fn lines_compare_by_scripts(scratch: &Scratch, scripts: Scripts, lines: Vec<CommandLine>) -> Tally {
        let Scripts { parent, change } = scripts;
        let place = |name: &str| scratch.path().join(name);
        program_write(&place("parent-nya"), parent);
        program_write(&place("change-nya"), change);
        let comparison = Comparison {
            parent: fs::canonicalize(place("parent-nya")).expect("the script stands"),
            change: fs::canonicalize(place("change-nya")).expect("the script stands"),
            library: "/toolchain".into(),
            archives: place("archives"),
            scratch: place("runs"),
            tally: Mutex::default(),
        };
        let program = Program {
            name: "planted".to_owned(),
            source: Source::Files(vec![ProgramFile { path: MAIN_PATH.into(), bytes: b"scope main;\n".to_vec() }]),
            lines,
        };
        let compared = comparison.programs_compare(&[program], 1);
        compared.unwrap_or_else(|failures| panic!("the runs end: {:?}", failures.lines));
        comparison.tally.into_inner().expect("no thread panicked")
    }

    /// The stand-in with `planted` in place of `original`.
    fn planted(original: &str, planted: &str) -> String {
        assert!(NYA.contains(original), "`{original}` stands in the script");
        NYA.replacen(original, planted, 1)
    }

    /// What a run of the stand-in and a copy of it with `change` in place of `original` differ in.
    fn differences(name: &str, original: &str, change: &str) -> Vec<String> {
        let scratch = Scratch::new(name);
        let tally = scripts_compare(&scratch, NYA, &planted(original, change));
        assert_eq!(tally.differences_more, 0);
        let kept = scratch.path().join("runs/differences/0/change/stdout").exists();
        assert_eq!(kept, !tally.differences.is_empty(), "the runs of a difference are kept");
        tally.differences.into_iter().map(|difference| difference.message).collect()
    }

    #[test]
    fn equal_compilers_differ_in_nothing() {
        // The stand-in's milliseconds differ in every run.
        let scratch = Scratch::new("same-equal");
        let tally = scripts_compare(&scratch, NYA, NYA);
        // A dump of the stand-in builds nothing.
        let builds = MODES.len() * THREADS.len();
        assert_eq!(tally.objects, builds);
        assert_eq!(tally.executables, builds);
        assert!(tally_failures(tally).lines.is_empty());
    }

    /// Two compilers that fail alike, or give nothing to compare, are not the same: nothing was learned of them.
    #[test]
    fn compilers_that_fail_alike_fail_the_run() {
        let summary = "echo \"{\\\"event";
        let limited = crate::process::core_limit_words().join(" ");
        let segfault = format!("exec {limited} sh -c 'kill -SEGV $$'");
        let ends = [
            Alike { name: "limit", end: "exit 124", said: "took longer than 600s on the parent" },
            Alike { name: "killed", end: "exit 137", said: "took longer than 600s on the parent" },
            Alike { name: "signal", end: &segfault, said: "ended by signal 11 on the parent" },
            Alike {
                name: "usage",
                end: "echo 'nya: no flag `x`' >&2; exit 2",
                said: "a wrong command line, nya: no flag `x` on the parent",
            },
        ];
        for Alike { name, end, said } in ends {
            let scratch = Scratch::new(&format!("same-alike-{name}"));
            let script = planted(summary, &format!("{end}\n{summary}"));
            let failures = tally_failures(scripts_compare(&scratch, &script, &script)).lines;
            assert!(failures.iter().any(|line| line.contains(said)), "{name}: {failures:?}");
            assert!(failures.iter().any(|line| line.contains("no object was compared")), "{name}: {failures:?}");
        }
        // A refusal is an answer, of which no object comes.
        let scratch = Scratch::new("same-alike-refused");
        let script = planted(summary, &format!("echo 'nya check: not supported yet: P6' >&2; exit 2\n{summary}"));
        let tally = scripts_compare(&scratch, &script, &script);
        assert_eq!(tally.stopped, 1);
        assert!(tally.differences.is_empty());
        assert_eq!(tally_failures(tally).lines, ["ci: FAIL same programs no program built, so no object was compared"]);
    }

    /// An error in `lib/` leaves the stages up to `check` to compare, one that only shows a place there every dump.
    #[test]
    fn an_error_in_the_library_stops_a_program_behind_its_check() {
        let diagnostic = r#"echo '{"event":"diagnostic","message":"no type named `Point`"}'"#;
        let mut runs = Vec::new();
        let orders = [
            Spans { primary: "/toolchain/std/io.nl", other: "/a/main.nl" },
            Spans { primary: "/a/main.nl", other: "/toolchain/std/io.nl" },
        ];
        for Spans { primary, other } in orders {
            let spans = format!(r#"[{{"file":"{other}","primary":false}},{{"file":"{primary}","primary":true}}]"#);
            let error = format!(r#"echo '{{"event":"diagnostic","severity":"error","spans":{spans}}}'; exit 1"#);
            let script = planted(diagnostic, &error);
            let scratch = Scratch::new(&format!("same-stopped-{}", runs.len()));
            let tally = scripts_compare(&scratch, &script, &script);
            assert_eq!(tally.stopped_by_library, 1 - runs.len());
            runs.push(tally.runs);
        }
        let dumps_past_check = CHECK_DUMPS.iter().skip_while(|stage| **stage != LIBRARY_ERROR_DUMP).count() - 1;
        assert_eq!(runs[1] - runs[0], 2 * dumps_past_check);
    }

    #[test]
    fn a_planted_name_or_byte_of_the_executable_is_found() {
        let plants = [
            Executable { name: "name", linked: "out/bin/main.lost" },
            Executable { name: "bytes", linked: "out/bin/main; echo more >> out/bin/main" },
        ];
        for Executable { name, linked } in plants {
            let found = differences(&format!("same-executable-{name}"), "out/bin/main\n", &format!("{linked}\n"));
            assert_eq!(found.len(), MODES.len() * THREADS.len(), "{found:?}");
            assert!(found.iter().all(|line| line.contains("out/bin/main")), "{found:?}");
        }
    }

    #[test]
    fn a_planted_message_order_object_and_exit_code_are_each_found() {
        // One word of a diagnostic, on eight threads alone.
        let message = differences(
            "same-message",
            r#"*) echo '{"event":"diagnostic","message":"no type named `Point`"}' ;;"#,
            r#"*) if [ $THREADS = 8 ]; then echo '{"event":"diagnostic","message":"no type called `Point`"}';
               else echo '{"event":"diagnostic","message":"no type named `Point`"}'; fi ;;"#,
        );
        assert_eq!(message.len(), FORMATS.len(), "once in each format: {message:?}");
        assert!(message.iter().all(|line| line.contains("-compiler_threads 8`: stdout line 1:")), "{message:?}");

        // Two events of a dump in the other order.
        let order = differences(
            "same-order",
            "        echo '{\"event\":\"dump\",\"item\":\"first\"}'\n        echo '{\"event\":\"dump\",\"item\":\"second\"}'\n",
            "        echo '{\"event\":\"dump\",\"item\":\"second\"}'\n        echo '{\"event\":\"dump\",\"item\":\"first\"}'\n",
        );
        assert_eq!(order.len(), CHECK_DUMPS.len() + BUILD_DUMPS.len(), "once for each stage: {order:?}");

        // A byte of the release build's object, with equal output.
        let object = differences(
            "same-object",
            r#"printf 'object %s' "$MODE""#,
            r#"printf 'object %s' "$(echo $MODE | tr s z)""#,
        );
        assert_eq!(object.len(), THREADS.len(), "{object:?}");
        assert!(object.iter().all(|line| line.contains("release") && line.contains("main.o differs from byte")));

        let exit = differences("same-exit", "echo \"{\\\"event", "test $THREADS = 1 || exit 4; echo \"{\\\"event");
        assert!(exit.iter().all(|line| line.contains("exit status: 0 on the parent, exit status: 4 now")), "{exit:?}");
        assert!(!exit.is_empty());
    }

    /// A line on the error stream, a file only the change writes and a source it rewrites in place, each of the build.
    #[test]
    fn a_planted_error_stream_extra_file_and_rewritten_source_are_each_found() {
        let builds = MODES.len() * THREADS.len();
        let linked = "echo linked > out/bin/main\n";
        let stream = differences("same-stderr", linked, "echo linked > out/bin/main; echo noted >&2\n");
        assert_eq!(stream.len(), builds, "{stream:?}");
        assert!(stream.iter().all(|line| line.contains("stderr line 1:")), "{stream:?}");

        let extra = differences("same-extra", linked, "echo linked > out/bin/main; echo more > out/extra\n");
        assert_eq!(extra.len(), builds, "{extra:?}");
        assert!(extra.iter().all(|line| line.contains("out/extra is written only now")), "{extra:?}");

        let rewritten = differences("same-rewritten", linked, "echo linked > out/bin/main; echo more >> main.nl\n");
        assert_eq!(rewritten.len(), builds, "{rewritten:?}");
        assert!(rewritten.iter().all(|line| line.contains("main.nl differs from byte")), "{rewritten:?}");
    }

    /// A cache file that is no object, `symbols.index`, is no object compared: a run that built none fails.
    #[test]
    fn a_run_that_wrote_no_object_fails_whatever_else_the_cache_holds() {
        let scratch = Scratch::new("same-no-object");
        let script = planted("> out/cache/main.o", "> out/cache/symbols.index");
        let tally = scripts_compare(&scratch, &script, &script);
        assert_eq!(tally.objects, 0);
        assert!(tally.differences.is_empty());
        let failures = tally_failures(tally).lines;
        assert!(failures.iter().any(|line| line.contains("no object was compared")), "{failures:?}");
    }

    /// A stand-in that writes the trace `-compiler_trace` names, whose content is the process number, as a time is.
    const TRACING: &str =
        "#!/bin/sh\nmkdir -p out\necho \"{\\\"time\\\":$$}\" > out/trace.json\necho '{\"event\":\"summary\"}'\n";

    /// One that gives the same output and writes none.
    const UNTRACED: &str = "#!/bin/sh\necho '{\"event\":\"summary\"}'\n";

    fn trace_lines() -> Vec<CommandLine> {
        let words = ["check", MAIN_PATH, "-compiler_trace", "out/trace.json"];
        vec![CommandLine::new(&words, THREADS, Reached::LibraryError)]
    }

    #[test]
    fn two_traces_with_different_times_are_no_difference() {
        let scratch = Scratch::new("same-trace-times");
        let tally = lines_compare_by_scripts(&scratch, Scripts { parent: TRACING, change: TRACING }, trace_lines());
        let found: Vec<&str> = tally.differences.iter().map(|difference| difference.message.as_str()).collect();
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_trace_that_only_the_parent_writes_is_a_difference() {
        let scratch = Scratch::new("same-trace-skipped");
        let tally = lines_compare_by_scripts(&scratch, Scripts { parent: TRACING, change: UNTRACED }, trace_lines());
        let found: Vec<&str> = tally.differences.iter().map(|difference| difference.message.as_str()).collect();
        assert_eq!(found.len(), THREADS.len(), "{found:?}");
        assert!(found.iter().all(|line| line.contains("out/trace.json is not written now")), "{found:?}");
    }

    #[test]
    fn the_file_of_a_trace_is_emptied_and_stays_written() {
        let scratch = Scratch::new("same-trace");
        fs::create_dir_all(scratch.path().join("out")).expect("the directory is made");
        fs::write(scratch.path().join("out/trace.json"), "{\"time\":1}").expect("the trace is written");
        let words = ["check", "main.nl", "-compiler_trace", "out/trace.json"].map(str::to_owned);
        traces_empty(scratch.path(), &words).expect("the trace is emptied");
        assert_eq!(fs::read(scratch.path().join("out/trace.json")).expect("it stays"), b"");
        traces_empty(scratch.path(), &words[..2]).expect("a line without a trace leaves the files");
    }

    #[test]
    fn what_differs_between_two_runs_of_one_compiler_is_no_difference() {
        let same = |first: &str, second: &str| line_normalize(first.as_bytes()) == line_normalize(second.as_bytes());
        assert!(same(
            "replay: nya check a.nl -compiler_threads 1 -compiler_seed 155 in out/crash/compiler/1e35.json\n",
            "replay: nya check a.nl -compiler_threads 32 -compiler_seed 9 in out/crash/compiler/ab07.json\n",
        ));
        assert!(same(r#"{"errors":1,"time_ms":26}"#, r#"{"errors":1,"time_ms":7}"#));
        assert!(!same(r#"{"errors":1,"time_ms":26}"#, r#"{"errors":2,"time_ms":26}"#));
        assert_ne!(line_normalize(b"\xff\n"), line_normalize(b"\xfe\n"), "bytes that are no UTF-8 differ");
    }

    #[test]
    fn golden_cases_give_their_files_and_their_command() {
        let document = "prose\n<!-- case: s01_one | requires: R-001 | phase: P0 | kind: command -->\n\
                        ```nya path=main.nl\nscope main;\n```\n```c path=a.c\nint a;\n```\n\
                        ```nya path=b.nl remote=host/a@1\nscope b;\n```\n\
                        ```expected\ncommand: nya query symbols 'Point.*' \"a b\"\nexit: 0\n```\n\
                        <!-- case: s02_two | requires: R-001 | phase: P0 | kind: run -->\n\
                        ```nya path=src/main.nl\nscope main;\n```\n```expected\nexit: 0\n```\n";
        let cases = golden_cases_parse(document);
        assert_eq!(cases.iter().map(|case| case.id.as_str()).collect::<Vec<_>>(), ["s01_one", "s02_two"]);
        let paths: Vec<_> = cases[0].files.iter().map(|file| file.path.to_string_lossy().into_owned()).collect();
        assert_eq!(paths, ["main.nl", "a.c"]);
        assert_eq!(cases[0].files[0].bytes, b"scope main;\n");
        assert_eq!(cases[0].command, ["query", "symbols", "Point.*", "a b"]);
        assert!(cases[1].command.is_empty());
    }

    #[test]
    fn every_file_is_broken_in_one_line() {
        let text = "scope unit;\nconst a: u64 = 1;\nconst b := 2;\n";
        let file = |index: usize| ProgramFile { path: format!("{index}.nl").into(), bytes: text.as_bytes().to_vec() };
        let mut files: Vec<ProgramFile> = (0..6).map(file).collect();
        files_break(&mut files, 5);
        for file in &files {
            let broken = String::from_utf8_lossy(&file.bytes);
            let changed = broken.lines().zip(text.lines()).filter(|(after, before)| after != before).count();
            assert_eq!(changed, 1, "{broken}");
        }
    }
}
