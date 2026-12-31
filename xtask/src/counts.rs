//! The instruction counts of `cargo xtask bench`: each gate bench run under gungraun, many at once, since a count does
//! not depend on load.
//!
//! In go the benches and gungraun's runner; out comes the count of each bench, or why it has none, by `counts_measure`:
//!
//! 1. `executable_build` builds each gate bench.
//! 2. `SharedInputs::hash` hashes what every count depends on, and `count_key` adds the bench's executable.
//! 3. `kept_read` reads the counts earlier runs kept under `target/`. One is taken only when its key is the same: a
//!    changed instruction or compiler flag is in the executable's bytes.
//! 4. `gungraun_run` counts the others.
//! 5. `kept_write` keeps every count with its key.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use xxhash_rust::xxh3::{Xxh3, xxh3_128};

use crate::bench::{BENCH_PACKAGE, RowBench};
use crate::{cargo_stdout, target_directory};

/// The kept counts, one JSON object of bench id to its key and count.
const KEPT_FILE: &str = "bench_counts.json";
/// The checkout's directories the gate benches read while they run, which their executables' hashes do not cover.
const RUN_TIME_INPUTS: [&str; 2] = ["lib/std", "lib/language"];
/// gungraun reads its options from these variables too.
const OPTION_PREFIX: &str = "GUNGRAUN_";

type Counted = Result<u64, String>;

/// The counts of the benches by id, and how many of them an earlier run kept.
#[derive(Default)]
pub struct Counts {
    pub by_id: BTreeMap<String, Counted>,
    pub reused: usize,
}

// ------------------------------------------------------------------------------------------------------------ counting

/// Builds the gate benches and counts each of `benches`.
pub fn counts_measure(benches: &[&RowBench], runner: &Path) -> Result<Counts, String> {
    let gates: BTreeSet<String> = benches.iter().map(|bench| bench.gate_bench()).collect();
    let mut executables = BTreeMap::new();
    for gate in gates {
        let executable = executable_build(&gate);
        executables.insert(gate, executable);
    }
    let shared = SharedInputs::of_process(runner)?;
    let kept_path = target_directory().join(KEPT_FILE);
    counts_reuse_or_measure(benches, &executables, &shared, &kept_path, |job| gungraun_run(job, runner))
}

/// Builds `benches/<gate>.rs` and returns its executable.
fn executable_build(gate: &str) -> Result<PathBuf, String> {
    let messages = cargo_stdout(&["bench", "--locked", "--bench", gate, "--no-run", "--message-format", "json"])?;
    for line in messages.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if message["target"]["name"] == gate
            && let Some(executable) = message["executable"].as_str()
        {
            return Ok(PathBuf::from(executable));
        }
    }
    Err(format!("cargo bench names no executable of {gate}"))
}

/// The count of each of `benches`: the kept one where nothing it depends on changed, and else what `count` gives, which
/// is kept. An executable or input that changed while `count` ran is a failure, since the count would be kept under the
/// hash of what it was.
fn counts_reuse_or_measure(
    benches: &[&RowBench],
    executables: &BTreeMap<String, Result<PathBuf, String>>,
    shared: &SharedInputs,
    kept_path: &Path,
    count: impl Fn(&BenchJob) -> Counted + Sync,
) -> Result<Counts, String> {
    let common = shared.hash()?;
    let mut kept = kept_read(kept_path);
    let mut counts = Counts::default();
    let mut jobs = Vec::new();
    // Two rows may name one bench, and two runs of it at once would share a summary.
    let benches_by_id: BTreeMap<String, &RowBench> = benches.iter().map(|bench| (bench_id(bench), *bench)).collect();
    for (id, bench) in benches_by_id {
        let job = match job_prepare(&id, bench, &executables[&bench.gate_bench()], common) {
            Ok(job) => job,
            Err(reason) => {
                counts.by_id.insert(id, Err(reason));
                continue;
            }
        };
        match kept.get(&id) {
            Some(kept) if kept.key == job.key => {
                counts.by_id.insert(id, Ok(kept.count));
                counts.reused += 1;
            }
            _ => jobs.push(job),
        }
    }
    if jobs.is_empty() {
        return Ok(counts);
    }
    let measured = parallel_map(&jobs, jobs_at_once(), |job| {
        let counted = count(job)?;
        if shared.hash()? != common || count_key(&job.id, job.executable, common)? != job.key {
            return Err(format!("{} changed while it was counted", job.id));
        }
        Ok(counted)
    });
    for (job, counted) in jobs.into_iter().zip(measured) {
        if let Ok(count) = counted {
            kept.insert(job.id.clone(), KeptCount { key: job.key, count });
        }
        counts.by_id.insert(job.id, counted);
    }
    kept_write(kept_path, &kept)?;
    Ok(counts)
}

