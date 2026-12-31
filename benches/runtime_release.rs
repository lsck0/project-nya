//! `benches/runtime_release`, R-069: each program of `benches/runtime_release/` beside the same program in C, line for
//! line, both built with one LLVM for one CPU and held to one output. It reports what each executes from `main` on,
//! counted by callgrind, so the load of the machine changes no number: instructions, conditional and indirect
//! branches, loads and stores, then each program's text and read-only data and the time its compile took.
//!
//! C has three columns: `plain` as written, `checked`, the same source with clang's traps for integer overflow and
//! division by zero, the checks nya's operators make, each the `llvm.*.with.overflow` call and branch that
//! `__builtin_add_overflow` compiles to, and `framed`, `checked` with frame pointers, which every nya function keeps,
//! so `framed` over `checked` is what frame pointers cost and nya over `framed` compares like with like. nya has
//! `unchecked` beside it, its LLVM IR without the branches of its overflow and division checks, which no build gives:
//! against `plain` it tells what nya's code costs, and against `nya` what those checks do. A bounds check, a branch of
//! `language/core`'s own, stays. `debug` compares nya's `-O0` build with clang's `-O0`, and `release` its `release`
//! build with clang's `-O2`. The `unchecked` column has clang run the passes over the LLVM IR nya's build of the level
//! hands to them. Under each table stand the checks each program holds, by kind.
//!
//! Arguments name the pairs to run, every ready one without any. The executables stay under `target/runtime_release/`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, modules_generate};
use fuzz::differential::{clang_version_check, modules_lower};
use harness::jobs::{SimulatedExecutor, ThreadExecutor, map};
use harness::sim::{Platform, ProcessCommand};

const PROGRAMS_DIRECTORY: &str = "benches/runtime_release";
const OUTPUT_DIRECTORY: &str = "target/runtime_release";
const THREADS: usize = 16;

/// A program and its C twin, `main.nl` and `main.c` of the directory `name`, with the C files beside `main.c`.
struct Pair {
    name: &'static str,
    /// What the language still lacks for the program, `None` once it runs.
    waits_for: Option<&'static str>,
}

const fn ready(name: &'static str) -> Pair {
    Pair { name, waits_for: None }
}

const fn waiting(name: &'static str, waits_for: &'static str) -> Pair {
    Pair { name, waits_for: Some(waits_for) }
}

const PAIRS: &[Pair] = &[
    ready("ackermann"),
    ready("bits"),
    ready("bodies"),
    ready("collatz"),
    ready("divisors"),
    ready("fibonacci"),
    ready("files"),
    ready("hash"),
    ready("machine"),
    ready("mandelbrot"),
    ready("matrix"),
    waiting("planets", "the shapes and errors std/convert names, P5"),
    ready("primes"),
    waiting("product", "the shapes and errors std/convert names, P5"),
    ready("queens"),
    ready("scan"),
    ready("sieve"),
    ready("sort"),
    waiting("spectral", "the shapes and errors std/convert names, P5"),
    ready("sum"),
    ready("table"),
    ready("tree"),
];

/// Clang for the CPU and the relocation model nya's code generation uses.
const CLANG_FLAGS: &[&str] = &["-std=c23", "-Wall", "-Werror", "-march=x86-64", "-fPIC"];
/// The variable that names what the devenv's compiler wrapper hardens; every tool runs with it empty.
const HARDENING_VARIABLE: &str = "NIX_HARDENING_ENABLE";
/// The frame pointers every nya function keeps, a leaf's too.
const FRAMED_FLAGS: &[&str] = &["-fno-omit-frame-pointer", "-mno-omit-leaf-frame-pointer"];
/// The checks nya's integer operators make, each a trap, and `CHECKS`, for which `slice.h` checks each index.
const CHECKED_FLAGS: &[&str] = &[
    "-DCHECKS",
    "-fsanitize=signed-integer-overflow,unsigned-integer-overflow,integer-divide-by-zero",
    "-fsanitize-trap=all",
];

/// The ways a pair is built, in the order of the table's columns.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Nya,
    Unchecked,
    Plain,
    Checked,
    Framed,
}

