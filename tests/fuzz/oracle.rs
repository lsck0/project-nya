//! The oracle of `tests/oracle/`, `crates/fuzz/src/oracle.rs`, R-191 from P3: every port probe so far runs against
//! its C twin built from its pinned commit by the clang linked in the `nya` `cargo xtask ci` builds, `$NYA_BIN`, with
//! `-ffp-contract=off` and never `-ffast-math`, each report naming that commit, the interpreter comparing before
//! LLVM; P3's own probe, an arena and a pool, agrees for 100 seeds; and a C head moved past the pins, even one that no
//! longer compiles, leaves every result as it was.
//!
//! P6's harness column, through the oracles of `crates/fuzz/src/oracle.rs`: the exhaustiveness differential against
//! the brute-force enumerator, generic switches included, R-046, through `cli::run`'s `nya check` on the simulated
//! platform; the return-type overload fuzzer against P2's brute-force resolver, R-186, R-282, and the property over
//! `std` that `a == b` implies equal hashes for every induced and attached pair, R-226, R-237, R-239, R-030, both
//! running their programs through `$NYA_BIN run`, since `nya run` executes a program out of process.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::checkout::std_write;
use fuzz::executors::Executor;
use fuzz::oracle::{
    Arm, Candidate, Coverage, Equality, OracleOptions, OverloadNode, OverloadSet, Pattern, PatternId, ProbeReport,
    Resolution, Switch, SwitchShape, SwitchType, SwitchTypeId, Variant, hash_forms, hash_program_generate, oracle_run,
    overload_generate, overload_resolve, switch_enumerate, switch_generate,
};
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, RealFileSystem, Seed, SeededTest, SimulatedConsole,
    SimulatedEnvironment, seeded_run,
};
use serde_json::Value;

/// The C nyangine, PROJECT_SPEC, What exists.
const NYANGINE_REPOSITORY: &str = "/home/luca/projects/nyangine";
const PINS_PATH: &str = "tests/oracle/pins.nc";
const BUDGETS_PATH: &str = "benches/budgets.toml";
/// The probes ported so far, R-190's table: P5's generator core and P3's arena and pool.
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