/// A bench to count, its executable built; `key` is the hash of all its count depends on.
struct BenchJob<'a> {
    bench: &'a RowBench,
    id: String,
    executable: &'a Path,
    key: String,
}

/// The job of a bench whose gate `built` holds, or why it has none.
fn job_prepare<'a>(
    id: &str,
    bench: &'a RowBench,
    built: &'a Result<PathBuf, String>,
    common: u128,
) -> Result<BenchJob<'a>, String> {
    let executable = built.as_ref().map_err(String::clone)?;
    let key = count_key(id, executable, common)?;
    Ok(BenchJob { bench, id: id.to_owned(), executable, key })
}

/// The bench's name in gungraun's filter, `<file>_ir::<file>::input::<input>`.
pub fn bench_id(bench: &RowBench) -> String {
    format!("{}::{}::input::{}", bench.gate_bench(), bench.file, bench.input)
}

/// As many as cargo runs jobs: `CARGO_BUILD_JOBS`, or else every CPU this process may use.
pub fn jobs_at_once() -> usize {
    let given = std::env::var("CARGO_BUILD_JOBS").ok().and_then(|jobs| jobs.parse().ok()).filter(|jobs| *jobs > 0);
    given.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// `run` over the items on at most `threads` threads, its results in the items' order.
pub fn parallel_map<Item: Sync, Output: Send>(
    items: &[Item],
    threads: usize,
    run: impl Fn(&Item) -> Output + Sync,
) -> Vec<Output> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads.min(items.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    let output = run(item);
                    done.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(index, output);
                }
            });
        }
    });
    done.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()).into_values().collect()
}

// --------------------------------------------------------------------------------------------- what a count depends on

/// What every count depends on beside its executable.
struct SharedInputs {
    /// This executable, which says how to count.
    xtask: PathBuf,
    valgrind: PathBuf,
    runner: PathBuf,
    /// The directories the benches read while they run.
    inputs: Vec<PathBuf>,
    /// The options gungraun takes from the environment.
    options: BTreeMap<OsString, OsString>,
}

impl SharedInputs {
    fn of_process(runner: &Path) -> Result<Self, String> {
        let xtask = std::env::current_exe().map_err(|error| format!("the xtask executable has no path: {error}"))?;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut places = std::env::split_paths(&path).map(|directory| directory.join("valgrind"));
        let valgrind = places.find(|file| file.is_file()).ok_or("valgrind is not on PATH")?;
        let options = std::env::vars_os()
            .filter(|(name, _)| name.as_encoded_bytes().starts_with(OPTION_PREFIX.as_bytes()))
            .collect();
        Ok(Self {
            xtask,
            valgrind,
            runner: runner.to_path_buf(),
            inputs: RUN_TIME_INPUTS.map(PathBuf::from).into(),
            options,
        })
    }

