//! The instruction counts of `cargo xtask bench`: each gate bench under gungraun, as many at once as cargo runs jobs,
//! since a count does not depend on load. A count is a function of the bench executable, what it reads while it runs,
//! valgrind and the runner, so each is kept under `target/` with the hash of all of them, and a run takes a kept count
//! only when that hash is the same: a changed instruction or compiler flag is in the executable's bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use xxhash_rust::xxh3::{Xxh3, xxh3_128};

use crate::{BENCH_PACKAGE, RowBench, cargo_run, target_directory};

/// The kept counts, one JSON object of bench id to its key and count.
const KEPT_FILE: &str = "bench_counts.json";
/// The checkout's directory the gate benches read while they run, which their executables' hashes do not cover.
const RUN_TIME_INPUTS: &str = "std";
/// gungraun reads its options from these variables too.
const OPTION_PREFIX: &str = "GUNGRAUN_";

type Counted = Result<u64, String>;

/// The counts of the benches by id, and how many of them an earlier run kept.
#[derive(Default)]
pub struct Counts {
    pub by_id: BTreeMap<String, Counted>,
    pub reused: usize,
}

/// A bench to count, its executable built; `key` is the hash of all its count depends on.
struct Job<'a> {
    bench: &'a RowBench,
    id: String,
    executable: &'a Path,
    key: String,
}

/// What every count depends on beside its executable.
struct Shared {
    /// This executable, which says how to count.
    xtask: PathBuf,
    valgrind: PathBuf,
    runner: PathBuf,
    /// The directory the benches read while they run.
    inputs: PathBuf,
    /// The options gungraun takes from the environment.
    options: BTreeMap<OsString, OsString>,
}

impl Shared {
    fn of_process(runner: &Path) -> Result<Self, String> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let valgrind = std::env::split_paths(&path).map(|directory| directory.join("valgrind"));
        Ok(Self {
            xtask: std::env::current_exe().map_err(|error| format!("the xtask executable has no path: {error}"))?,
            valgrind: valgrind.into_iter().find(|file| file.is_file()).ok_or("valgrind is not on PATH")?,
            runner: runner.to_path_buf(),
            inputs: RUN_TIME_INPUTS.into(),
            options: std::env::vars_os()
                .filter(|(name, _)| name.as_encoded_bytes().starts_with(OPTION_PREFIX.as_bytes()))
                .collect(),
        })
    }

    /// Of valgrind its version and where it is installed, which in Nix's store names one build of it.
    fn hash(&self) -> Result<u128, String> {
        let mut hasher = Xxh3::new();
        hash_part(&mut hasher, &file_bytes(&self.xtask)?);
        let failure = |error| format!("{}: {error}", self.valgrind.display());
        let version = Command::new(&self.valgrind).arg("--version").output().map_err(failure)?;
        hash_part(&mut hasher, &version.stdout);
        let installed = fs::canonicalize(&self.valgrind).map_err(failure)?;
        hash_part(&mut hasher, installed.as_os_str().as_encoded_bytes());
        hash_part(&mut hasher, &file_bytes(&self.runner)?);
        let mut files = Vec::new();
        files_list(&self.inputs, &mut files)?;
        files.sort();
        for file in files {
            hash_part(&mut hasher, file.as_os_str().as_encoded_bytes());
            hash_part(&mut hasher, &file_bytes(&file)?);
        }
        for (name, value) in &self.options {
            hash_part(&mut hasher, name.as_encoded_bytes());
            hash_part(&mut hasher, value.as_encoded_bytes());
        }
        Ok(hasher.digest128())
    }
}

/// Builds the gate benches and counts each of `benches`.
pub fn counts_measure(benches: &[&RowBench], runner: &Path) -> Result<Counts, String> {
    let mut executables = BTreeMap::new();
    for gate in benches.iter().map(|bench| bench.gate_bench()).collect::<BTreeSet<_>>() {
        executables.insert(gate.clone(), executable_build(&gate));
    }
    let shared = Shared::of_process(runner)?;
    let kept_path = target_directory().join(KEPT_FILE);
    counts_take(benches, &executables, &shared, &kept_path, |job| gungraun_run(job, runner))
}

