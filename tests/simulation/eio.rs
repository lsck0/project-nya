//! Failing reads, R-380: the simulated file system fails 30% of the reads a run makes with `EIO`, and a further 10%
//! read short, over 200 seeds; a file that exists and does not read is one diagnostic naming its path and the OS error,
//! however often it is imported; a failed import binds its names to `Error`, so nothing cascades, and the run never
//! crashes. Beside it, `nya check` over the loader's generated project beside the checkout's `std/`: its `load` dump
//! says which files it read, which the closure of their imports must match, and a failed read gives no checker
//! diagnostic, since what the file declares is not missed.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fuzz::checkout;
use harness::sim::{
    DirectoryEntry, EntryKind, FaultKind, Faults, FileSystem, Platform, READ_ERROR_CODE, Seed, SeededTest,
    SimulatedConsole, SimulatedEnvironment, seeded_run,
};

use super::{PART_COUNT, ROOT_PATH, part_imports, part_path, project_write, std_write};

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const MAIN_PATH: &str = "/project/main.nl";
/// `std/tally` is imported twice, under two names, so a failing read of it is still one diagnostic.
const MAIN: &[u8] = b"scope main;\n\nconst io := scope \"std/io\";\nconst tally := scope \"std/tally\";\nconst counting := scope \"std/tally\";\n\nconst main := fn() {\n    io.println(\"one\");\n    io.println(\"two\");\n    let total := tally.add(1, 2);\n    let doubled := counting.add(total, total);\n};\n";
const TALLY_PATH: &str = "/toolchain/std/tally.nl";
const IO_PATH: &str = "/toolchain/std/io.nl";
/// The prelude, R-258, which every file reaches.
const CORE_PATH: &str = "/toolchain/std/core.nl";
const TALLY: &[u8] =
    b"scope tally;\n\npub const add := fn(left: u32, right: u32) -> u32 {\n    return left + right;\n};\n";
/// The fault rates of the suite: 30% of reads give `EIO`, 10% of the rest read short, nothing else is injected.
const FAULTS: Faults = Faults::NONE.with(FaultKind::ReadError, 300).with(FaultKind::ReadShort, 100);

/// The simulated file system of a run, recording the outcome of every read: `None` for a read that gave the file,
/// the error's text for one that failed.
struct RecordedReads {
    inner: Arc<dyn FileSystem>,
    reads: Mutex<Vec<(PathBuf, Option<String>)>>,
}

impl FileSystem for RecordedReads {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        let result = self.inner.read_into(path, bytes);
        let outcome = result.as_ref().err().map(|error| (error.kind(), error.to_string()));
        let failure = match outcome {
            Some((io::ErrorKind::NotFound, _)) | None => None,
            Some((_, text)) => Some(text),
        };
        if result.is_ok() || failure.is_some() {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).push((path.to_path_buf(), failure));
        }
        result
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.inner.entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.inner.entry_kind(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.inner.rename(from, to)
    }
}

/// A simulated platform of `seed` under [`FAULTS`] holding the checkout's `std/`, `std/tally.nl` and the program,
/// `NYA_LIB` naming the toolchain's `lib/`, its reads recorded.
fn platform_faulty(seed: Seed, console: Arc<SimulatedConsole>) -> (Platform, Arc<RecordedReads>) {
    let platform = Platform::simulated(seed, FAULTS);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    checkout::std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform.files.write(Path::new(TALLY_PATH), TALLY).expect("the simulated file system writes");
    platform.files.write(Path::new(MAIN_PATH), MAIN).expect("the simulated file system writes");
    let files = Arc::new(RecordedReads { inner: platform.files.clone(), reads: Mutex::new(Vec::new()) });
    let platform = Platform { files: files.clone(), environment: Arc::new(environment), console, ..platform };
    (platform, files)
}

