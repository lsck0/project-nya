//! The oracle of `engine/oracle/`, `crates/fuzz/src/oracle.rs`, R-191 from P3: every port probe so far runs against
//! its C twin built from its pinned commit by the clang linked in the `nya` `./ci` builds, `$NYA_BIN`, with
//! `-ffp-contract=off` and never `-ffast-math`, each report naming that commit, the interpreter comparing before
//! LLVM; P3's own probe, an arena and a pool, agrees for 100 seeds; and a C head moved past the pins, even one that no
//! longer compiles, leaves every result as it was.

use std::path::{Path, PathBuf};

use fuzz::executors::Executor;
use fuzz::oracle::{OracleOptions, ProbeReport, oracle_run};
use harness::sim::{FileSystem, Platform, ProcessCommand, RealFileSystem};

/// The C nyangine, PROJECT_SPEC, What exists.
const NYANGINE_REPOSITORY: &str = "/home/luca/projects/nyangine";
const PINS_PATH: &str = "engine/oracle/pins.nc";
const BUDGETS_PATH: &str = "benches/budgets.toml";
/// The probes ported so far: P1b's generator core and P3's arena and pool, R-190's table.
const PROBE_FILES: &[&str] = &["src/nyangine-std/math/math_random.c", "src/nyangine-std/base/memory/memory_arena.c"];
/// P3's probe, a data-heavy file: nyangine's arena and the pool beside it.
const ARENA_FILE: &str = "src/nyangine-std/base/memory/memory_arena.c";
const PROBE_SEEDS: u64 = 100;
/// The flag every C twin is built with, R-191, R-013, and the one it is never built with.
const FP_CONTRACT_OFF: &str = "-ffp-contract=off";
const FAST_MATH: &str = "-ffast-math";
/// What the moved head appends to every probed file: a line no C compiler accepts.
const MOVED_HEAD_LINE: &str = "\n#error \"the head moved past the pinned commit\"\n";

fn work_directory(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("oracle").join(name)
}