/// The `nya` executable `cargo xtask ci` builds, `$NYA_BIN`.
fn nya_executable(platform: &Platform) -> PathBuf {
    let nya = platform.environment.variable("NYA_BIN").map(PathBuf::from);
    nya.expect("NYA_BIN names the nya executable cargo xtask ci builds")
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

// ------------------------------------------------------------------------------------------- P6's harness column

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const SOURCE_PATH: &str = "/project/main.nl";
const NYA_BIN: &str = "NYA_BIN";
const PROGRAM_DIRECTORY: &str = "target/fuzz/programs";

/// The differentials' seed budgets, each case checked or run once.
const SWITCH_SEEDS: u64 = 10_000;
const OVERLOAD_SEEDS: u64 = 10_000;
const HASH_SEEDS: u64 = 1_000;
/// The seeds a generator's reach is measured over.
const REACH_SEEDS: u64 = 1_000;

// ---------------------------------------------------------------------------------------------------------- platform

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`.
pub fn platform_with_std(seed: Seed) -> Platform {
    let platform = Platform::simulated(seed, Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform
}

/// What one `nya <command> <source> -format json` gave: its exit code, `None` when a signal ended it, its error
/// diagnostics and the program's standard output, every `output` event of stream `stdout` joined.
struct Run {
    code: Option<i32>,
    errors: Vec<Value>,
    stdout: String,
}

/// The events of `-format json` output, R-336: every line one JSON event, the last one `summary`.
fn run_read(code: Option<i32>, output: &[u8]) -> Result<Run, String> {
    let text = String::from_utf8_lossy(output);
    let mut events = Vec::new();
    for line in text.lines() {
        let event: Value =
            serde_json::from_str(line).map_err(|error| format!("a line that is no JSON event, {error}: {line}"))?;
        events.push(event);
    }
    if events.last().map(|event| &event["event"]) != Some(&Value::from("summary")) {
        return Err(format!("the output does not end in a `summary` event:\n{text}"));
    }
    let errors =
        events.iter().filter(|event| event["event"] == "diagnostic" && event["severity"] == "error").cloned().collect();
    let stdout = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    Ok(Run { code, errors, stdout })
}

/// `nya check SOURCE_PATH -format json` over `source` through `cli::run` on `platform`.
fn check_run(platform: &Platform, source: &str) -> Result<Run, String> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["check", SOURCE_PATH, "-format", "json"].map(str::to_owned), &platform);
    run_read(Some(i32::from(code)), &console.output()).map_err(|error| format!("{error}\n{source}"))
}

/// `$NYA_BIN run target/fuzz/programs/<name>/main.nl -format json` over `source` on the real platform: the program
/// runs out of process, as `nya run` executes it.
fn program_run(name: &str, source: &str) -> Result<Run, String> {
    let platform = Platform::real();
    let nya = platform
        .environment
        .variable(NYA_BIN)
        .unwrap_or_else(|| panic!("{NYA_BIN} names the nya executable, which cargo xtask ci builds before the tests"));
    let path = Path::new(PROGRAM_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let arguments = ["run", &path.to_string_lossy(), "-format", "json"].map(str::to_owned).to_vec();
    let output = platform
        .processes
        .run(&crate::process::core_limited(&ProcessCommand {
            program: nya.into(),
            arguments,
            directory: None,
            environment: Vec::new(),
        }))
        .expect("nya runs");
    run_read(output.code, &output.stdout).map_err(|error| format!("{error}\n{source}"))
}

/// The line of a diagnostic's primary span.
fn primary_line(diagnostic: &Value) -> Option<u64> {
    let spans = diagnostic["spans"].as_array()?;
    spans.iter().find(|span| span["primary"] == true)?["line"].as_u64()
}

// ---------------------------------------------------------------------------------------------------- exhaustiveness

/// The diagnostic codes of the two coverage errors, R-046: a value no arm covers and an arm no value reaches. The
/// spec allocates codes in order of first use, R-145, so the gate reads each off a hand-written switch holding only
/// that error, and every switch's errors then carry the code of their kind.
struct CoverageCodes {
    missing: String,
    unreachable: String,
}

/// The one error's code `nya check` gives `source`, its primary span on `line`.
fn single_error_code(platform: &Platform, source: &str, line: u32) -> Result<String, String> {
    let run = check_run(platform, source)?;
    match run.errors.as_slice() {
        [error] if run.code == Some(1) && primary_line(error) == Some(u64::from(line)) => {
            error["code"].as_str().map(str::to_owned).ok_or_else(|| format!("an error without a code: {error}"))
        }
        errors => Err(format!("one error at line {line}, not exit {:?} with {errors:?}\n{source}", run.code)),
    }
}

/// The codes, read off the hand-written switches `a closed enum missing its last value` and `a ``case _`` after both
/// booleans`, which differ.
fn coverage_codes(platform: &Platform) -> CoverageCodes {
    let cases = hand_switches();
    let probe = |name: &str| cases.iter().find(|case| case.name == name).expect("the probe is a hand-written switch");
    let missing_probe = probe("a closed enum missing its last value");
    let (switch_line, _) = switch_lines(&missing_probe.source);
    let missing = single_error_code(platform, &missing_probe.source, switch_line).expect("the missing value's error");
    let unreachable_probe = probe("a `case _` after both booleans");
    let (_, arm_lines) = switch_lines(&unreachable_probe.source);
    let unreachable =
        single_error_code(platform, &unreachable_probe.source, arm_lines[2]).expect("the dead arm's error");
    assert_ne!(missing, unreachable, "a value no arm covers and an arm no value reaches are two errors");
    CoverageCodes { missing, unreachable }
}

/// `nya check` agrees with a verdict: exit 1 with one error per unreachable arm at its `case` line and one at the
/// `switch` line when a value is missing, each carrying its kind's code, the `switch` error naming the missing value
/// as a pattern in its message, a note or a label; or exit 0 with no error.
fn checker_agrees(
    platform: &Platform,
    source: &str,
    coverage: &Coverage,
    (switch_line, arm_lines): (u32, &[u32]),
    codes: &CoverageCodes,
) -> Result<(), String> {
    let run = check_run(platform, source)?;
    let mut expected: Vec<(u64, &str)> = coverage
        .unreachable
        .iter()
        .map(|&arm| (u64::from(arm_lines[arm as usize]), codes.unreachable.as_str()))
        .collect();
    if coverage.missing.is_some() {
        expected.push((u64::from(switch_line), codes.missing.as_str()));
    }
    expected.sort_unstable();
    let mut found: Vec<(u64, &str)> = run
        .errors
        .iter()
        .map(|error| (primary_line(error).unwrap_or(0), error["code"].as_str().unwrap_or("")))
        .collect();
    found.sort_unstable();
    let named = coverage.missing.as_ref().is_none_or(|pattern| {
        run.errors
            .iter()
            .filter(|error| primary_line(error) == Some(u64::from(switch_line)))
            .any(|error| diagnostic_texts(error).iter().any(|text| names_whole(text, pattern)))
    });
    let code_expected = Some(if expected.is_empty() { 0 } else { 1 });
    if run.code != code_expected || found != expected || !named {
        return Err(format!(
            "the enumerator gives (line, code) {expected:?}, missing {:?}; the checker exits {:?} with {:?}\n{source}",
            coverage.missing, run.code, run.errors
        ));
    }
    Ok(())
}

/// A switch model under construction.
#[derive(Default)]
struct Model {
    types: Vec<SwitchType>,
    patterns: Vec<Pattern>,
}

impl Model {
    fn type_add(&mut self, switch_type: SwitchType) -> SwitchTypeId {
        self.types.push(switch_type);
        SwitchTypeId(self.types.len() as u32 - 1)
    }

    fn pattern(&mut self, pattern: Pattern) -> PatternId {
        self.patterns.push(pattern);
        PatternId(self.patterns.len() as u32 - 1)
    }

    fn name(&mut self, name: &str) -> PatternId {
        self.pattern(Pattern::Name(name.to_owned()))
    }

    fn variant(&mut self, name: &str, payload: PatternId) -> PatternId {
        self.pattern(Pattern::Variant { name: name.to_owned(), payload })
    }

    fn integer_range(&mut self, start: u64, end: u64, inclusive: bool) -> PatternId {
        self.pattern(Pattern::IntegerRange { start, end, inclusive })
    }

    fn union(&mut self, name: &str, variants: &[(&str, Option<SwitchTypeId>)]) -> SwitchTypeId {
        let variants =
            variants.iter().map(|(name, payload)| Variant { name: (*name).to_owned(), payload: *payload }).collect();
        self.type_add(SwitchType::Union { name: name.to_owned(), variants })
    }

    /// The switch over `scrutinee` whose arms are each a list of alternatives and whether it has a guard.
    fn switch(self, scrutinee: SwitchTypeId, arms: Vec<(Vec<PatternId>, bool)>) -> Switch {
        let arms = arms.into_iter().map(|(alternatives, guarded)| Arm { alternatives, guarded }).collect();
        Switch { types: self.types, patterns: self.patterns, scrutinee, arms }
    }
}

/// A hand-written switch: its complete program, its model and the enumerator's verdict on it.
struct HandSwitch {
    name: &'static str,
    source: String,
    switch: Switch,
    coverage: Coverage,
}

/// The line of the program's `switch` and of each `case`, 1-based.
fn switch_lines(source: &str) -> (u32, Vec<u32>) {
    let mut switch_line = 0;
    let mut arm_lines = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let number = index as u32 + 1;
        if line.contains("switch ") {
            switch_line = number;
        }
        if line.trim_start().starts_with("case ") {
            arm_lines.push(number);
        }
    }
    (switch_line, arm_lines)
}

fn covered() -> Coverage {
    Coverage { missing: None, unreachable: Vec::new() }
}

fn missing(value: &str) -> Coverage {
    Coverage { missing: Some(value.to_owned()), unreachable: Vec::new() }
}

fn unreachable(arms: &[u32]) -> Coverage {
    Coverage { missing: None, unreachable: arms.to_vec() }
}

const SIGNAL: &str = "const Signal := union {
    off;
    on: b8;
};
";

fn signal(model: &mut Model) -> SwitchTypeId {
    let flag = model.type_add(SwitchType::Bool);
    model.union("Signal", &[("off", None), ("on", Some(flag))])
}

/// `Maybe(T)` at its definition, its `just` payload the body's `$T`.
fn maybe(model: &mut Model) -> SwitchTypeId {
    let parameter = model.type_add(SwitchType::Parameter("T".to_owned()));
    model.union("Maybe", &[("nothing", None), ("just", Some(parameter))])
}

/// A program over `Maybe(T)`: `classify` holding the switch over the given arms, `main` the given instances.
fn maybe_program(arms: &str, instances: &str) -> String {
    format!(
        "scope main;

const Maybe := union(T: type) {{
    nothing;
    just: T;
}};

const classify := fn(maybe: Maybe($T)) -> u32 {{
    return switch maybe {{
{arms}    }};
}};

const main := fn() {{
{instances}}};
"
    )
}

const MAYBE_BOTH_INSTANCES: &str = "    let small: Maybe(u8) = .just(3);
    let never: Maybe(noreturn) = .nothing;
    let first := classify(small);
    let second := classify(never);
";

/// `.key(.{ field = value, ... })`, with `..` when `rest`.
fn key_arm(model: &mut Model, fields: &[(&str, bool)], rest: bool) -> (Vec<PatternId>, bool) {
    let fields =
        fields.iter().map(|(field, value)| ((*field).to_owned(), model.pattern(Pattern::Bool(*value)))).collect();
    let payload = model.pattern(Pattern::Struct { fields, rest });
    (vec![model.variant("key", payload)], false)
}