const COLUMNS: [Column; 5] = [Column::Nya, Column::Unchecked, Column::Plain, Column::Checked, Column::Framed];

impl Column {
    fn name(self) -> &'static str {
        match self {
            Column::Nya => "nya",
            Column::Unchecked => "unchecked",
            Column::Plain => "plain",
            Column::Checked => "checked",
            Column::Framed => "framed",
        }
    }
}

/// The kinds of the traps the ready programs hold, R-121, and how many checks of each.
const CHECK_KINDS: [&str; 6] = ["overflow", "bounds", "division", "limit", "tag", "unreachable"];
type Checks = [usize; CHECK_KINDS.len()];
const LEVELS: [&str; 2] = ["debug", "release"];

/// What one executable costs.
#[derive(Clone, Copy, Default)]
struct Cost {
    instructions: u64,
    branches: u64,
    memory: u64,
    text_bytes: u64,
    compile_ns: u64,
    checks: Checks,
}

/// One executable of a pair, its level by index.
struct Build {
    pair: &'static str,
    level: usize,
    column: Column,
}

/// What a tool wrote.
struct ToolOutput {
    stdout: String,
    stderr: String,
}

fn tool_run(platform: &Platform, program: &str, arguments: Vec<String>) -> Result<ToolOutput, String> {
    let environment = vec![(HARDENING_VARIABLE.to_owned(), String::new())];
    let command = ProcessCommand { program: PathBuf::from(program), arguments, directory: None, environment };
    let ran = platform.processes.run(&command).map_err(|error| format!("{program} did not run: {error}"))?;
    let stdout = String::from_utf8_lossy(&ran.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&ran.stderr).into_owned();
    if ran.code != Some(0) {
        return Err(format!("{program} {} exited {:?}: {stderr}", command.arguments.join(" "), ran.code));
    }
    Ok(ToolOutput { stdout, stderr })
}

fn clang_object(platform: &Platform, flags: &[&str], source: &Path, object: &Path) -> Result<(), String> {
    let mut words: Vec<String> = flags.iter().map(|flag| (*flag).to_owned()).collect();
    words.extend(["-c".to_owned(), source.display().to_string(), "-o".to_owned(), object.display().to_string()]);
    tool_run(platform, fuzz::differential::CLANG, words).map(|_| ())
}

/// A module's LLVM IR with the branch of every check going on instead: its first target is the block that traps, as
/// `Traps::trap_write` writes them.
fn checks_remove(text: &str) -> String {
    let mut unchecked = String::with_capacity(text.len());
    // A block's name is its function's own.
    for function in text.split_inclusive("\n}\n") {
        let trap_blocks = trap_blocks(function);
        for line in function.lines() {
            match branch_targets(line) {
                Some([failed, proceed]) if trap_blocks.contains(failed) => {
                    unchecked.push_str(&format!("  br label %{proceed}"));
                }
                _ => unchecked.push_str(line),
            }
            unchecked.push('\n');
        }
    }
    unchecked
}

/// The names of a function's blocks that are a trap, `llvm.trap` or the assembly that writes the trap's record.
fn trap_blocks(function: &str) -> BTreeSet<&str> {
    let mut blocks = BTreeSet::new();
    let mut block = "";
    for line in function.lines() {
        if line.starts_with("block") {
            block = line.split(':').next().unwrap_or_default();
        }
        if line.contains("call void @llvm.trap()") || line.contains("call void asm sideeffect \"771:") {
            blocks.insert(block);
        }
    }
    blocks
}

/// The two blocks a conditional branch names, `None` for any other line.
fn branch_targets(line: &str) -> Option<[&str; 2]> {
    let branch = line.trim_start().strip_prefix("br i1 ")?;
    let (_, targets) = branch.split_once(", label %")?;
    let (taken, other) = targets.split_once(", label %")?;
    Some([taken, other])
}

/// The objects of a program and the checks its nya modules hold, none for C.
struct Objects {
    paths: Vec<PathBuf>,
    checks: Checks,
}

