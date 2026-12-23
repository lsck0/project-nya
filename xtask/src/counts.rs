//! The instruction counts of `cargo xtask bench`: each gate bench under gungraun, as many at once as cargo runs jobs,
//! since a count does not depend on load. A count is a function of the bench executable, what it reads while it runs,
//! valgrind and the runner, so each is kept under `target/` with the hash of all of them, and `--check` takes a kept
//! count only when that hash is the same.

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

/// Builds the gate benches and counts each of `benches`; with `reuse`, one whose key is the kept one's is not run again.
pub fn counts_measure(benches: &[&RowBench], runner: &Path, reuse: bool) -> Result<Counts, String> {
    let mut by_id = BTreeMap::new();
    let mut executables = BTreeMap::new();
    for gate in benches.iter().map(|bench| bench.gate_bench()).collect::<BTreeSet<_>>() {
        executables.insert(gate.clone(), executable_build(&gate));
    }
    let common = common_hash(runner)?;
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
    let kept_path = target_directory().join(KEPT_FILE);
    let mut kept = kept_read(&kept_path);
    let built = jobs.len();
    if reuse {
        jobs.retain(|job| match kept.get(&job.id) {
            Some((key, count)) if *key == job.key => {
                by_id.insert(job.id.clone(), Ok(*count));
                false
            }
            _ => true,
        });
    }
    let reused = built - jobs.len();
    let measured = parallel_map(&jobs, jobs_at_once(), |job| count_measure(job, runner, common));
    for (job, counted) in jobs.iter().zip(measured) {
        if let Ok(count) = counted {
            kept.insert(job.id.clone(), (job.key.clone(), count));
        }
        by_id.insert(job.id.clone(), counted);
    }
    if !jobs.is_empty() {
        kept_write(&kept_path, &kept)?;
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

/// The hash of what every count depends on beside its executable: this one, which says how to count, valgrind, the
/// runner, the files the benches read and the options gungraun takes from the environment.
fn common_hash(runner: &Path) -> Result<u128, String> {
    let mut hasher = Xxh3::new();
    let xtask = std::env::current_exe().map_err(|error| format!("the xtask executable has no path: {error}"))?;
    hash_part(&mut hasher, &file_bytes(&xtask)?);
    let valgrind = Command::new("valgrind").arg("--version").output();
    let valgrind = valgrind.map_err(|error| format!("valgrind does not start: {error}"))?;
    hash_part(&mut hasher, &valgrind.stdout);
    hash_part(&mut hasher, &file_bytes(runner)?);
    let mut files = Vec::new();
    files_list(Path::new(RUN_TIME_INPUTS), &mut files)?;
    files.sort();
    for file in files {
        hash_part(&mut hasher, file.as_os_str().as_encoded_bytes());
        hash_part(&mut hasher, &file_bytes(&file)?);
    }
    let options: BTreeMap<OsString, OsString> =
        std::env::vars_os().filter(|(name, _)| name.as_encoded_bytes().starts_with(OPTION_PREFIX.as_bytes())).collect();
    for (name, value) in options {
        hash_part(&mut hasher, name.as_encoded_bytes());
        hash_part(&mut hasher, value.as_encoded_bytes());
    }
    Ok(hasher.digest128())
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
/// so none is passed. An executable or input that changed
/// meanwhile is a failure, since the count would be kept under the hash of what it was.
fn count_measure(job: &Job, runner: &Path, common: u128) -> Counted {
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
    let count = summary_json["profiles"]
        .as_array()
        .and_then(|profiles| profiles.iter().find(|profile| profile["tool"] == "Callgrind"))
        .and_then(|profile| profile["data"]["total"]["metrics"]["Ir"]["values"]["new"].as_u64())
        .ok_or_else(|| format!("{} holds no callgrind Ir", summary.display()))?;
    if common_hash(runner)? != common || key(&job.id, job.executable, common)? != job.key {
        return Err(format!("{} changed while it was counted", job.id));
    }
    Ok(count)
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