/// The count of each of `benches`: the kept one where nothing it depends on changed, and else what `count` gives, which
/// is kept. An executable or input that changed while `count` ran is a failure, since the count would be kept under the
/// hash of what it was.
fn counts_take(
    benches: &[&RowBench],
    executables: &BTreeMap<String, Result<PathBuf, String>>,
    shared: &Shared,
    kept_path: &Path,
    count: impl Fn(&Job) -> Counted + Sync,
) -> Result<Counts, String> {
    let mut by_id = BTreeMap::new();
    let common = shared.hash()?;
    let mut jobs = Vec::new();
    // Two rows may name one bench, and two runs of it at once would share a summary.
    let named: BTreeMap<String, &RowBench> = benches.iter().map(|bench| (bench_id(bench), *bench)).collect();
    for (id, bench) in named {
        let built = executables[&bench.gate_bench()].as_ref().map_err(String::clone);
        match built.and_then(|executable| Ok((executable, key(&id, executable, common)?))) {
            Ok((executable, key)) => jobs.push(Job { bench, id, executable, key }),
            Err(reason) => {
                by_id.insert(id, Err(reason));
            }
        }
    }
    let mut kept = kept_read(kept_path);
    let built = jobs.len();
    jobs.retain(|job| match kept.get(&job.id) {
        Some((key, count)) if *key == job.key => {
            by_id.insert(job.id.clone(), Ok(*count));
            false
        }
        _ => true,
    });
    let reused = built - jobs.len();
    let measured = parallel_map(&jobs, jobs_at_once(), |job| {
        let counted = count(job)?;
        if shared.hash()? != common || key(&job.id, job.executable, common)? != job.key {
            return Err(format!("{} changed while it was counted", job.id));
        }
        Ok(counted)
    });
    for (job, counted) in jobs.iter().zip(measured) {
        if let Ok(count) = counted {
            kept.insert(job.id.clone(), (job.key.clone(), count));
        }
        by_id.insert(job.id.clone(), counted);
    }
    if !jobs.is_empty() {
        kept_write(kept_path, &kept)?;
    }
    Ok(Counts { by_id, reused })
}

/// The bench's name in gungraun's filter, `<file>_ir::<file>::input::<input>`.
pub fn bench_id(bench: &RowBench) -> String {
    format!("{}::{}::input::{}", bench.gate_bench(), bench.file, bench.input)
}

/// As many as cargo runs jobs: `CARGO_BUILD_JOBS`, or else every CPU this process may use.
fn jobs_at_once() -> usize {
    let given = std::env::var("CARGO_BUILD_JOBS").ok().and_then(|jobs| jobs.parse().ok()).filter(|jobs| *jobs > 0);
    given.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// `run` over the items on at most `threads` threads, its results in the items' order.
fn parallel_map<Item: Sync, Output: Send>(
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

/// Builds `benches/<gate>.rs` and returns its executable.
fn executable_build(gate: &str) -> Result<PathBuf, String> {
    let messages = cargo_run(&["bench", "--locked", "--bench", gate, "--no-run", "--message-format", "json"])?;
    let executable = messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["target"]["name"] == gate)
        .find_map(|message| message["executable"].as_str().map(PathBuf::from));
    executable.ok_or_else(|| format!("cargo bench names no executable of {gate}"))
}

/// Adds the part and its length, so that two lists of parts never hash alike by running together.
fn hash_part(hasher: &mut Xxh3, part: &[u8]) {
    hasher.update(&part.len().to_le_bytes());
    hasher.update(part);
}

fn key(id: &str, executable: &Path, common: u128) -> Result<String, String> {
    let mut hasher = Xxh3::new();
    hash_part(&mut hasher, id.as_bytes());
    hash_part(&mut hasher, &xxh3_128(&file_bytes(executable)?).to_le_bytes());
    hash_part(&mut hasher, &common.to_le_bytes());
    Ok(format!("{:032x}", hasher.digest128()))
}

fn file_bytes(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn files_list(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let failure = |error| format!("{}: {error}", directory.display());
    for entry in fs::read_dir(directory).map_err(failure)? {
        let path = entry.map_err(failure)?.path();
        if path.is_dir() { files_list(&path, files)? } else { files.push(path) }
    }
    Ok(())
}

/// Runs the bench alone under gungraun and reads the callgrind `Ir` of its summary. The bench finds the runner on `PATH`:
/// gungraun reads `GUNGRAUN_RUNNER` while it compiles, so setting it for some cargo calls alone compiles the bench again
/// at each change. gungraun hands `LD_*` on to the bench, whose stack they move, and LLVM's count follows its addresses,
/// so none is passed.
fn gungraun_run(job: &Job, runner: &Path) -> Counted {
    let gate = job.bench.gate_bench();
    let home = std::path::absolute(target_directory().join("gungraun")).map_err(|error| error.to_string())?;
    let input = format!("input.{}", job.bench.input);
    let summary = home.join(BENCH_PACKAGE).join(gate).join(&job.bench.file).join(input).join("summary.json");
    let failure = |error| format!("{}: {error}", summary.display());
    match fs::remove_file(&summary) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(failure(error)),
        _ => {}
    }
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let directories = runner.parent().map(Path::to_path_buf).into_iter().chain(std::env::split_paths(&inherited));
    let path = std::env::join_paths(directories).map_err(|error| error.to_string())?;
    let run = Command::new(job.executable)
        .args(["--bench", "--save-summary=json", &job.id])
        .env("PATH", path)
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
    let text = fs::read_to_string(&summary).map_err(failure)?;
    let summary_json: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", summary.display()))?;
    summary_json["profiles"]
        .as_array()
        .and_then(|profiles| profiles.iter().find(|profile| profile["tool"] == "Callgrind"))
        .and_then(|profile| profile["data"]["total"]["metrics"]["Ir"]["values"]["new"].as_u64())
        .ok_or_else(|| format!("{} holds no callgrind Ir", summary.display()))
}

/// The kept counts, none when the file is missing or is not what `kept_write` writes: they are then measured.
fn kept_read(path: &Path) -> BTreeMap<String, (String, u64)> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .and_then(kept_parse)
        .unwrap_or_default()
}