/// Writes the objects of the nya program under `directory`.
fn nya_objects(platform: &Platform, build: &Build, directory: &Path) -> Result<Objects, String> {
    let source = Path::new(PROGRAMS_DIRECTORY).join(build.pair).join("main.nl");
    let executor = SimulatedExecutor::new(platform.seed);
    let modules = modules_lower(platform, &executor, &source)?;
    let is_release = LEVELS[build.level] == "release";
    let level = if is_release { CodegenOptions::release() } else { CodegenOptions::host() };
    let options = CodegenOptions { passes: true, verify: false, ..level };
    let mut objects = Objects { paths: Vec::new(), checks: Checks::default() };
    for generated in modules_generate(&executor, modules, &options) {
        let generated = generated.map_err(|error| error.to_string())?;
        let object = directory.join(format!("{}.o", generated.name));
        let write = |path: &Path, bytes: &[u8]| {
            platform.files.write(path, bytes).map_err(|error| format!("{} does not write: {error}", path.display()))
        };
        let text = generated.passes.map(|passes| passes.before).unwrap_or_default();
        for (count, kind) in objects.checks.iter_mut().zip(CHECK_KINDS) {
            *count += text.matches(&format!("trap: {kind} at ")).count();
        }
        if build.column == Column::Unchecked {
            let module = object.with_extension("ll");
            write(&module, checks_remove(&text).as_bytes())?;
            let optimize = if is_release { "-O2" } else { "-O0" };
            clang_object(platform, &[optimize, "-march=x86-64", "-fPIC", "-Wno-override-module"], &module, &object)?;
        } else {
            write(&object, &generated.bytes)?;
        }
        objects.paths.push(object);
    }
    Ok(objects)
}

/// Writes the objects of the C program under `directory`.
fn c_objects(platform: &Platform, build: &Build, directory: &Path) -> Result<Objects, String> {
    let sources = Path::new(PROGRAMS_DIRECTORY).join(build.pair);
    let mut flags = CLANG_FLAGS.to_vec();
    flags.push(if LEVELS[build.level] == "release" { "-O2" } else { "-O0" });
    flags.extend(if build.column == Column::Framed { FRAMED_FLAGS } else { &["-fomit-frame-pointer"] });
    if build.column != Column::Plain {
        flags.extend(CHECKED_FLAGS);
    }
    let files = platform.files.read_dir(&sources).map_err(|error| format!("{}: {error}", sources.display()))?;
    let mut paths = Vec::new();
    for source in files.iter().filter(|path| path.extension().is_some_and(|extension| extension == "c")) {
        let name = source.file_stem().unwrap_or_default().to_string_lossy();
        let object = directory.join(format!("{name}.o"));
        // The directory exists once a file is written into it.
        platform.files.write(&object, b"").map_err(|error| format!("{} does not write: {error}", object.display()))?;
        clang_object(platform, &flags, source, &object)?;
        paths.push(object);
    }
    Ok(Objects { paths, checks: Checks::default() })
}

/// The counts of callgrind's `Collected` line, in the order of its events.
fn events(stderr: &str) -> Option<Vec<u64>> {
    let (_, counts) = stderr.lines().find_map(|line| line.split_once("Collected :"))?;
    counts.split_whitespace().map(|word| word.parse().ok()).collect()
}

/// What an executable printed and what it cost.
struct Measured {
    printed: String,
    cost: Cost,
}