#[test]
fn r380_failed_reads_are_one_diagnostic_per_path_with_the_os_error() {
    let test = SeededTest::new("simulation", "r380_failed_reads_are_one_diagnostic_per_path_with_the_os_error", 200);
    seeded_run(&test, |seed| {
        let console = Arc::new(SimulatedConsole::new());
        let (platform, files) = platform_faulty(seed, console.clone());
        let code = cli::run(&["check", MAIN_PATH, "-format", "json"].map(str::to_owned), &platform);
        let reads = files.reads.lock().unwrap_or_else(PoisonError::into_inner).clone();
        // A run whose program reads goes on to read each file the program imports and the prelude.
        let main_read = reads.iter().any(|(path, failure)| path == Path::new(MAIN_PATH) && failure.is_none());
        let reached: &[&str] = if main_read { &[MAIN_PATH, IO_PATH, TALLY_PATH, CORE_PATH] } else { &[MAIN_PATH] };
        for path in reached {
            if !reads.iter().any(|(read, _)| read == Path::new(path)) {
                return Err(format!("the run never read {path}: {reads:?}"));
            }
        }
        // Each path that failed a read, with the OS error of its first failed read.
        let mut failing: BTreeMap<PathBuf, String> = BTreeMap::new();
        for (path, failure) in reads {
            if let Some(text) = failure {
                failing.entry(path).or_insert(text);
            }
        }
        let diagnostics: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["event"] == "diagnostic")
            .collect();
        let expected_code = if failing.is_empty() { 0 } else { 1 };
        if code != expected_code || diagnostics.len() != failing.len() {
            return Err(format!("failing {failing:?}: exit {code}, diagnostics {diagnostics:?}"));
        }
        for (path, os_error) in &failing {
            let path = path.display().to_string();
            let named: Vec<&serde_json::Value> = diagnostics
                .iter()
                .filter(|diagnostic| diagnostic["message"].as_str().is_some_and(|message| message.contains(&path)))
                .collect();
            let [diagnostic] = named.as_slice() else {
                return Err(format!("{path} is not named by exactly one diagnostic: {diagnostics:?}"));
            };
            let message = diagnostic["message"].as_str().unwrap_or_default();
            if diagnostic["code"] != "N0002" || !message.contains(os_error.as_str()) {
                return Err(format!("{path}'s diagnostic is not N0002 with `{os_error}`: {diagnostic}"));
            }
        }
        Ok(())
    });
}

const EIO_PER_MILLE: u16 = 300;
/// The rate of reads that find nothing where `exists` found the file, the prelude's among them.
const MISSING_PER_MILLE: u16 = 50;
const EXIT_SUCCESS: u64 = 0;
const EXIT_PROGRAM: u64 = 1;

/// The files `nya check` must have loaded: the root, the prelude, and every file a file that read imports, the
/// prelude's `std/meta` among them.
fn closure(read: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let core = Path::new(STD_PATH).join("core.nl");
    let mut loaded = project_closure(read);
    loaded.insert(core.clone());
    if read.contains(&core) {
        loaded.insert(Path::new(STD_PATH).join("meta.nl"));
    }
    loaded
}

/// The project's files that must have loaded: the root and every part a file that read imports.
fn project_closure(read: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let index_of = |path: &Path| (0..PART_COUNT).find(|&index| part_path(index) == path);
    let mut loaded = BTreeSet::from([PathBuf::from(ROOT_PATH)]);
    let mut pending = vec![PathBuf::from(ROOT_PATH)];
    while let Some(path) = pending.pop() {
        if !read.contains(&path) {
            continue;
        }
        let mut imports: Vec<PathBuf> = part_imports(index_of(&path)).into_iter().map(part_path).collect();
        if path != Path::new(ROOT_PATH) {
            imports.push(PathBuf::from(ROOT_PATH));
        }
        for import in imports {
            if loaded.insert(import.clone()) {
                pending.push(import);
            }
        }
    }
    loaded
}