fn kept_parse(value: serde_json::Value) -> Option<BTreeMap<String, (String, u64)>> {
    let entries = value.as_object()?.iter();
    entries.map(|(id, entry)| Some((id.clone(), (entry[0].as_str()?.to_owned(), entry[1].as_u64()?)))).collect()
}

/// Writes the counts beside the file and renames them onto it, so no run reads half of them.
fn kept_write(path: &Path, kept: &BTreeMap<String, (String, u64)>) -> Result<(), String> {
    let entries: serde_json::Map<String, serde_json::Value> =
        kept.iter().map(|(id, (key, count))| (id.clone(), serde_json::json!([key, count]))).collect();
    let written = path.with_extension(format!("json.{}", std::process::id()));
    fs::write(&written, serde_json::Value::from(entries).to_string())
        .and_then(|()| fs::rename(&written, path))
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let first = key("a", &path, 1);
        assert_eq!(first, key("a", &path, 1));
        assert_ne!(first, key("b", &path, 1), "another bench");
        assert_ne!(first, key("a", &path, 2), "another std, runner or valgrind");
        fs::write(&path, "two").expect("the scratch file is written");
        assert_ne!(first, key("a", &path, 1), "another executable");
        fs::remove_file(&path).expect("the scratch file is removed");
        assert!(key("a", &path, 1).is_err(), "no executable has no key");
    }

    /// Counts one bench again and again over scratch files, where `count` gives the next number at each run: a reused
    /// count is the last number, a recount a new one.
    #[test]
    fn a_kept_count_is_taken_only_while_all_it_depends_on_is_unchanged() {
        let root = std::env::temp_dir().join(format!("nya-xtask-reuse-{}", std::process::id()));
        let write = |name: &str, text: &str| fs::write(root.join(name), text).expect("the scratch file is written");
        let program = |name: &str, version: &str| {
            use std::os::unix::fs::PermissionsExt;
            write(name, &format!("#!/bin/sh\necho {version}\n"));
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o755)).expect("it is made executable");
        };
        fs::create_dir_all(root.join("std/sub")).expect("the scratch directory is made");
        for name in ["bench", "xtask", "runner", "std/io.nl", "std/sub/math.nl"] {
            write(name, "one");
        }
        program("valgrind", "valgrind-1");
        program("valgrind-again", "valgrind-1");
        let bench = RowBench::parse("compile_frontend::lex").expect("a bench");
        let executables = BTreeMap::from([(bench.gate_bench(), Ok(root.join("bench")))]);
        let mut shared = Shared {
            xtask: root.join("xtask"),
            valgrind: root.join("valgrind"),
            runner: root.join("runner"),
            inputs: root.join("std"),
            options: BTreeMap::new(),
        };
        let runs = AtomicUsize::new(0);
        let count = |_: &Job| Ok(runs.fetch_add(1, Ordering::Relaxed) as u64 + 1);
        let taken = |shared: &Shared| {
            let counts = counts_take(&[&bench], &executables, shared, &root.join("kept.json"), count);
            let counts = counts.expect("the bench is counted");
            (counts.by_id[&bench_id(&bench)].clone(), counts.reused)
        };
        assert_eq!(taken(&shared), (Ok(1), 0), "nothing is kept yet");
        assert_eq!(taken(&shared), (Ok(1), 1), "nothing changed");
        // Each is one byte of the file or one word of the environment, and each is counted once and then kept.
        type Edit<'a> = &'a dyn Fn(&mut Shared);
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
        let counts = counts_take(&[&bench], &executables, &shared, &root.join("kept.json"), |_| {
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
        let kept = BTreeMap::from([("lex".to_owned(), ("00ff".to_owned(), u64::MAX))]);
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