/// Builds an executable and runs it under callgrind.
fn build_measure(platform: &Platform, build: &Build) -> Result<Measured, String> {
    let directory = Path::new(OUTPUT_DIRECTORY).join(build.pair).join(LEVELS[build.level]).join(build.column.name());
    let start_ns = platform.clock.now_ns();
    let objects = match build.column {
        Column::Nya | Column::Unchecked => nya_objects(platform, build, &directory)?,
        Column::Plain | Column::Checked | Column::Framed => c_objects(platform, build, &directory)?,
    };
    let compile_ns = platform.clock.now_ns() - start_ns;
    let executable = directory.join(build.pair).display().to_string();
    let mut words: Vec<String> = objects.paths.iter().map(|object| object.display().to_string()).collect();
    words.extend(["-o".to_owned(), executable.clone()]);
    tool_run(platform, fuzz::differential::CLANG, words)?;

    let sizes = tool_run(platform, "llvm-size", vec!["--format=berkeley".to_owned(), executable.clone()])?.stdout;
    let text = sizes.lines().nth(1).and_then(|line| line.split_whitespace().next()).and_then(|word| word.parse().ok());
    // The loads and stores are the data accesses of the cache simulation, the branches those of the predictor's.
    let mut words: Vec<String> = ["--tool=callgrind", "--toggle-collect=main", "--cache-sim=yes", "--branch-sim=yes"]
        .map(str::to_owned)
        .to_vec();
    words.extend(["--callgrind-out-file=/dev/null".to_owned(), executable]);
    let ran = tool_run(platform, "valgrind", words)?;
    let counts = events(&ran.stderr).ok_or_else(|| format!("callgrind printed no counts: {}", ran.stderr))?;
    let &[instructions, reads, writes, _, _, _, _, _, _, conditional, _, indirect, _] = counts.as_slice() else {
        return Err(format!("callgrind counted {} events, not 13", counts.len()));
    };
    let cost = Cost {
        instructions,
        branches: conditional + indirect,
        memory: reads + writes,
        text_bytes: text.ok_or_else(|| format!("llvm-size printed no size: {sizes}"))?,
        compile_ns,
        checks: objects.checks,
    };
    Ok(Measured { printed: ran.stdout, cost })
}

/// The costs of one program at one level, by column.
struct Row {
    name: &'static str,
    costs: [Cost; COLUMNS.len()],
}

impl Row {
    fn cost(&self, column: Column) -> &Cost {
        &self.costs[column as usize]
    }
}

fn ratio(nya: u64, c: u64) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "counts lie far below 2^52")]
    let ratio = nya as f64 / c.max(1) as f64;
    ratio
}

/// A ratio of the table: the count of one column over that of another.
struct Ratio {
    over: Column,
    under: Column,
}

const RATIOS: [Ratio; 5] = [
    Ratio { over: Column::Nya, under: Column::Plain },
    Ratio { over: Column::Nya, under: Column::Checked },
    Ratio { over: Column::Nya, under: Column::Framed },
    Ratio { over: Column::Unchecked, under: Column::Plain },
    Ratio { over: Column::Framed, under: Column::Checked },
];
const EVENTS: [fn(&Cost) -> u64; 3] = [|cost| cost.instructions, |cost| cost.branches, |cost| cost.memory];

/// The table of a level: each column's instructions; for instructions, branches, and loads and stores the ratios
/// `RATIOS` names; then the sizes and the compile times.
fn table(level: &str, rows: &[Row]) -> String {
    let mut text = format!("\n{level:<11}");
    for column in COLUMNS {
        text.push_str(&format!("{:>11}", column.name()));
    }
    text.push_str(&" | nya/plain /checked /framed unchecked/plain framed/checked".repeat(EVENTS.len()));
    text.push_str(" |    nya  plain checked |  nya plain\n");
    let mut logarithms = [[0.0; RATIOS.len()]; EVENTS.len()];
    let ratios_text = |text: &mut String, ratios: [f64; RATIOS.len()]| {
        let [plain, checked, framed, unchecked, frames] = ratios;
        text.push_str(&format!(" | {plain:>9.2} {checked:>8.2} {framed:>7.2} {unchecked:>15.2} {frames:>14.2}"));
    };
    for row in rows {
        text.push_str(&format!("{:<11}", row.name));
        for cost in &row.costs {
            text.push_str(&format!("{:>11}", cost.instructions));
        }
        for (event, sums) in EVENTS.iter().zip(&mut logarithms) {
            let ratios = RATIOS.map(|Ratio { over, under }| ratio(event(row.cost(over)), event(row.cost(under))));
            for (sum, ratio) in sums.iter_mut().zip(ratios) {
                *sum += ratio.ln();
            }
            ratios_text(&mut text, ratios);
        }
        let [nya, plain, checked] = [Column::Nya, Column::Plain, Column::Checked].map(|column| row.cost(column));
        text.push_str(&format!(" | {:>6} {:>6} {:>7}", nya.text_bytes, plain.text_bytes, checked.text_bytes));
        text.push_str(&format!(" | {:>4} {:>5}\n", nya.compile_ns / 1_000_000, plain.compile_ns / 1_000_000));
    }
    text.push_str(&format!("{:<11}{:>55}", "geomean", ""));
    #[expect(clippy::cast_precision_loss, reason = "a handful of pairs")]
    let count = rows.len().max(1) as f64;
    for sums in logarithms {
        ratios_text(&mut text, sums.map(|sum| (sum / count).exp()));
    }
    text.push('\n');
    text
}