fn hand_switches() -> Vec<HandSwitch> {
    let mut cases = Vec::new();

    let mut model = Model::default();
    let values = ["north", "east", "south", "west"].map(str::to_owned).to_vec();
    let direction = model.type_add(SwitchType::Enum { name: "Direction".to_owned(), values });
    let arms = ["north", "east", "south"].map(|value| (vec![model.name(value)], false)).to_vec();
    cases.push(HandSwitch {
        name: "a closed enum missing its last value",
        source: "scope main;

const Direction := enum {
    north;
    east;
    south;
    west;
};

const classify := fn(direction: Direction) -> u32 {
    return switch direction {
        case .north: { 0 };
        case .east: { 1 };
        case .south: { 2 };
    };
};
"
        .to_owned(),
        switch: model.switch(direction, arms),
        coverage: missing(".west"),
    });

    let mut model = Model::default();
    let flag = model.type_add(SwitchType::Bool);
    let arms = vec![
        (vec![model.pattern(Pattern::Bool(true))], false),
        (vec![model.pattern(Pattern::Bool(false))], false),
        (vec![model.pattern(Pattern::Wildcard)], false),
    ];
    cases.push(HandSwitch {
        name: "a `case _` after both booleans",
        source: "scope main;

const classify := fn(flag: b8) -> u32 {
    return switch flag {
        case true: { 0 };
        case false: { 1 };
        case _: { 2 };
    };
};
"
        .to_owned(),
        switch: model.switch(flag, arms),
        coverage: unreachable(&[2]),
    });

    let mut model = Model::default();
    let scrutinee = signal(&mut model);
    let (on_true, on_false) = (model.pattern(Pattern::Bool(true)), model.pattern(Pattern::Bool(false)));
    let arms = vec![
        (vec![model.variant("on", on_true)], true),
        (vec![model.variant("on", on_false)], false),
        (vec![model.name("off")], false),
    ];
    cases.push(HandSwitch {
        name: "a guarded arm covers nothing",
        source: format!(
            "scope main;

{SIGNAL}
const classify := fn(signal: Signal, strict: b8) -> u32 {{
    return switch signal {{
        case .on(true) if strict: {{ 0 }};
        case .on(false): {{ 1 }};
        case .off: {{ 2 }};
    }};
}};
"
        ),
        switch: model.switch(scrutinee, arms),
        coverage: missing(".on(true)"),
    });

    let mut model = Model::default();
    let flag = model.type_add(SwitchType::Bool);
    let both = model.type_add(SwitchType::Tuple(vec![flag, flag]));
    let scrutinee = model.union("Pair", &[("both", Some(both)), ("neither", None)]);
    let (first_true, rest) = (model.pattern(Pattern::Bool(true)), model.pattern(Pattern::Wildcard));
    let first = model.pattern(Pattern::Tuple(vec![first_true, rest]));
    let (any, second_true) = (model.pattern(Pattern::Wildcard), model.pattern(Pattern::Bool(true)));
    let second = model.pattern(Pattern::Tuple(vec![any, second_true]));
    let arms = vec![
        (vec![model.variant("both", first)], false),
        (vec![model.variant("both", second)], false),
        (vec![model.name("neither")], false),
    ];
    cases.push(HandSwitch {
        name: "a tuple payload missing one combination",
        source: "scope main;

const Pair := union {
    both: (b8, b8);
    neither;
};

const classify := fn(pair: Pair) -> u32 {
    return switch pair {
        case .both((true, _)): { 0 };
        case .both((_, true)): { 1 };
        case .neither: { 2 };
    };
};
"
        .to_owned(),
        switch: model.switch(scrutinee, arms),
        coverage: missing(".both((false, false))"),
    });

    let mut model = Model::default();
    let scrutinee = signal(&mut model);
    let any = model.pattern(Pattern::Wildcard);
    let arms = vec![
        (vec![model.name("off"), model.variant("on", any)], false),
        (vec![model.pattern(Pattern::Wildcard)], false),
    ];
    cases.push(HandSwitch {
        name: "a `case _` over a union its alternatives already cover",
        source: format!(
            "scope main;

{SIGNAL}
const classify := fn(signal: Signal) -> u32 {{
    return switch signal {{
        case .off, .on(_): {{ 0 }};
        case _: {{ 1 }};
    }};
}};
"
        ),
        switch: model.switch(scrutinee, arms),
        coverage: unreachable(&[1]),
    });

    let mut model = Model::default();
    let flag = model.type_add(SwitchType::Bool);
    let fields = vec![("down".to_owned(), flag), ("repeat".to_owned(), flag)];
    let key = model.type_add(SwitchType::Struct { name: None, fields });
    let scrutinee = model.union("Event", &[("key", Some(key)), ("quit", None)]);
    let arms = vec![
        key_arm(&mut model, &[("down", true)], true),
        key_arm(&mut model, &[("down", false), ("repeat", true)], false),
        key_arm(&mut model, &[("down", false), ("repeat", false)], false),
        (vec![model.name("quit")], false),
        key_arm(&mut model, &[("repeat", true)], true),
    ];
    cases.push(HandSwitch {
        name: "an anonymous struct payload covered field by field, then a late arm",
        source: "scope main;

const Event := union {
    key: struct { down: b8; repeat: b8; };
    quit;
};

const classify := fn(event: Event) -> u32 {
    return switch event {
        case .key(.{ down = true, .. }): { 0 };
        case .key(.{ down = false, repeat = true }): { 1 };
        case .key(.{ down = false, repeat = false }): { 2 };
        case .quit: { 3 };
        case .key(.{ repeat = true, .. }): { 4 };
    };
};
"
        .to_owned(),
        switch: model.switch(scrutinee, arms),
        coverage: unreachable(&[4]),
    });

    let mut model = Model::default();
    let flag = model.type_add(SwitchType::Bool);
    let never = model.type_add(SwitchType::Noreturn);
    let scrutinee = model.union("Outcome", &[("done", Some(flag)), ("never", Some(never))]);
    let (done_true, done_false) = (model.pattern(Pattern::Bool(true)), model.pattern(Pattern::Bool(false)));
    let arms = vec![(vec![model.variant("done", done_true)], false), (vec![model.variant("done", done_false)], false)];
    cases.push(HandSwitch {
        name: "a `noreturn` payload needs no arm",
        source: "scope main;

const Outcome := union {
    done: b8;
    never: noreturn;
};

const classify := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(true): { 0 };
        case .done(false): { 1 };
    };
};
"
        .to_owned(),
        switch: model.switch(scrutinee, arms),
        coverage: covered(),
    });

    let mut model = Model::default();
    let wrapped = signal(&mut model);
    let scrutinee = model.union("Wrapper", &[("inner", Some(wrapped)), ("empty", None)]);
    let any = model.pattern(Pattern::Wildcard);
    let (on, off) = (model.variant("on", any), model.name("off"));
    let arms = vec![
        (vec![model.variant("inner", on)], false),
        (vec![model.variant("inner", off)], false),
        (vec![model.name("empty")], false),
    ];
    cases.push(HandSwitch {
        name: "a union nested in a union, covered through nested patterns",
        source: format!(
            "scope main;

{SIGNAL}
const Wrapper := union {{
    inner: Signal;
    empty;
}};

const classify := fn(wrapper: Wrapper) -> u32 {{
    return switch wrapper {{
        case .inner(.on(_)): {{ 0 }};
        case .inner(.off): {{ 1 }};
        case .empty: {{ 2 }};
    }};
}};
"
        ),
        switch: model.switch(scrutinee, arms),
        coverage: covered(),
    });

    let mut model = Model::default();
    let scrutinee = maybe(&mut model);
    let any = model.pattern(Pattern::Wildcard);
    let arms = vec![(vec![model.variant("just", any)], false), (vec![model.name("nothing")], false)];
    cases.push(HandSwitch {
        name: "a generic switch whose `just` arm is dead at its `noreturn` instance",
        source: maybe_program("        case .just(_): { 0 };\n        case .nothing: { 1 };\n", MAYBE_BOTH_INSTANCES),
        switch: model.switch(scrutinee, arms),
        coverage: covered(),
    });

    let mut model = Model::default();
    let scrutinee = maybe(&mut model);
    let (first, second) = (model.pattern(Pattern::Wildcard), model.pattern(Pattern::Wildcard));
    let arms = vec![
        (vec![model.variant("just", first)], false),
        (vec![model.name("nothing")], false),
        (vec![model.variant("just", second)], false),
    ];
    cases.push(HandSwitch {
        name: "a generic switch repeating an arm at its definition",
        source: maybe_program(
            "        case .just(_): { 0 };\n        case .nothing: { 1 };\n        case .just(_): { 2 };\n",
            MAYBE_BOTH_INSTANCES,
        ),
        switch: model.switch(scrutinee, arms),
        coverage: unreachable(&[2]),
    });

    let mut model = Model::default();
    let scrutinee = maybe(&mut model);
    let arms = vec![(vec![model.name("nothing")], false)];
    cases.push(HandSwitch {
        name: "a generic switch missing `just`, judged at its definition though its one instance is `noreturn`",
        source: maybe_program(
            "        case .nothing: { 0 };\n",
            "    let never: Maybe(noreturn) = .nothing;\n    let only := classify(never);\n",
        ),
        switch: model.switch(scrutinee, arms),
        coverage: missing(".just(_)"),
    });

    let mut model = Model::default();
    let values = ["low", "high"].map(str::to_owned).to_vec();
    let level = model.type_add(SwitchType::OpenEnum { name: "Level".to_owned(), backing: "u8".to_owned(), values });
    let mut arms: Vec<_> = ["low", "high", "low"].map(|value| (vec![model.name(value)], false)).to_vec();
    arms.push((vec![model.pattern(Pattern::Wildcard)], false));
    cases.push(HandSwitch {
        name: "an open enum repeating a value before its `case _`",
        source: "scope main;

const Level := enum open u8 {
    low;
    high;
};

const classify := fn(level: Level) -> u32 {
    return switch level {
        case .low: { 0 };
        case .high: { 1 };
        case .low: { 2 };
        case _: { 3 };
    };
};
"
        .to_owned(),
        switch: model.switch(level, arms),
        coverage: unreachable(&[2]),
    });

    let mut model = Model::default();
    let byte = model.type_add(SwitchType::U8);
    let arms = vec![
        (vec![model.integer_range(0, 127, true)], false),
        (vec![model.integer_range(128, 255, true)], false),
        (vec![model.pattern(Pattern::Wildcard)], false),
    ];
    cases.push(HandSwitch {
        name: "a `u8` whose ranges cover every value still ends in its required `case _`",
        source: "scope main;

const classify := fn(byte: u8) -> u32 {
    return switch byte {
        case 0..=127: { 0 };
        case 128..=255: { 1 };
        case _: { 2 };
    };
};
"
        .to_owned(),
        switch: model.switch(byte, arms),
        coverage: covered(),
    });

    let mut model = Model::default();
    let byte = model.type_add(SwitchType::U8);
    let arms = vec![
        (vec![model.integer_range(0, 10, false)], false),
        (vec![model.pattern(Pattern::Integer(9))], false),
        (vec![model.pattern(Pattern::Integer(10))], false),
        (vec![model.pattern(Pattern::Wildcard)], false),
    ];
    cases.push(HandSwitch {
        name: "a `u8` literal inside an earlier exclusive range, the end outside it",
        source: "scope main;

const classify := fn(byte: u8) -> u32 {
    return switch byte {
        case 0..10: { 0 };
        case 9: { 1 };
        case 10: { 2 };
        case _: { 3 };
    };
};
"
        .to_owned(),
        switch: model.switch(byte, arms),
        coverage: unreachable(&[1]),
    });

    let mut model = Model::default();
    let letter = model.type_add(SwitchType::Char);
    let arms = vec![
        (vec![model.pattern(Pattern::CharRange { start: 'a', end: 'z', inclusive: true })], false),
        (vec![model.pattern(Pattern::Char('q'))], false),
        (vec![model.pattern(Pattern::Char('A'))], false),
        (vec![model.pattern(Pattern::Wildcard)], false),
    ];
    cases.push(HandSwitch {
        name: "a `char` inside an earlier range",
        source: "scope main;

const classify := fn(letter: char) -> u32 {
    return switch letter {
        case 'a'..='z': { 0 };
        case 'q': { 1 };
        case 'A': { 2 };
        case _: { 3 };
    };
};
"
        .to_owned(),
        switch: model.switch(letter, arms),
        coverage: unreachable(&[1]),
    });

    let mut model = Model::default();
    let word = model.type_add(SwitchType::String);
    let mut arms: Vec<_> =
        ["north", "south", "north"].map(|text| (vec![model.pattern(Pattern::String(text.to_owned()))], false)).to_vec();
    arms.push((vec![model.pattern(Pattern::Wildcard)], false));
    cases.push(HandSwitch {
        name: "a `String` repeating a literal",
        source: "scope main;

const classify := fn(word: String) -> u32 {
    return switch word {
        case \"north\": { 0 };
        case \"south\": { 1 };
        case \"north\": { 2 };
        case _: { 3 };
    };
};
"
        .to_owned(),
        switch: model.switch(word, arms),
        coverage: unreachable(&[2]),
    });

    let mut model = Model::default();
    let flag = model.type_add(SwitchType::Bool);
    let both = model.type_add(SwitchType::Tuple(vec![flag, flag]));
    let scrutinee = model.union("Pair", &[("both", Some(both)), ("neither", None)]);
    let (first_false, second_false) = (model.pattern(Pattern::Bool(false)), model.pattern(Pattern::Bool(false)));
    let only = model.pattern(Pattern::Tuple(vec![first_false, second_false]));
    let arms = vec![(vec![model.variant("both", only)], false), (vec![model.name("neither")], false)];
    cases.push(HandSwitch {
        name: "a tuple's first missing value has its first part varying slowest",
        source: "scope main;

const Pair := union {
    both: (b8, b8);
    neither;
};

const classify := fn(pair: Pair) -> u32 {
    return switch pair {
        case .both((false, false)): { 0 };
        case .neither: { 1 };
    };
};
"
        .to_owned(),
        switch: model.switch(scrutinee, arms),
        coverage: missing(".both((false, true))"),
    });

    let mut model = Model::default();
    let text = model.type_add(SwitchType::String);
    let scrutinee = model.union("Token", &[("text", Some(text)), ("end", None)]);
    let literal = model.pattern(Pattern::String("a".to_owned()));
    let arms = vec![(vec![model.variant("text", literal)], false), (vec![model.name("end")], false)];
    cases.push(HandSwitch {
        name: "a `String` payload only one literal covers misses the value none names, written `_`",
        source: "scope main;

const Token := union {
    text: String;
    end;
};

const classify := fn(token: Token) -> u32 {
    return switch token {
        case .text(\"a\"): { 0 };
        case .end: { 1 };
    };
};
"
        .to_owned(),
        switch: model.switch(scrutinee, arms),
        coverage: missing(".text(_)"),
    });

    cases
}