fn git(platform: &Platform, directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
    let mut words = vec!["-c", "core.hooksPath=/dev/null", "-c", "user.name=oracle", "-c", "user.email=oracle@invalid"];
    words.extend_from_slice(arguments);
    let command = ProcessCommand {
        program: PathBuf::from("git"),
        arguments: words.iter().map(|word| (*word).to_owned()).collect(),
        directory: Some(directory.to_path_buf()),
        environment: vec![("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned())],
    };
    let output = platform.processes.run(&command).map_err(|error| format!("git does not run: {error}"))?;
    if output.code != Some(0) {
        return Err(format!(
            "git {} exited {:?}: {}",
            arguments.join(" "),
            output.code,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

/// The LLVM release `benches/budgets.toml [tools]` pins, which the clang in `nya` is.
fn llvm_pinned() -> String {
    let text = RealFileSystem::new().read(Path::new(BUDGETS_PATH)).expect("benches/budgets.toml reads");
    let budgets: toml::Table = String::from_utf8(text).expect("UTF-8").parse().expect("budgets.toml parses");
    let pinned = budgets.get("tools").and_then(|tools| tools.get("llvm")).and_then(toml::Value::as_str);
    pinned.expect("budgets.toml pins llvm").to_owned()
}

/// The `nya` executable `./ci` builds, `$NYA_BIN`.
fn nya_executable(platform: &Platform) -> PathBuf {
    let nya = platform.environment.variable("NYA_BIN").map(PathBuf::from);
    nya.expect("NYA_BIN names the nya executable ./ci builds")
}

fn oracle_reports(platform: &Platform, repository: &Path, work: &str) -> Vec<ProbeReport> {
    let work = work_directory(work);
    let nya = nya_executable(platform);
    let options = OracleOptions {
        nya: &nya,
        nyangine_repository: repository,
        pins_path: Path::new(PINS_PATH),
        work_directory: &work,
    };
    oracle_run(platform, &options).unwrap_or_else(|error| panic!("the oracle runs: {error}"))
}

/// Holds what every report must: the commit is a full commit of the repository holding the file, the clang is the
/// pinned release linked in `$NYA_BIN`, run with `-ffp-contract=off` and without `-ffast-math`, every seed was
/// compared, and the interpreter ran before LLVM, both agreeing on every seed.
fn report_check(platform: &Platform, repository: &Path, report: &ProbeReport) {
    let file = &report.file;
    let full_commit =
        report.commit.len() == 40 && report.commit.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    assert!(full_commit, "{file} names a full commit: {}", report.commit);
    git(platform, repository, &["cat-file", "-e", &format!("{}:{file}", report.commit)])
        .unwrap_or_else(|error| panic!("{file} exists at its pinned commit {}: {error}", report.commit));
    assert_eq!(report.compiler, nya_executable(platform), "{file}'s twin is built by the clang in $NYA_BIN");
    let arguments = &report.compile_arguments;
    assert!(arguments.iter().any(|argument| argument == FP_CONTRACT_OFF), "{file}: {FP_CONTRACT_OFF} in {arguments:?}");
    assert!(!arguments.iter().any(|argument| argument == FAST_MATH), "{file}: no {FAST_MATH} in {arguments:?}");
    let clang = format!("clang version {}", llvm_pinned());
    assert!(report.clang_version.contains(&clang), "{file}'s twin is built by {clang}: {}", report.clang_version);
    assert_eq!(report.seeds, PROBE_SEEDS, "{file} compares {PROBE_SEEDS} seeds");
    let order: Vec<Executor> = report.executors.iter().map(|executor| executor.executor).collect();
    assert_eq!(order, [Executor::Interpreter, Executor::LlvmO0], "{file}: the interpreter compares before LLVM");
    for executor in &report.executors {
        assert_eq!(
            executor.seeds_disagreeing,
            Vec::<u64>::new(),
            "{file} under {:?} against {}",
            executor.executor,
            report.commit
        );
    }
}

#[test]
fn r191_oracle_runs_every_port_probe_naming_its_c_commit() {
    let platform = Platform::real();
    let repository = Path::new(NYANGINE_REPOSITORY);
    let reports = oracle_reports(&platform, repository, "every_probe");
    let mut files: Vec<&str> = reports.iter().map(|report| report.file.as_str()).collect();
    files.sort_unstable();
    let mut expected = PROBE_FILES.to_vec();
    expected.sort_unstable();
    assert_eq!(files, expected, "one report per probe so far");
    for report in &reports {
        report_check(&platform, repository, report);
    }
}

#[test]
fn r191_arena_and_pool_probe_equals_its_c_twin_for_100_seeds() {
    let platform = Platform::real();
    let repository = Path::new(NYANGINE_REPOSITORY);
    let reports = oracle_reports(&platform, repository, "arena");
    let arena = reports.iter().find(|report| report.file == ARENA_FILE);
    let arena = arena.unwrap_or_else(|| panic!("the oracle runs the probe of {ARENA_FILE}"));
    report_check(&platform, repository, arena);
}

#[test]
fn r191_moved_c_head_leaves_the_oracle_green() {
    let platform = Platform::real();
    let pinned = oracle_reports(&platform, Path::new(NYANGINE_REPOSITORY), "pinned");
    let clone = work_directory("moved_head/nyangine");
    if platform.files.exists(&clone.join(".git/HEAD")) {
        git(&platform, &clone, &["fetch", "--quiet", NYANGINE_REPOSITORY, "HEAD"]).expect("the clone fetches");
        git(&platform, &clone, &["update-ref", "HEAD", "FETCH_HEAD"]).expect("the clone resets");
    } else {
        let parent = clone.parent().expect("the clone has a parent");
        platform.files.write(&parent.join(".keep"), b"").expect("the work directory exists");
        let target = clone.to_string_lossy().into_owned();
        git(&platform, parent, &["clone", "--quiet", "--shared", "--no-checkout", NYANGINE_REPOSITORY, &target])
            .expect("the C repository clones");
    }
    git(&platform, &clone, &["read-tree", "HEAD"]).expect("the index reads HEAD");
    for file in PROBE_FILES {
        let mut text = git(&platform, &clone, &["show", &format!("HEAD:{file}")]).expect("the head holds the file");
        text.extend_from_slice(MOVED_HEAD_LINE.as_bytes());
        let moved = work_directory("moved_head").join("moved.c");
        platform.files.write(&moved, &text).expect("the moved file writes");
        let moved = moved.to_string_lossy().into_owned();
        let blob = git(&platform, &clone, &["hash-object", "-w", &moved]).expect("the moved file hashes");
        let blob = String::from_utf8(blob).expect("a hash is UTF-8").trim().to_owned();
        git(&platform, &clone, &["update-index", "--cacheinfo", &format!("100644,{blob},{file}")]).expect("indexed");
    }
    let tree = git(&platform, &clone, &["write-tree"]).expect("the tree writes");
    let tree = String::from_utf8(tree).expect("a hash is UTF-8").trim().to_owned();
    let commit = git(&platform, &clone, &["commit-tree", &tree, "-p", "HEAD", "-m", "move the head"]).expect("commits");
    let commit = String::from_utf8(commit).expect("a hash is UTF-8").trim().to_owned();
    git(&platform, &clone, &["update-ref", "HEAD", &commit]).expect("the head moves");
    let moved = oracle_reports(&platform, &clone, "moved");
    assert_eq!(moved, pinned, "a moved head changes no report");
    for report in &moved {
        assert_ne!(report.commit, commit, "{} compares against its pin, never the head", report.file);
        report_check(&platform, &clone, report);
    }
}