/// The checks each nya program holds, as its modules' trap lines name them.
fn checks_text(rows: &[Row]) -> String {
    let mut text = String::from("\nchecks in the nya build\n");
    for row in rows {
        let held: Vec<String> = CHECK_KINDS
            .iter()
            .zip(row.cost(Column::Nya).checks)
            .filter(|(_, count)| *count > 0)
            .map(|(kind, count)| format!("{count} {kind}"))
            .collect();
        text.push_str(&format!("{:<11}{}\n", row.name, held.join(", ")));
    }
    text
}

fn pairs_run(platform: &Platform, names: &[String]) -> Result<String, String> {
    clang_version_check(platform)?;
    if let Some(name) = names.iter().find(|name| !PAIRS.iter().any(|pair| pair.name == name.as_str())) {
        return Err(format!("{name} is no pair of {PROGRAMS_DIRECTORY}"));
    }
    let chosen: Vec<&Pair> =
        PAIRS.iter().filter(|pair| names.is_empty() || names.iter().any(|n| n == pair.name)).collect();
    let (ready, waiting): (Vec<&Pair>, Vec<&Pair>) = chosen.into_iter().partition(|pair| pair.waits_for.is_none());
    let mut builds = Vec::new();
    for pair in &ready {
        for level in 0..LEVELS.len() {
            builds.extend(COLUMNS.map(|column| Build { pair: pair.name, level, column }));
        }
    }
    let work = Arc::new(|build: Build| {
        build_measure(&Platform::real(), &build).map_err(|error| format!("{}: {error}", build.pair))
    });
    let mut measured = Vec::new();
    for result in map(&ThreadExecutor::new(THREADS), builds, work) {
        measured.push(result.map_err(|record| record.message)??);
    }
    let mut rows: [Vec<Row>; LEVELS.len()] = Default::default();
    let (runs_by_pair, _) = measured.as_chunks::<{ LEVELS.len() * COLUMNS.len() }>();
    for (pair, runs) in ready.iter().zip(runs_by_pair) {
        let printed = &runs[0].printed;
        if let Some(other) = runs.iter().find(|run| run.printed != *printed) {
            return Err(format!("{}: one build prints {printed:?}, another {:?}", pair.name, other.printed));
        }
        let (runs_by_level, _) = runs.as_chunks::<{ COLUMNS.len() }>();
        for (level_rows, level_runs) in rows.iter_mut().zip(runs_by_level) {
            let costs = level_runs.each_ref().map(|run| run.cost);
            level_rows.push(Row { name: pair.name, costs });
        }
    }
    let mut text = format!("{:<66}", "instructions");
    for event in ["instructions", "branches", "loads and stores"] {
        text.push_str(&format!(" | {event:<57}"));
    }
    text.push_str(" | text bytes            | compile ms\n");
    for (level, rows) in LEVELS.iter().zip(&rows) {
        text.push_str(&table(level, rows));
    }
    text.push_str(&checks_text(&rows[0]));
    for pair in waiting {
        text.push_str(&format!("waits {} for {}\n", pair.name, pair.waits_for.unwrap_or_default()));
    }
    Ok(text)
}

fn main() {
    let platform = Platform::real();
    let arguments = platform.environment.arguments().unwrap_or_default();
    let names: Vec<String> = arguments.into_iter().filter(|argument| !argument.starts_with('-')).collect();
    match pairs_run(&platform, &names) {
        Ok(text) => platform.console.output_write(text.as_bytes()),
        Err(error) => panic!("{error}"),
    }
}