#[test]
fn r046_enumerator_answers_hand_written_switches() {
    let mut failures = Vec::new();
    for case in hand_switches() {
        let coverage = switch_enumerate(&case.switch);
        if coverage != case.coverage {
            failures.push(format!("{}: the enumerator gives {coverage:?}, not {:?}", case.name, case.coverage));
        }
    }
    assert!(failures.is_empty(), "verdicts off their goldens:\n{}", failures.join("\n"));
}

#[test]
fn r046_checker_agrees_with_enumerator_on_hand_written_switches() {
    let platform = platform_with_std(Seed(0));
    let codes = coverage_codes(&platform);
    let mut failures = Vec::new();
    for case in hand_switches() {
        let (switch_line, arm_lines) = switch_lines(&case.source);
        assert_eq!(arm_lines.len(), case.switch.arms.len(), "{}: one `case` line per arm", case.name);
        let lines = (switch_line, arm_lines.as_slice());
        if let Err(failure) = checker_agrees(&platform, &case.source, &case.coverage, lines, &codes) {
            failures.push(format!("{}: {failure}", case.name));
        }
    }
    assert!(failures.is_empty(), "the checker disagrees:\n{}", failures.join("\n"));
}

fn switch_differential(shape: SwitchShape, name: &'static str) {
    let platform = platform_with_std(Seed(0));
    let codes = coverage_codes(&platform);
    let test = SeededTest::new("fuzz", name, SWITCH_SEEDS);
    seeded_run(&test, |seed| {
        let generated = switch_generate(seed, shape);
        if generated.arm_lines.len() != generated.switch.arms.len() {
            return Err(format!("{} arm lines for {} arms", generated.arm_lines.len(), generated.switch.arms.len()));
        }
        let coverage = switch_enumerate(&generated.switch);
        let lines = (generated.switch_line, generated.arm_lines.as_slice());
        checker_agrees(&platform, &generated.source, &coverage, lines, &codes)
    });
}