/// Checks one seed and returns how many reads failed and how many imports found no file.
fn eio_case(seed: Seed) -> Result<[usize; 2], String> {
    let console = Arc::new(SimulatedConsole::new());
    let faults = Faults::NONE.with(FaultKind::ReadError, EIO_PER_MILLE).with(FaultKind::FileMissing, MISSING_PER_MILLE);
    let platform = std_write(Platform { console: console.clone(), ..Platform::simulated(seed, faults) });
    project_write(&platform);
    let arguments = ["check", ROOT_PATH, "-compiler_dump", "load", "-format", "json"].map(str::to_owned);
    cli::run(&arguments, &platform);
    let output = String::from_utf8(console.output()).map_err(|_| "the output is no UTF-8".to_owned())?;
    let events: Vec<serde_json::Value> = output
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()
        .map_err(|error| format!("a line is no JSON event: {error}"))?;
    let exit_code = events.last().and_then(|summary| summary["exit_code"].as_u64());
    let dumps: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "dump").collect();
    let diagnostics: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "diagnostic").collect();
    let path_of = |dump: &serde_json::Value| PathBuf::from(dump["path"].as_str().unwrap_or_default());
    let loaded: BTreeSet<PathBuf> = dumps.iter().map(|dump| path_of(dump)).collect();
    let read: BTreeSet<PathBuf> =
        dumps.iter().filter(|dump| dump["status"] == "read").map(|dump| path_of(dump)).collect();
    let failed: Vec<PathBuf> =
        dumps.iter().filter(|dump| dump["status"] == "failed").map(|dump| path_of(dump)).collect();
    // A file whose read found nothing never loads, and its first import says so; the prelude nothing here imports.
    let imported = closure(&read);
    if !loaded.is_subset(&imported) {
        return Err(format!("loaded {loaded:?}, and the files that read import {imported:?}"));
    }
    let core = Path::new(STD_PATH).join("core.nl");
    let missing: Vec<&PathBuf> = imported.difference(&loaded).filter(|&path| *path != core).collect();
    for path in &missing {
        let path_text = path.to_string_lossy();
        let named = |diagnostic: &&&serde_json::Value| {
            diagnostic["code"] == "N0007"
                && diagnostic["message"].as_str().is_some_and(|message| message.contains(&*path_text))
        };
        let count = diagnostics.iter().filter(named).count();
        if count != 1 {
            return Err(format!("{path_text} was found by no read and has {count} N0007: {diagnostics:?}"));
        }
    }
    let os_error = std::io::Error::from_raw_os_error(READ_ERROR_CODE).to_string();
    for path in &failed {
        let path_text = path.to_string_lossy();
        let naming: Vec<&&serde_json::Value> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["message"].as_str().is_some_and(|message| message.contains(&*path_text)))
            .collect();
        // The root is no import, so a read that finds nothing there is its own failed read, with that error's text.
        let not_found = format!("{path_text}: no such file or directory");
        let error_named =
            |message: &str| message.contains(&os_error) || path == Path::new(ROOT_PATH) && message.contains(&not_found);
        let one =
            naming.len() == 1 && naming[0]["code"] == "N0002" && naming[0]["message"].as_str().is_some_and(error_named);
        if !one {
            return Err(format!("{path_text} failed to read and has not one N0002 with `{os_error}`: {naming:?}"));
        }
    }
    // Without a prelude, what `std/core` would declare is missed where it is named, the checker's errors.
    let lost = failed.len() + missing.len();
    if diagnostics.len() != lost && loaded.contains(&core) {
        return Err(format!("{} diagnostics for {lost} files that gave no text: {diagnostics:?}", diagnostics.len()));
    }
    let expected = if diagnostics.is_empty() { EXIT_SUCCESS } else { EXIT_PROGRAM };
    if exit_code != Some(expected) {
        return Err(format!("exit code {exit_code:?} with {} failed reads, {expected} expected", failed.len()));
    }
    Ok([failed.len(), missing.len()])
}

#[test]
fn eio_reads_are_one_diagnostic_each() {
    let test = SeededTest { target: "simulation", name: "eio_reads_are_one_diagnostic_each", seeds_full: 200 };
    let totals = [AtomicUsize::new(0), AtomicUsize::new(0)];
    seeded_run(&test, |seed| {
        for (total, count) in totals.iter().zip(eio_case(seed)?) {
            total.fetch_add(count, Ordering::Relaxed);
        }
        Ok(())
    });
    let [failed, missing] = totals.map(AtomicUsize::into_inner);
    assert!(failed > 0 && missing > 0, "no fault reached the loader: {failed} reads failed, {missing} found nothing");
}