    /// Of valgrind its version and where it is installed, which in Nix's store names one build of it.
    fn hash(&self) -> Result<u128, String> {
        let mut hasher = Xxh3::new();
        hash_field_add(&mut hasher, &file_bytes(&self.xtask)?);
        let failure = |error| format!("{}: {error}", self.valgrind.display());
        let version = Command::new(&self.valgrind).arg("--version").output().map_err(failure)?;
        hash_field_add(&mut hasher, &version.stdout);
        let installed = fs::canonicalize(&self.valgrind).map_err(failure)?;
        hash_field_add(&mut hasher, installed.as_os_str().as_encoded_bytes());
        hash_field_add(&mut hasher, &file_bytes(&self.runner)?);
        let mut files = Vec::new();
        for directory in &self.inputs {
            files_list(directory, &mut files)?;
        }
        files.sort();
        for file in files {
            hash_field_add(&mut hasher, file.as_os_str().as_encoded_bytes());
            hash_field_add(&mut hasher, &file_bytes(&file)?);
        }
        for (name, value) in &self.options {
            hash_field_add(&mut hasher, name.as_encoded_bytes());
            hash_field_add(&mut hasher, value.as_encoded_bytes());
        }
        Ok(hasher.digest128())
    }
}

fn count_key(id: &str, executable: &Path, common: u128) -> Result<String, String> {
    let mut hasher = Xxh3::new();
    hash_field_add(&mut hasher, id.as_bytes());
    hash_field_add(&mut hasher, &xxh3_128(&file_bytes(executable)?).to_le_bytes());
    hash_field_add(&mut hasher, &common.to_le_bytes());
    Ok(format!("{:032x}", hasher.digest128()))
}

/// Adds the part and its length, so that two lists of parts never hash alike by running together.
fn hash_field_add(hasher: &mut Xxh3, part: &[u8]) {
    hasher.update(&part.len().to_le_bytes());
    hasher.update(part);
}