#[test]
fn r046_exhaustiveness_differential_over_concrete_switches() {
    switch_differential(SwitchShape::Concrete, "oracle::r046_exhaustiveness_differential_over_concrete_switches");
}

#[test]
fn r046_exhaustiveness_differential_over_generic_switches() {
    switch_differential(SwitchShape::Generic, "oracle::r046_exhaustiveness_differential_over_generic_switches");
}

/// The forms a switch reaches: its scrutinee's, its payloads', its patterns', its arms', its verdict's and, for a
/// generic one, its instances'.
fn switch_forms(generated: &fuzz::oracle::GeneratedSwitch, coverage: &Coverage, forms: &mut BTreeSet<&'static str>) {
    let switch = &generated.switch;
    let (scrutinee, open) = match switch.types[switch.scrutinee.0 as usize] {
        SwitchType::Bool => ("scrutinee b8", false),
        SwitchType::Enum { .. } => ("scrutinee enum", false),
        SwitchType::Union { .. } => ("scrutinee union", false),
        SwitchType::OpenEnum { .. } => ("scrutinee open enum", true),
        SwitchType::U8 => ("scrutinee u8", true),
        SwitchType::Char => ("scrutinee char", true),
        SwitchType::String => ("scrutinee String", true),
        _ => ("scrutinee of another type", false),
    };
    forms.insert(scrutinee);
    if open {
        // R-046: over an open scrutinee the switch ends in exactly one `case _`, required and never an error.
        let wildcard = |pattern: &PatternId| switch.patterns[pattern.0 as usize] == Pattern::Wildcard;
        let lone_wildcard = |arm: &Arm| !arm.guarded && matches!(arm.alternatives.as_slice(), [only] if wildcard(only));
        let wildcards = switch.arms.iter().filter(|arm| lone_wildcard(arm)).count();
        let last = switch.arms.len() as u32 - 1;
        forms.insert(match switch.arms.last() {
            Some(arm) if lone_wildcard(arm) && wildcards == 1 => "open switch ending in its one case _",
            _ => "open switch not ending in exactly one case _",
        });
        if coverage.unreachable.contains(&last) {
            forms.insert("open switch whose required case _ is an error");
        }
        if coverage.missing.is_some() {
            forms.insert("open switch missing a value");
        }
        if !coverage.unreachable.is_empty() {
            forms.insert("open switch with an unreachable arm");
        }
    }
    for switch_type in &switch.types {
        forms.insert(match switch_type {
            SwitchType::Bool => "type b8",
            SwitchType::Enum { .. } => "type enum",
            SwitchType::OpenEnum { .. } => "type open enum",
            SwitchType::U8 => "type u8",
            SwitchType::Char => "type char",
            SwitchType::String => "type String",
            SwitchType::Union { .. } => "type union",
            SwitchType::Tuple(_) => "type tuple",
            SwitchType::Struct { name: None, .. } => "type anonymous struct",
            SwitchType::Struct { name: Some(_), .. } => "type struct",
            SwitchType::Parameter(_) => "type parameter",
            SwitchType::Noreturn => "type noreturn",
        });
    }
    for pattern in &switch.patterns {
        forms.insert(match pattern {
            Pattern::Wildcard => "pattern _",
            Pattern::Binding(_) => "pattern binding",
            Pattern::Bool(_) => "pattern boolean",
            Pattern::Integer(_) => "pattern integer",
            Pattern::Char(_) => "pattern char",
            Pattern::String(_) => "pattern string",
            Pattern::IntegerRange { inclusive: true, .. } => "pattern integer range ..=",
            Pattern::IntegerRange { inclusive: false, .. } => "pattern integer range ..",
            Pattern::CharRange { .. } => "pattern char range",
            Pattern::Name(_) => "pattern .name",
            Pattern::Variant { .. } => "pattern .variant(pattern)",
            Pattern::Tuple(_) => "pattern tuple",
            Pattern::Struct { rest: true, .. } => "pattern struct with ..",
            Pattern::Struct { rest: false, .. } => "pattern struct",
        });
    }
    for arm in &switch.arms {
        if arm.alternatives.len() > 1 {
            forms.insert("arm with alternatives");
        }
        if arm.guarded {
            forms.insert("arm with guard");
        }
    }
    forms.insert(match (&coverage.missing, coverage.unreachable.is_empty()) {
        (None, true) => "verdict covered",
        (Some(_), true) => "verdict missing",
        (None, false) => "verdict unreachable",
        (Some(_), false) => "verdict missing and unreachable",
    });
    for instance in &generated.instances {
        forms.insert(match instance {
            SwitchType::Noreturn => "instance noreturn",
            _ => "instance inhabited",
        });
    }
}

#[test]
fn r046_generated_switches_reach_every_form() {
    let mut concrete = BTreeSet::new();
    let mut generic = BTreeSet::new();
    for seed in 0..REACH_SEEDS {
        for (shape, forms) in [(SwitchShape::Concrete, &mut concrete), (SwitchShape::Generic, &mut generic)] {
            let generated = switch_generate(Seed(seed), shape);
            let coverage = switch_enumerate(&generated.switch);
            switch_forms(&generated, &coverage, forms);
        }
    }
    let concrete_expected: BTreeSet<&str> = [
        "scrutinee b8",
        "scrutinee enum",
        "scrutinee union",
        "scrutinee open enum",
        "scrutinee u8",
        "scrutinee char",
        "scrutinee String",
        "open switch ending in its one case _",
        "open switch with an unreachable arm",
        "type b8",
        "type enum",
        "type open enum",
        "type u8",
        "type char",
        "type String",
        "type union",
        "type tuple",
        "type anonymous struct",
        "type struct",
        "type noreturn",
        "pattern _",
        "pattern binding",
        "pattern boolean",
        "pattern integer",
        "pattern char",
        "pattern string",
        "pattern integer range ..=",
        "pattern integer range ..",
        "pattern char range",
        "pattern .name",
        "pattern .variant(pattern)",
        "pattern tuple",
        "pattern struct with ..",
        "pattern struct",
        "arm with alternatives",
        "arm with guard",
        "verdict covered",
        "verdict missing",
        "verdict unreachable",
        "verdict missing and unreachable",
    ]
    .into();
    assert_eq!(concrete, concrete_expected, "the concrete switches' forms over {REACH_SEEDS} seeds");
    let generic_needed =
        ["scrutinee union", "type parameter", "instance noreturn", "instance inhabited", "verdict covered"];
    let generic_missing: Vec<&str> = generic_needed.into_iter().filter(|form| !generic.contains(form)).collect();
    assert_eq!(
        generic_missing,
        Vec::<&str>::new(),
        "the generic switches' forms over {REACH_SEEDS} seeds: {generic:?}"
    );
    let verdicts = ["verdict missing", "verdict unreachable"];
    assert!(verdicts.iter().any(|verdict| generic.contains(verdict)), "a generic switch with an error: {generic:?}");
    let scrutinees: Vec<&&str> = generic.iter().filter(|form| form.starts_with("scrutinee")).collect();
    assert_eq!(scrutinees, vec![&"scrutinee union"], "a generic switch is over a generic union");
}

// ------------------------------------------------------------------------------------------- return-type overloads

/// A hand-written candidate declared in `main`, its error text that of `Candidate::display`: the hand cases' named
/// types are capitalized and declared in `main`, their scalars lowercase and core.
fn candidate(label: &str, name: &str, parameters: &[(&str, &str)], result: &str) -> Candidate {
    let type_display =
        |text: &str| if text.starts_with(char::is_uppercase) { format!("main.{text}") } else { text.to_owned() };
    let shown: Vec<String> =
        parameters.iter().map(|(name, type_text)| format!("{name}: {}", type_display(type_text))).collect();
    let display = format!("main.{name}: fn({}) -> {}", shown.join(", "), type_display(result));
    let parameters = parameters.iter().map(|(name, type_text)| ((*name).to_owned(), (*type_text).to_owned())).collect();
    Candidate { label: label.to_owned(), name: name.to_owned(), parameters, result: result.to_owned(), display }
}

fn call(name: &str, arguments: &[u32]) -> OverloadNode {
    OverloadNode::Call { name: name.to_owned(), arguments: arguments.to_vec() }
}

fn origins() -> Vec<Candidate> {
    vec![candidate("origin_transform", "origin", &[], "Transform"), candidate("origin_point", "origin", &[], "Point")]
}

/// The texts a diagnostic words itself in, R-140: its message, its notes' and helps' texts and its spans' labels,
/// never the source text a span covers.
fn diagnostic_texts(diagnostic: &Value) -> Vec<&str> {
    let mut texts: Vec<&str> = diagnostic["message"].as_str().into_iter().collect();
    for note in diagnostic["notes"].as_array().into_iter().flatten() {
        texts.extend(note["text"].as_str());
    }
    for span in diagnostic["spans"].as_array().into_iter().flatten() {
        texts.extend(span["label"].as_str());
    }
    texts
}

/// Whether `text` holds `display` as a whole: no name character or `.` right before it, and right after it no name
/// character, no `(` and no `.` that a name character follows, so a sentence may end on it.
fn names_whole(text: &str, display: &str) -> bool {
    let name_character = |character: char| character.is_alphanumeric() || character == '_';
    text.match_indices(display).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let mut after = text[start + display.len()..].chars();
        let continues_after = match after.next() {
            Some('(') => true,
            Some('.') => after.next().is_some_and(name_character),
            Some(character) => name_character(character),
            None => false,
        };
        !before.is_some_and(|character| name_character(character) || character == '.') && !continues_after
    })
}

/// The indices of the case's candidates a diagnostic names by their `display`, ascending.
fn candidates_named(diagnostic: &Value, candidates: &[Candidate]) -> Vec<u32> {
    let texts = diagnostic_texts(diagnostic);
    (0..candidates.len() as u32)
        .filter(|&index| texts.iter().any(|text| names_whole(text, &candidates[index as usize].display)))
        .collect()
}