fn file_bytes(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

pub fn files_list(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let failure = |error| format!("{}: {error}", directory.display());
    for entry in fs::read_dir(directory).map_err(failure)? {
        let path = entry.map_err(failure)?.path();
        if path.is_dir() { files_list(&path, files)? } else { files.push(path) }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------ gungraun

/// Runs the bench alone under gungraun and reads the callgrind `Ir` of its summary. The bench finds the runner on `PATH`:
/// gungraun reads `GUNGRAUN_RUNNER` while it compiles, so setting it for some cargo calls alone compiles the bench again
/// at each change. gungraun hands `LD_*` on to the bench, whose stack they move, and LLVM's count follows its addresses,
/// so none is passed.
fn gungraun_run(job: &BenchJob, runner: &Path) -> Counted {
    let home = std::path::absolute(target_directory().join("gungraun")).map_err(|error| error.to_string())?;
    let bench_directory = home.join(BENCH_PACKAGE).join(job.bench.gate_bench()).join(&job.bench.file);
    let summary = bench_directory.join(format!("input.{}", job.bench.input)).join("summary.json");
    // One left by an earlier run must not be read as this one's.
    if let Err(error) = fs::remove_file(&summary)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(format!("{}: {error}", summary.display()));
    }
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let run = Command::new(job.executable)
        .args(["--bench", "--save-summary=json", &job.id])
        .env("PATH", path_with_runner(runner)?)
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("LD_PRELOAD")
        .env("GUNGRAUN_HOME", &home)
        .env("GUNGRAUN_WORKSPACE_ROOT", root)
        .env("CARGO_PKG_NAME", BENCH_PACKAGE)
        .output()
        .map_err(|error| format!("{} does not start: {error}", job.executable.display()))?;
    if !run.status.success() {
        let stderr = String::from_utf8_lossy(&run.stderr);
        let reason = stderr.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("no output");
        return Err(format!("{} failed: {reason}", job.id));
    }
    summary_count(&summary)
}

/// `PATH` with the runner's directory first.
fn path_with_runner(runner: &Path) -> Result<OsString, String> {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut directories: Vec<PathBuf> = runner.parent().map(Path::to_path_buf).into_iter().collect();
    directories.extend(std::env::split_paths(&inherited));
    std::env::join_paths(directories).map_err(|error| error.to_string())
}

/// The callgrind `Ir` of a gungraun summary.
fn summary_count(path: &Path) -> Counted {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let summary: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut profiles = summary["profiles"].as_array().into_iter().flatten();
    let callgrind = profiles.find(|profile| profile["tool"] == "Callgrind");
    let count = callgrind.and_then(|profile| profile["data"]["total"]["metrics"]["Ir"]["values"]["new"].as_u64());
    count.ok_or_else(|| format!("{} holds no callgrind Ir", path.display()))
}

// --------------------------------------------------------------------------------------------------------- kept counts

/// A count an earlier run took and the key it was taken under.
#[derive(Debug, PartialEq, Eq)]
struct KeptCount {
    key: String,
    count: u64,
}

/// The kept counts, none when the file is missing or is not what `kept_write` writes: they are then measured.
fn kept_read(path: &Path) -> BTreeMap<String, KeptCount> {
    let Ok(text) = fs::read_to_string(path) else { return BTreeMap::new() };
    kept_parse(&text).unwrap_or_default()
}

/// Each count by bench id.
fn kept_parse(text: &str) -> Option<BTreeMap<String, KeptCount>> {
    let entries: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut kept = BTreeMap::new();
    for (id, entry) in entries.as_object()? {
        let key = entry[0].as_str()?.to_owned();
        let count = entry[1].as_u64()?;
        kept.insert(id.clone(), KeptCount { key, count });
    }
    Some(kept)
}

/// Writes the counts beside the file and renames them onto it, so no run reads half of them.
fn kept_write(path: &Path, kept: &BTreeMap<String, KeptCount>) -> Result<(), String> {
    let entries: serde_json::Map<String, serde_json::Value> =
        kept.iter().map(|(id, kept)| (id.clone(), serde_json::json!([kept.key, kept.count]))).collect();
    let written = path.with_extension(format!("json.{}", std::process::id()));
    fs::write(&written, serde_json::Value::from(entries).to_string())
        .and_then(|()| fs::rename(&written, path))
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::scratch::program_write;

    #[test]
    fn parallel_map_keeps_the_order_and_runs_each_item_once() {
        let items: Vec<u32> = (0..100).collect();
        let runs = AtomicUsize::new(0);
        let doubled = parallel_map(&items, 7, |item| {
            runs.fetch_add(1, Ordering::Relaxed);
            item * 2
        });
        assert_eq!(doubled, items.iter().map(|item| item * 2).collect::<Vec<_>>());
        assert_eq!(runs.into_inner(), items.len());
        assert!(parallel_map(&[] as &[u32], 7, |item| *item).is_empty());
    }

    #[test]
    fn key_changes_with_the_executable_the_bench_and_what_all_counts_share() {
        let path = std::env::temp_dir().join(format!("nya-xtask-counts-{}", std::process::id()));
        fs::write(&path, "one").expect("the scratch file is written");
        let first = count_key("a", &path, 1);
        assert_eq!(first, count_key("a", &path, 1));
        assert_ne!(first, count_key("b", &path, 1), "another bench");
        assert_ne!(first, count_key("a", &path, 2), "another std, runner or valgrind");
        fs::write(&path, "two").expect("the scratch file is written");
        assert_ne!(first, count_key("a", &path, 1), "another executable");
        fs::remove_file(&path).expect("the scratch file is removed");
        assert!(count_key("a", &path, 1).is_err(), "no executable has no key");
    }

    /// Counts one bench again and again over scratch files, where `count` gives the next number at each run: a reused
    /// count is the last number, a recount a new one.
    #[test]
    fn a_kept_count_is_taken_only_while_all_it_depends_on_is_unchanged() {
        let root = std::env::temp_dir().join(format!("nya-xtask-reuse-{}", std::process::id()));
        let write = |name: &str, text: &str| fs::write(root.join(name), text).expect("the scratch file is written");
        let program = |name: &str, version: &str| {
            program_write(&root.join(name), &format!("#!/bin/sh\necho {version}\n"));
        };
        fs::create_dir_all(root.join("std/sub")).expect("the scratch directory is made");
        for name in ["bench", "xtask", "runner", "std/io.nl", "std/sub/math.nl"] {
            write(name, "one");
        }
        program("valgrind", "valgrind-1");
        program("valgrind-again", "valgrind-1");
        let bench = RowBench::parse("compile_frontend::lex").expect("a bench");
        let executables = BTreeMap::from([(bench.gate_bench(), Ok(root.join("bench")))]);
        let mut shared = SharedInputs {
            xtask: root.join("xtask"),
            valgrind: root.join("valgrind"),
            runner: root.join("runner"),
            inputs: vec![root.join("std")],
            options: BTreeMap::new(),
        };
        let runs = AtomicUsize::new(0);
        let count = |_: &BenchJob| Ok(runs.fetch_add(1, Ordering::Relaxed) as u64 + 1);
        let taken = |shared: &SharedInputs| {
            let counts = counts_reuse_or_measure(&[&bench], &executables, shared, &root.join("kept.json"), count);
            let counts = counts.expect("the bench is counted");
            (counts.by_id[&bench_id(&bench)].clone(), counts.reused)
        };
        assert_eq!(taken(&shared), (Ok(1), 0), "nothing is kept yet");
        assert_eq!(taken(&shared), (Ok(1), 1), "nothing changed");
        // Each is one byte of the file or one word of the environment, and each is counted once and then kept.
        type Edit<'a> = &'a dyn Fn(&mut SharedInputs);
        let changes: [(&str, Edit); 10] = [
            ("an instruction or a flag of the build, in the executable", &|_| write("bench", "two")),
            ("how xtask counts", &|_| write("xtask", "two")),
            ("the runner", &|_| write("runner", "two")),
            ("valgrind's version", &|_| program("valgrind", "valgrind-2")),
            ("another build of valgrind", &|shared| shared.valgrind = root.join("valgrind-again")),
            ("an input", &|_| write("std/sub/math.nl", "two")),
            ("a new input", &|_| write("std/new.nl", "")),
            ("an input's name", &|_| {
                fs::rename(root.join("std/new.nl"), root.join("std/newer.nl")).expect("the input is renamed")
            }),
            ("a flag of the run", &|shared| drop(shared.options.insert("GUNGRAUN_CACHE_SIM".into(), "1".into()))),
            ("the flag's value", &|shared| drop(shared.options.insert("GUNGRAUN_CACHE_SIM".into(), "0".into()))),
        ];
        for (index, (changed, change)) in changes.iter().enumerate() {
            change(&mut shared);
            let expected = Ok(index as u64 + 2);
            assert_eq!(taken(&shared), (expected.clone(), 0), "{changed} counts again");
            assert_eq!(taken(&shared), (expected, 1), "{changed} is kept then");
        }
        // A count taken while its input changed belongs to neither, and none is kept.
        write("bench", "three");
        let counts = counts_reuse_or_measure(&[&bench], &executables, &shared, &root.join("kept.json"), |_| {
            write("std/io.nl", "changed");
            Ok(0)
        });
        let counts = counts.expect("the run ends");
        let id = bench_id(&bench);
        assert_eq!(counts.by_id[&id], Err(format!("{id} changed while it was counted")));
        assert_eq!(taken(&shared).1, 0, "a refused count is not kept");
        fs::remove_dir_all(&root).expect("the scratch directory is removed");
    }

    #[test]
    fn kept_counts_read_back_and_anything_else_reads_as_none() {
        let path = std::env::temp_dir().join(format!("nya-xtask-kept-{}.json", std::process::id()));
        let kept = BTreeMap::from([("lex".to_owned(), KeptCount { key: "00ff".to_owned(), count: u64::MAX })]);
        assert_eq!(kept_write(&path, &kept), Ok(()));
        assert_eq!(kept_read(&path), kept);
        for damaged in ["", "[]", "{\"lex\": 5}", "{\"lex\": [\"00ff\", -1]}"] {
            fs::write(&path, damaged).expect("the scratch file is written");
            assert!(kept_read(&path).is_empty(), "{damaged:?}");
        }
        fs::remove_file(&path).expect("the scratch file is removed");
        assert!(kept_read(&path).is_empty(), "a missing file");
    }
}