#[test]
fn r186_resolver_answers_return_type_hand_cases() {
    let set = |candidates: Vec<Candidate>, nodes: Vec<OverloadNode>, expected: Option<&str>| OverloadSet {
        root: nodes.len() as u32 - 1,
        candidates,
        nodes,
        expected: expected.map(str::to_owned),
    };
    let mut placed = origins();
    placed.push(candidate("entity_place", "entity_place", &[("transform", "Transform")], "u32"));
    let scales = vec![
        candidate("scale_narrow", "scale", &[("factor", "u32")], "Narrow"),
        candidate("scale_wide", "scale", &[("factor", "u32")], "Wide"),
    ];
    let counts = vec![candidate("count_u32", "count", &[], "u32"), candidate("count_u16", "count", &[], "u16")];
    let measures = vec![
        candidate("measure_u64", "measure", &[("length", "u64")], "u32"),
        candidate("measure_s32", "measure", &[("length", "s32")], "u32"),
    ];
    let twice_reached = vec![
        candidate("scale_narrow", "scale", &[], "Narrow"),
        candidate("scale_wide", "scale", &[], "Wide"),
        candidate("origin_narrow", "origin", &[("scale", "Narrow")], "Transform"),
        candidate("origin_wide", "origin", &[("scale", "Wide")], "Transform"),
        candidate("entity_place", "entity_place", &[("transform", "Transform")], "u32"),
    ];
    let option_and_wide = vec![
        candidate("f_option", "f", &[("value", "?u32")], "u32"),
        candidate("f_wide", "f", &[("value", "u64")], "u32"),
    ];
    let option_only = vec![candidate("f_option", "f", &[("value", "?u32")], "u32")];
    let cases: Vec<(&str, OverloadSet, Resolution)> = vec![
        (
            "`let start: Transform = origin();` resolves",
            set(origins(), vec![call("origin", &[])], Some("Transform")),
            Resolution::Unique(vec![0]),
        ),
        (
            "`let start: Point = origin();` resolves to the other",
            set(origins(), vec![call("origin", &[])], Some("Point")),
            Resolution::Unique(vec![1]),
        ),
        (
            "`let start := origin();` errors naming both",
            set(origins(), vec![call("origin", &[])], None),
            Resolution::Error { candidates: vec![0, 1] },
        ),
        (
            "`entity_place(origin())` takes the `Transform` overload",
            set(placed, vec![call("origin", &[]), call("entity_place", &[0])], None),
            Resolution::Unique(vec![0, 2]),
        ),
        (
            "an untyped literal argument under an expected result",
            set(scales, vec![OverloadNode::Literal { value: 2 }, call("scale", &[0])], Some("Wide")),
            Resolution::Unique(vec![1]),
        ),
        (
            "one result type outside the expected one converts at the wrap site",
            set(vec![candidate("count_u32", "count", &[], "u32")], vec![call("count", &[])], Some("u64")),
            Resolution::Unique(vec![0]),
        ),
        (
            "two result types, the expected one in neither, are an error naming the set",
            set(counts, vec![call("count", &[])], Some("u64")),
            Resolution::Error { candidates: vec![0, 1] },
        ),
        (
            "`measure(3)` over `u64` and `s32` parameters defaults the literal to `s32`, R-261",
            set(measures, vec![OverloadNode::Literal { value: 3 }, call("measure", &[0])], None),
            Resolution::Unique(vec![1]),
        ),
        (
            "one root candidate reached by two choices below it is an error naming the nodes where they differ",
            set(twice_reached, vec![call("scale", &[]), call("origin", &[0]), call("entity_place", &[1])], None),
            Resolution::Error { candidates: vec![0, 1, 2, 3] },
        ),
        (
            "`f(3)` over `f(?u32)` and `f(u64)` takes `u64`, the conversion tier never reached",
            set(option_and_wide, vec![OverloadNode::Literal { value: 3 }, call("f", &[0])], None),
            Resolution::Unique(vec![1]),
        ),
        (
            "`f(3)` over `f(?u32)` alone takes it, the literal `u32` and wrapped",
            set(option_only, vec![OverloadNode::Literal { value: 3 }, call("f", &[0])], None),
            Resolution::Unique(vec![0]),
        ),
    ];
    let mut failures = Vec::new();
    for (name, set, expected) in cases {
        let resolution = overload_resolve(&set);
        if resolution != expected {
            failures.push(format!("{name}: the resolver gives {resolution:?}, not {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "answers off their goldens:\n{}", failures.join("\n"));
}

#[test]
fn r282_return_type_overload_differential() {
    let platform = platform_with_std(Seed(0));
    let test = SeededTest::new("fuzz", "oracle::r282_return_type_overload_differential", OVERLOAD_SEEDS);
    seeded_run(&test, |seed| {
        let case = overload_generate(seed);
        match overload_resolve(&case.set) {
            Resolution::Unique(choices) => {
                let run = program_run("r282_return_type_overload_differential", &case.source)?;
                let expected: String =
                    choices.iter().map(|&choice| format!("{}\n", case.set.candidates[choice as usize].label)).collect();
                if (run.code, run.errors.len(), run.stdout.as_str()) != (Some(0), 0, expected.as_str()) {
                    return Err(format!(
                        "the resolver takes {choices:?}, printing {expected:?}; `nya run` exits {:?} printing {:?} \
                         with {:?}\n{}",
                        run.code, run.stdout, run.errors, case.source
                    ));
                }
            }
            Resolution::Error { candidates } => {
                let run = check_run(&platform, &case.source)?;
                let at_statement =
                    run.errors.len() == 1 && primary_line(&run.errors[0]) == Some(u64::from(case.statement_line));
                let named = run.errors.first().map(|error| candidates_named(error, &case.set.candidates));
                if run.code != Some(1) || !at_statement || named.as_ref() != Some(&candidates) {
                    return Err(format!(
                        "the resolver gives one error at line {} naming {candidates:?}; `nya check` exits {:?} with \
                         {:?}, naming {named:?}\n{}",
                        case.statement_line, run.code, run.errors, case.source
                    ));
                }
            }
        }
        Ok(())
    });
}

/// Whether the integer scalar `type_text` holds `value`; `false` for any other type.
fn integer_holds(type_text: &str, value: u64) -> bool {
    let bits = |digits: &str| digits.parse::<u32>().ok().filter(|bits| matches!(bits, 8 | 16 | 32 | 64));
    match (type_text.split_at_checked(1), type_text) {
        (Some(("u", digits)), _) => bits(digits).is_some_and(|bits| bits == 64 || value < 1u64 << bits),
        (Some(("s", digits)), _) => bits(digits).is_some_and(|bits| value < 1u64 << (bits - 1)),
        _ => false,
    }
}

/// The forms of R-282's niches a case reaches, computed from its model: the expected type in no member of a root
/// call's set, the set of one type or of several, and an untyped literal argument several candidates' parameters hold.
fn overload_niche_forms(set: &OverloadSet, resolution: &Resolution, forms: &mut BTreeSet<&'static str>) {
    if let (OverloadNode::Call { name, arguments }, Some(expected)) = (&set.nodes[set.root as usize], &set.expected)
        && arguments.is_empty()
    {
        let results: BTreeSet<&str> = set
            .candidates
            .iter()
            .filter(|candidate| candidate.name == *name && candidate.parameters.is_empty())
            .map(|candidate| candidate.result.as_str())
            .collect();
        if !results.is_empty() && !results.contains(expected.as_str()) {
            match (results.len(), resolution) {
                (1, Resolution::Unique(_)) => {
                    forms.insert("expected type in no member, one type converts");
                }
                (2.., Resolution::Error { .. }) => {
                    forms.insert("expected type in no member, several types: error");
                }
                _ => {}
            }
        }
    }
    for node in &set.nodes {
        let OverloadNode::Call { name, arguments } = node else { continue };
        for (position, &argument) in arguments.iter().enumerate() {
            let OverloadNode::Literal { value } = set.nodes[argument as usize] else { continue };
            let holding: BTreeSet<&str> = set
                .candidates
                .iter()
                .filter(|candidate| candidate.name == *name && candidate.parameters.len() == arguments.len())
                .map(|candidate| candidate.parameters[position].1.as_str())
                .filter(|type_text| integer_holds(type_text, value))
                .collect();
            if holding.len() > 1 {
                forms.insert("untyped literal fitting several candidates");
            }
        }
    }
}

#[test]
fn r282_generated_overload_sets_overload_by_return_type() {
    let mut forms = BTreeSet::new();
    for seed in 0..REACH_SEEDS {
        let case = overload_generate(Seed(seed));
        let set = &case.set;
        for (index, first) in set.candidates.iter().enumerate() {
            let return_only = set.candidates[index + 1..].iter().any(|other| {
                other.name == first.name && other.parameters == first.parameters && other.result != first.result
            });
            if return_only {
                forms.insert("candidates differing only in their result");
            }
        }
        forms.insert(if set.expected.is_some() { "statement with expected type" } else { "statement without" });
        for node in &set.nodes {
            match node {
                OverloadNode::Call { arguments, .. } => {
                    let nested = arguments
                        .iter()
                        .any(|&argument| matches!(set.nodes[argument as usize], OverloadNode::Call { .. }));
                    if nested {
                        forms.insert("call as an argument");
                    }
                }
                OverloadNode::Local { .. } => {
                    forms.insert("local");
                }
                OverloadNode::Literal { .. } => {
                    forms.insert("untyped literal");
                }
            }
        }
        let resolution = overload_resolve(set);
        overload_niche_forms(set, &resolution, &mut forms);
        forms.insert(match resolution {
            Resolution::Unique(_) => "resolution unique",
            Resolution::Error { .. } => "resolution error",
        });
    }
    let expected: BTreeSet<&str> = [
        "candidates differing only in their result",
        "statement with expected type",
        "statement without",
        "call as an argument",
        "local",
        "untyped literal",
        "expected type in no member, one type converts",
        "expected type in no member, several types: error",
        "untyped literal fitting several candidates",
        "resolution unique",
        "resolution error",
    ]
    .into();
    assert_eq!(forms, expected, "the overload cases' forms over {REACH_SEEDS} seeds");
}

// -------------------------------------------------------------------------------------------------- equal hashing

#[test]
fn r237_equal_values_hash_equally_for_every_induced_and_attached_pair() {
    let test = SeededTest::new(
        "fuzz",
        "oracle::r237_equal_values_hash_equally_for_every_induced_and_attached_pair",
        HASH_SEEDS,
    );
    seeded_run(&test, |seed| {
        let program = hash_program_generate(seed);
        let mut failures = Vec::new();
        for (index, pair) in program.pairs.iter().enumerate().filter(|(_, pair)| pair.equal) {
            for expression in [&pair.left, &pair.right] {
                if !program.source.contains(&format!("hash.of({expression})")) {
                    failures.push(format!("pair {index} never applies `hash.of({expression})`"));
                }
            }
        }
        let run = program_run("r237_equal_values_hash_equally_for_every_induced_and_attached_pair", &program.source)?;
        let lines: Vec<&str> = run.stdout.lines().collect();
        let ends = run.stdout.is_empty() || run.stdout.ends_with('\n');
        if run.code != Some(0) || !run.errors.is_empty() || lines.len() != program.pairs.len() || !ends {
            failures.push(format!(
                "{} pairs; `nya run` exits {:?} printing {} lines with {:?}",
                program.pairs.len(),
                run.code,
                lines.len(),
                run.errors
            ));
        }
        let decimal = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        for (index, pair) in program.pairs.iter().enumerate() {
            let line = lines.get(index).copied().unwrap_or("");
            let number = index.to_string();
            let agrees = match (pair.equal, line.split(' ').collect::<Vec<_>>().as_slice()) {
                (false, [k, "unequal"]) => *k == number,
                (true, [k, "equal", left, right]) => *k == number && decimal(left) && left == right,
                _ => false,
            };
            if !agrees {
                let relation = if pair.equal { "equal, hashing equally" } else { "unequal" };
                failures.push(format!(
                    "pair {index}, `{}` and `{}` of `{}`, is {relation}; the program prints {line:?}",
                    pair.left, pair.right, pair.type_text
                ));
            }
        }
        if failures.is_empty() { Ok(()) } else { Err(format!("{}\n{}", failures.join("\n"), program.source)) }
    });
}

#[test]
fn r226_hash_pairs_cover_every_std_form_equal_and_unequal() {
    let forms = hash_forms();
    let required = [
        ("struct", Equality::Induced),
        ("struct with padding", Equality::Induced),
        ("packed b1 struct", Equality::Induced),
        ("tuple", Equality::Induced),
        ("array", Equality::Induced),
        ("union", Equality::Induced),
        ("enum", Equality::Induced),
        ("option", Equality::Induced),
        ("result", Equality::Induced),
        // R-030: every integer scalar, the 128-bit ones included, and `b1` beside `b8`, by value.
        ("u8", Equality::Attached),
        ("u16", Equality::Attached),
        ("u32", Equality::Attached),
        ("u64", Equality::Attached),
        ("u128", Equality::Attached),
        ("s8", Equality::Attached),
        ("s16", Equality::Attached),
        ("s32", Equality::Attached),
        ("s64", Equality::Attached),
        ("s128", Equality::Attached),
        ("b1", Equality::Attached),
        ("b8", Equality::Attached),
        ("char", Equality::Attached),
        ("String", Equality::Attached),
    ];
    let absent: Vec<_> = required
        .iter()
        .filter(|(name, equality)| !forms.iter().any(|form| form.name == *name && form.equality == *equality))
        .collect();
    assert_eq!(absent, Vec::<&(&str, Equality)>::new(), "the forms `std` makes equatable and hashable: {forms:?}");
    let mut seen: BTreeSet<(u32, bool)> = BTreeSet::new();
    let mut same_path = Vec::new();
    for seed in 0..REACH_SEEDS {
        for pair in hash_program_generate(Seed(seed)).pairs {
            if pair.equal && pair.left == pair.right {
                same_path.push((seed, pair.left.clone()));
            }
            seen.insert((pair.form, pair.equal));
        }
    }
    assert_eq!(same_path, Vec::<(u64, String)>::new(), "an equal pair is two different expressions, by seed");
    let unseen: Vec<(&str, bool)> = (0..forms.len() as u32)
        .flat_map(|form| [(form, true), (form, false)])
        .filter(|entry| !seen.contains(entry))
        .map(|(form, equal)| (forms[form as usize].name, equal))
        .collect();
    assert_eq!(unseen, Vec::<(&str, bool)>::new(), "each form compared equal and unequal over {REACH_SEEDS} seeds");
}
