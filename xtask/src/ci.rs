//! `cargo xtask ci <fast|full>`, the gate, PROJECT_SPEC, Development. `fast` runs before every landing on `master` and
//! builds in debug. `full` runs at a finished feature, every few hours and at each gate, and adds the simulation, fuzz
//! and bench tiers against a release build.
//!
//! In goes the checkout; out comes one line, `ci: FAIL <step> <path or test> <message>`, for every failure, and at the
//! end `ci: PASS` or `ci: FAIL <count>`. `ci_run` enters the devenv and `fence` with `environment_enter`, and
//! `Ci::steps_run` then runs these steps in this order. A failure of step 2 ends the run before it waits or builds; any
//! other stops no later step.
//!
//! 1. Read what the run rests on: `parent_resolve`, `phase_read`, `gate_budgets_select`, `inputs_read`.
//! 2. Check what needs no build, `checks_run`: `formatting_check`, `cargo xtask commits`, `gitleaks`, `typos`,
//!    `documents` and `lines`, `loosened_rules_check`, `not_supported_calls_check`, `markers_check`,
//!    `tool_versions_check`, `cargo xtask structure`, `style`, `archives --pins` and `trace`.
//! 3. Wait for one of the machine's few slots: `slot_wait`.
//! 4. Judge the debug build: `clippy_check`, `nya_build`, `tests_run`, `nvim_plugin_test`, `tests_beside_await`, and by
//!    `TreeTimes` that no test wrote into the tree.
//! 5. Under `full`, judge the release build: `nya_build`, `reference_machine_detect`, `cargo xtask archives --check`,
//!    `tests_run`, `shuttle_tests_run`, `TreeTimes` again, `simulation_driver_build`, `cargo xtask fuzz-smoke`, `cargo
//!    xtask bench`, `mutants_check`.
//! 6. Judge the change by the listed tests that failed: `failing_tests_judge` with `cargo xtask trace` and `cargo xtask
//!    parent`, then `loosened_rules_check` once more.
//! 7. Keep what the run saw of the listed tests and the golden cases: `passes_mark`, `golden_passes_mark`,
//!    `open_tests_list`.
//! 8. Say how the phase stands and what the run took: `timebox_check`, `part_times_print` and, under `fast`,
//!    `tests_left_out_print`.
//!
//! `checks_only_run` is `cargo xtask checks`, steps 1 and 2 alone, and `test_run` is `cargo xtask test`, the tests of step
//! 4 and step 7 for the targets it is given.
//!
//! A step the Plan brings later prints `ci: skip <step>`; one that cannot run fails.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant};

use crate::change::{
    GIT_REPOSITORY_VARIABLES, PARENT_NONE, Parent, REMOTE_MISSING_LINE, parent_commit, text_names_word,
};
use crate::commands::command_usage;
use crate::failed_tests::{FailedTest, failed_tests_read, output_keep, reason_lines};
use crate::passes::{
    GOLDEN_PASSING_PATH, OpenTest, golden_mark, golden_passes_read, list_replace, open_tests_line, open_tests_write,
    requirements_mark,
};
use crate::queue::{POLL, Queue, Ticket};
use crate::traceability::{
    FailingTests, Mode, TestFunction, TestTarget, line_print, listed_function, manifest_names, table_row_cells,
    target_is_full, test_targets_parse,
};
use crate::tree_writes::TreeTimes;
use crate::{
    BUDGETS_PATH, Failures, ListedTest, PHASES, PROJECT_SPEC_PATH, PassMark, REQUIREMENTS_PATH, SlowMark, TODO_PATH,
    arguments_end, listed_tests_parse, phase_index, toml_parse,
};

const EXIT_USAGE: u8 = 2;
/// What `devenv shell` exports, PROJECT_SPEC, Development: outside it no step has its tools.
const DEVENV_VARIABLES: &[&str] = &["DEVENV_ROOT", "LLVM_SYS_231_PREFIX"];
/// Set in the environment of a command xtask put under `fence`.
const FENCED_VARIABLE: &str = "NYA_FENCED";
/// Set for the shell `devenv shell` starts, which exports `DEVENV_VARIABLES` or is broken.
const DEVENV_ENTERED_VARIABLE: &str = "NYA_CI_DEVENV";
/// The libraries of the cargo that started xtask, which another toolchain's rustc must not load.
const LIBRARY_PATH_VARIABLE: &str = "LD_LIBRARY_PATH";
/// The devenv's compiler cache, `compiler_cache.rs`, and the variable cargo reads a wrapper from, which the gate sets
/// itself: an inherited wrapper may silence a lint or send the build elsewhere.
const COMPILER_CACHE_VARIABLE: &str = "NYA_COMPILER_CACHE";
const WRAPPER_VARIABLE: &str = "RUSTC_WRAPPER";

/// The variables that change what a step tests, builds or records, by the start of their names, which the gate clears
/// when it inherits them: `NYA_SEED` cuts a seed budget to one seed and `NYA_BLESS` rewrites what a test compares with,
/// cargo, rustc and clippy read flags, profiles, wrappers and aliases that silence a lint or drop the debug assertions,
/// `CARGO_TERM_QUIET` hides the names of the tests that passed, and libtest, the bench runners, valgrind, rg and git
/// read their own.
const VARIABLES_CLEARED: &[&str] = &[
    "NYA_",
    "CARGO_",
    "RUSTC",
    "RUSTDOC",
    "RUSTFLAGS",
    "RUST_MIN_STACK",
    "RUST_TEST",
    "CLIPPY_",
    "DIVAN_",
    "GUNGRAUN_",
    "RIPGREP_",
    "VALGRIND_",
    "SOURCE_DATE_EPOCH",
    // Set by `cargo xtask` for xtask alone, and it moves what valgrind counts, COMPILER_SPEC, Benchmarks and budgets.
    LIBRARY_PATH_VARIABLE,
];

/// The end of the name each sanitizer reads its options from, `ASAN_OPTIONS`, cleared too.
const SANITIZER_OPTIONS_SUFFIX: &str = "SAN_OPTIONS";

/// Those kept: the devenv's, xtask's own re-entry's, and where cargo keeps its registry and builds, which every step
/// reads.
const VARIABLES_KEPT: &[&str] = &[
    "NYA_FUZZ_TOOLCHAIN",
    "NYA_ARCHIVE_CLANG",
    "NYA_ARCHIVE_HEADERS",
    COMPILER_CACHE_VARIABLE,
    "NYA_C_LIBRARY_HEADERS",
    "NYA_PRLIMIT",
    "NYA_SDL3",
    "NYA_VULKAN_DRIVER",
    "NYA_VULKAN_HEADERS",
    "NYA_VULKAN_LAYERS",
    "NYA_VULKAN_LOADER",
    FENCED_VARIABLE,
    DEVENV_ENTERED_VARIABLE,
    "CARGO_HOME",
    "CARGO_INSTALL_ROOT",
    "CARGO_TARGET_DIR",
];

pub const MANIFEST_PATH: &str = "Cargo.toml";
const NYA_SIM_PATH: &str = "crates/cli/src/bin/nya-sim.rs";
const NVIM_TEST_PATH: &str = "editors/nvim/test/run.lua";
const SHUTTLE_TARGET_PATH: &str = "target/shuttle";
pub const SHUTTLE_FLAGS: &str = "--cfg shuttle";
/// How long the listed tests of one target run together, past which the batch is killed and each test without a verdict
/// runs alone, and how long a test runs alone, past which it has failed: a hanging test hides no other.
pub const TOGETHER_LIMIT: &str = "20m";
pub const ALONE_LIMIT: &str = "2h";
/// `ALONE_LIMIT` as `timeout` takes it.
const ALONE_LIMITS: [&str; 3] = ["--kill-after", "10s", ALONE_LIMIT];
/// How long `cargo xtask ci fast` runs a test marked `slow_while_open` before it stops it and counts it open.
const OPEN_LIMIT: Duration = Duration::from_secs(60);
const MARKER_ROOTS: &[&str] = &["crates", "tests", "xtask", "lib/std", "lib/language"];
/// The headers of the libraries `nya bind` is tested on, each beside its `SOURCE`: kept as their authors wrote them, so
/// the markers in them are not the project's.
const THIRD_PARTY_GLOB: &str = "!tests/bind/*/**";
/// The markers no source may hold, spelled here so that the search does not find its own words.
const MARKERS: [&str; 4] = [concat!("TO", "DO"), concat!("FIX", "ME"), concat!("XX", "X"), concat!("HA", "CK")];
const TEMPORARY: &str = concat!("temporary", "(");
const IGNORED: &str = concat!("#[", "ignore");
const MARKER_PATTERN: &str = r"\b(TO[D]O|FIX[M]E|XX[X]|HA[C]K)\b|\btemporary\([^)]*\)|#\[[i]gnore";
const NOT_SUPPORTED_PATTERN: &str = r#"not_supported\("(P\d+[ab]?)"\)"#;
/// How a comment names the file at `TODO_PATH`.
const TODO_NAME: &str = "TODO.md";
/// Has cargo print a line before each test process it starts, which `targets_started` reads.
const TARGET_RUNNER: &str = concat!(
    r#"target.'cfg(all())'.runner = ["sh", "-c", "#,
    r#"'''printf '\nci: ran %s %s\n' "$CARGO_PKG_NAME" "${0##*/}"; exec "$0" "$@"''']"#,
);
/// What stands before `<package> <executable>` in the line of `TARGET_RUNNER`.
pub const TARGET_LINE: &str = "ci: ran ";
/// The package of the `[[test]]` targets.
const TESTS_PACKAGE: &str = "nya-tests";
const GOLDEN_TARGET: &str = "golden";
/// The target whose programs link the C libraries that `cargo xtask archives` builds.
const SHIPPED_TARGET: &str = "shipped";
/// How many of a command's last lines a failure shows, and how many characters of each.
const STDERR_LINES_MAX: usize = 12;
const STDERR_LINE_LENGTH_MAX: usize = 300;
/// A panic's place and the first line of its message.
const OPEN_REASON_LINES_MAX: usize = 2;

/// How the version `[tools]` pins is read: what stands after `before` in what the command prints, up to a space or a `/`,
/// so that a path of the nix store, whose directory holds its package's version, is read like a printed one.
struct ToolProbe {
    name: &'static str,
    /// The variable whose directory holds the program, for a tool the build never takes from `PATH`.
    prefix: Option<&'static str>,
    command: &'static [&'static str],
    before: &'static str,
}

const TOOL_PROBES: &[ToolProbe] = &[
    ToolProbe { name: "tree_sitter", prefix: None, command: &["tree-sitter", "--version"], before: "tree-sitter " },
    ToolProbe { name: "cargo_fuzz", prefix: None, command: &["cargo", "fuzz", "--version"], before: "cargo-fuzz " },
    ToolProbe {
        name: "cargo_mutants",
        prefix: None,
        command: &["cargo", "mutants", "--version"],
        before: "cargo-mutants ",
    },
    ToolProbe { name: "sccache", prefix: None, command: &["compiler-cache", "--version"], before: "sccache " },
    ToolProbe { name: "valgrind", prefix: None, command: &["valgrind", "--version"], before: "valgrind-" },
    // The build reads llvm-config from the devenv's prefix, never from PATH, COMPILER_SPEC, Dependencies.
    ToolProbe {
        name: "llvm",
        prefix: Some("LLVM_SYS_231_PREFIX"),
        command: &["bin/llvm-config", "--version"],
        before: "",
    },
    ToolProbe { name: "neovim", prefix: None, command: &["nvim", "--version"], before: "NVIM v" },
    ToolProbe { name: "gitleaks", prefix: None, command: &["gitleaks", "version"], before: "" },
    ToolProbe { name: "typos", prefix: None, command: &["typos", "--version"], before: "typos-cli " },
    // These print no version, or not their release's, so it is read from the path of the file the tests use.
    ToolProbe {
        name: "spirv_tools",
        prefix: None,
        command: &["sh", "-c", "readlink -f \"$(command -v spirv-val)\""],
        before: "-spirv-tools-",
    },
    ToolProbe {
        name: "spirv_cross",
        prefix: None,
        command: &["sh", "-c", "readlink -f \"$(command -v spirv-cross)\""],
        before: "-spirv-cross-",
    },
    // `NYA_SDL3` is `<headers>:<library>`, the library's package ending in `-lib`.
    ToolProbe {
        name: "sdl3",
        prefix: None,
        command: &["sh", "-c", "library=${NYA_SDL3##*:}; echo \"${library%-lib/lib}\""],
        before: "-sdl3-",
    },
    ToolProbe {
        name: "vulkan_loader",
        prefix: None,
        command: &["sh", "-c", "echo \"$NYA_VULKAN_LOADER\""],
        before: "-vulkan-loader-",
    },
    ToolProbe { name: "mesa", prefix: None, command: &["sh", "-c", "echo \"$NYA_VULKAN_DRIVER\""], before: "-mesa-" },
    ToolProbe {
        name: "vulkan_validation_layers",
        prefix: None,
        command: &["sh", "-c", "echo \"$NYA_VULKAN_LAYERS\""],
        before: "-vulkan-validation-layers-",
    },
];

// --------------------------------------------------------------------------------------------------------------- entry

/// `ci <fast|full>`: 0 on `ci: PASS`, 1 on a failure, 2 on any other argument.
pub fn ci_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    let mode = match arguments {
        [mode] => Mode::parse(mode),
        _ => None,
    };
    let Some(mode) = mode else {
        line_print(&command_usage("ci"));
        return Ok(ExitCode::from(EXIT_USAGE));
    };
    if let Some(code) = environment_enter()? {
        return Ok(code);
    }
    let mut ci = Ci::of_checkout(mode)?;
    let ended = ci.steps_run();
    Ok(ci.verdict_print(ended, ""))
}

/// `checks`: what the gate runs before it builds.
pub fn checks_only_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    arguments_end("checks", arguments)?;
    if let Some(code) = environment_enter()? {
        return Ok(code);
    }
    let mut ci = Ci::of_checkout(Mode::Fast)?;
    let ended = ci.checks_alone_run();
    Ok(ci.verdict_print(ended, "checks "))
}

/// `test [<target>...]`: the tests of the targets on the development build, or, without one, those `ci fast` runs.
pub fn test_run(arguments: &[String]) -> Result<ExitCode, Failures> {
    if let Some(code) = environment_enter()? {
        return Ok(code);
    }
    let mut ci = Ci::of_checkout(Mode::Fast)?;
    ci.prints_open = false;
    let ended = ci.targets_run(arguments);
    Ok(ci.verdict_print(ended, "test "))
}

/// Runs this `cargo xtask` command again inside the devenv and under `fence`'s memory, CPU and IO caps, whichever it is
/// not in yet, and gives its exit code; `None` when it runs in both. A machine without `fence` fails it: an uncapped
/// gate takes the machine down with it.
pub fn environment_enter() -> Result<Option<ExitCode>, Failures> {
    let inside_devenv = DEVENV_VARIABLES.iter().all(|name| variable_is_set(name));
    if !inside_devenv && variable_is_set(DEVENV_ENTERED_VARIABLE) {
        let message = format!("{} unset inside `devenv shell`", DEVENV_VARIABLES.join(" or "));
        return Err(Failures::one("ci", "devenv", message));
    }
    let fenced = variable_is_set(FENCED_VARIABLE);
    if inside_devenv && fenced {
        return Ok(None);
    }
    let xtask = xtask_path()?;
    let program = inside_devenv.then_some(xtask.as_path());
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut command = reentry_command(program, !fenced, &arguments, variables_inherited());
    let status = command.status().map_err(|error| {
        let started = command.get_program().to_string_lossy();
        Failures::one("ci", &started, format!("does not start: {error}"))
    })?;
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(Some(code.map_or(ExitCode::FAILURE, ExitCode::from)))
}

fn variable_is_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

fn xtask_path() -> Result<PathBuf, Failures> {
    std::env::current_exe().map_err(|error| Failures::one("ci", "xtask", error))
}

/// `program`, this executable, with the arguments, or, without one, `cargo xtask` in the devenv, whose cargo builds
/// xtask again: another shell's cargo built this one, and what that cargo and its toolchain choice set for it would
/// reach the devenv's rustc, as would whatever else steers a build.
fn reentry_command(
    program: Option<&Path>,
    capped: bool,
    arguments: &[OsString],
    inherited: impl Iterator<Item = String>,
) -> Command {
    let mut words: Vec<OsString> = Vec::new();
    if capped {
        words.push("fence".into());
    }
    match program {
        Some(program) => words.push(program.into()),
        None => words.extend(["devenv", "shell", "--", "cargo", "xtask"].map(OsString::from)),
    }
    let mut command = Command::new(&words[0]);
    command.args(&words[1..]).args(arguments);
    command.env(FENCED_VARIABLE, "1").env(DEVENV_ENTERED_VARIABLE, "1");
    if program.is_none() {
        command.env_remove("RUSTUP_TOOLCHAIN");
        for name in inherited.filter(|name| variable_is_cleared(name)) {
            command.env_remove(name);
        }
    }
    command
}

fn variables_inherited() -> impl Iterator<Item = String> {
    std::env::vars_os().filter_map(|(name, _)| name.into_string().ok())
}

fn variable_is_cleared(name: &str) -> bool {
    let steers = VARIABLES_CLEARED.iter().any(|start| name.starts_with(start))
        || GIT_REPOSITORY_VARIABLES.contains(&name)
        || name.ends_with(SANITIZER_OPTIONS_SUFFIX);
    steers && !VARIABLES_KEPT.contains(&name)
}

/// `cargo xtask` runs from any directory of the checkout and names this package's; the steps run from its root.
fn checkout_root() -> Result<PathBuf, Failures> {
    let package = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    if let Some(root) = package.as_deref().and_then(Path::parent) {
        return Ok(root.to_path_buf());
    }
    std::env::current_dir().map_err(|error| Failures::one("ci", "directory", error))
}

// ----------------------------------------------------------------------------------------------------------------- run

/// `passing` holds the listed tests that passed in one build at least, by id, and `golden_passing` the cases of the
/// golden document off its list that passed in every run of them, `None` before the first; `golden_runs` counts those.
/// `clauses_skipped` and `scaling_said` hold
/// the `ci: skip <test> wall time` and `ci: scaling` lines printed, each once. `prints_open` is whether each open test has
/// a line of its own beside the file that lists them.
struct Ci {
    root: PathBuf,
    cargo: PathBuf,
    /// This executable, which each step that is an xtask command runs as a process of its own, so that a panic there is
    /// that step's failure.
    xtask: PathBuf,
    mode: Mode,
    /// What every process of the run gets beside the inherited environment, `None` a variable taken out of it.
    environment: BTreeMap<String, Option<String>>,
    failures: usize,
    /// The listed tests that ran and failed, by id, for each build.
    failing: FailingTests,
    passing: BTreeSet<String>,
    golden_passing: Option<BTreeSet<String>>,
    golden_runs: usize,
    open: Vec<OpenTest>,
    prints_open: bool,
    /// The slow tests that run beside the steps after they began, until `tests_beside_await`.
    beside: Vec<BesideRun>,
    clauses_skipped: BTreeSet<String>,
    scaling_said: BTreeSet<String>,
    /// The machine's, `None`, or a test's own.
    queue: Option<Queue>,
    /// `OPEN_LIMIT`, or a test's own.
    open_limit: Duration,
    /// The lines of the xtask commands' output printed, each once.
    lines_said: BTreeSet<String>,
    /// What each part of the run took, in order, and when the last one ended.
    times: Vec<PartTime>,
    lap: Instant,
    /// Every line the run would print, for the tests of this file.
    #[cfg(test)]
    printed: Vec<String>,
}

/// A listed test in a process of its own, which `tests_beside_await` waits for.
struct BesideRun {
    step: String,
    test: GateTest,
    process: std::io::Result<Child>,
}

struct PartTime {
    part: String,
    duration: Duration,
}

/// Where the project stands, as `TODO.md`'s header says.
struct CurrentPhase {
    name: String,
    index: usize,
    header: BTreeMap<String, String>,
}

struct RunInputs {
    plan: Plan,
    /// The listed tests but the shuttle ones.
    tests: Vec<GateTest>,
    /// The names `[package.metadata.ci] shuttle` holds, and the listed tests among them.
    shuttle_names: Vec<String>,
    shuttle_tests: Vec<GateTest>,
    budgets: toml::Table,
    temporaries: BTreeMap<String, String>,
}

/// What the test steps read once: the phase, the targets and which of them run their listed tests one at a time.
struct Plan {
    current: usize,
    targets: Vec<TestTarget>,
    alone: Vec<String>,
}

/// A listed test, its phase and the function `cargo test` runs it by.
#[derive(Clone)]
struct GateTest {
    id: String,
    phase: String,
    function: TestFunction,
    slow_mark: Option<SlowMark>,
    passed: PassMark,
}

impl RunInputs {
    /// The targets named, or, without a name, those that run on the development build.
    fn targets_named(&self, names: &[String]) -> Vec<&TestTarget> {
        if names.is_empty() {
            return self.tier(false).targets;
        }
        self.plan.targets.iter().filter(|target| names.contains(&target.name)).collect()
    }

    /// The tests of the targets that run on the development build, or in release.
    fn tier(&self, release: bool) -> TestRun<'_> {
        let runs = |target: &&TestTarget| {
            if release { target.tier.runs_in_release() } else { target.tier.runs_in_debug() }
        };
        let targets = self.plan.targets.iter().filter(runs).collect();
        TestRun { step: "test", release, units: !release, targets, listed: &self.tests, skipped: &[] }
    }
}

/// The test targets one step runs and how.
struct TestRun<'a> {
    step: &'a str,
    release: bool,
    /// The workspace's unit tests run with the targets' unlisted ones.
    units: bool,
    targets: Vec<&'a TestTarget>,
    listed: &'a [GateTest],
    /// Listed tests that stay out of the bulk run without a run of their own: another step judges them.
    skipped: &'a [GateTest],
}

/// The step and the build that a verdict comes from, and the phase it is judged in.
#[derive(Clone, Copy)]
struct VerdictOf<'a> {
    step: &'a str,
    release: bool,
    current: usize,
}

/// How a listed test ended. One of `ClauseFailed` passes without its clause of wall time and printed `output` with it.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Verdict {
    Passed,
    Failed {
        /// What the test printed, empty where it did not build.
        output: String,
    },
    ClauseFailed {
        output: String,
    },
    /// It ran past the limit of an open test, so whether it passes is unknown.
    Stopped,
    /// Its run exits 0 without running it: it does not exist or is ignored.
    Missing,
}

/// What running a target's tests in one process settled.
struct ProcessVerdicts {
    /// Whether the process exited 0.
    succeeded: bool,
    verdicts: BTreeMap<String, Verdict>,
}

/// A process run to its end; `code` is `None` when a signal ended it or it did not start, `stderr` then the reason.
struct Outcome {
    code: Option<i32>,
    started: bool,
    stdout: String,
    stderr: String,
}

impl Outcome {
    fn from_ended(program: &Path, ended: std::io::Result<Output>) -> Self {
        match ended {
            Ok(output) => Self {
                code: output.status.code(),
                started: true,
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => {
                let stderr = format!("{} does not start: {error}", program.display());
                Self { code: None, started: false, stdout: String::new(), stderr }
            }
        }
    }

    fn succeeded(&self) -> bool {
        self.code == Some(0)
    }
}

impl Ci {
    /// The run over the checkout this command was called from.
    fn of_checkout(mode: Mode) -> Result<Self, Failures> {
        let mut ci = Self::new(checkout_root()?, "cargo".into(), xtask_path()?, mode, None, variables_inherited());
        if let Ok(cache) = std::env::var(COMPILER_CACHE_VARIABLE) {
            ci.environment_set(WRAPPER_VARIABLE, &cache);
        }
        Ok(ci)
    }

    fn new(
        root: PathBuf,
        cargo: PathBuf,
        xtask: PathBuf,
        mode: Mode,
        queue: Option<Queue>,
        inherited: impl Iterator<Item = String>,
    ) -> Self {
        let cleared = inherited.filter(|name| variable_is_cleared(name));
        let mut environment: BTreeMap<String, Option<String>> = cleared.map(|name| (name, None)).collect();
        environment.insert("NYA_CI".to_owned(), Some(mode.name().to_owned()));
        Self {
            root,
            cargo,
            xtask,
            mode,
            environment,
            failures: 0,
            failing: FailingTests::default(),
            passing: BTreeSet::new(),
            golden_passing: None,
            golden_runs: 0,
            open: Vec::new(),
            prints_open: true,
            beside: Vec::new(),
            clauses_skipped: BTreeSet::new(),
            scaling_said: BTreeSet::new(),
            queue,
            open_limit: OPEN_LIMIT,
            lines_said: BTreeSet::new(),
            times: Vec::new(),
            lap: Instant::now(),
            #[cfg(test)]
            printed: Vec::new(),
        }
    }

    /// The last line of a run, whether it passed; `command` is empty for the gate's own.
    fn verdict_print(&mut self, ended: Result<(), Failures>, command: &str) -> ExitCode {
        if let Err(failures) = ended {
            self.failures_add(failures);
        }
        if self.failures > 0 {
            self.print(&format!("ci: {command}FAIL {}", self.failures));
            return ExitCode::FAILURE;
        }
        self.print(&format!("ci: {command}PASS"));
        ExitCode::SUCCESS
    }

    /// Runs every step in order; an error is a file the whole run rests on, which ends it.
    fn steps_run(&mut self) -> Result<(), Failures> {
        let parent = self.parent_resolve()?;
        let phase = self.phase_read()?;
        self.gate_budgets_select(&phase);
        let inputs = self.inputs_read(&phase)?;

        self.checks_run(&parent, &phase, &inputs);
        if self.failures > 0 {
            self.print("ci: stopped before the first build, `cargo xtask checks` runs what ran so far");
            return Ok(());
        }

        // Held until every step has run.
        let _slot = self.slot_wait()?;
        self.clippy_check();
        self.part_end("clippy");
        self.nya_build(false, &inputs.plan);
        self.part_end("build");
        let tree_times = TreeTimes::read(&self.root)?;
        self.tests_run(&inputs.tier(false), &inputs.plan);
        self.nvim_plugin_test();
        self.part_end("nvim");
        // Before `full`'s steps, whose wall-time clauses no other test may run beside.
        self.tests_beside_await(phase.index);
        self.failures_add(tree_times.written_since(&self.root));
        self.part_end("slow tests");

        if self.mode == Mode::Full {
            self.nya_build(true, &inputs.plan);
            self.part_end("build release");
            self.reference_machine_detect(&inputs.budgets);
            // Before the tests that link them.
            self.xtask_command_run(&["archives", "--check"]);
            self.part_end("archives");
            let tree_times = TreeTimes::read(&self.root)?;
            self.tests_run(&inputs.tier(true), &inputs.plan);
            self.shuttle_tests_run(&inputs);
            self.failures_add(tree_times.written_since(&self.root));
            self.simulation_driver_build();
            self.part_end("nya-sim");
            self.xtask_command_run(&["fuzz-smoke"]);
            self.part_end("fuzz-smoke");
            self.xtask_command_run(&["bench", "--check"]);
            self.part_end("bench");
            self.mutants_check(phase.index);
        }

        self.failing_tests_judge(&["trace"]);
        self.part_end("trace");
        self.failing_tests_judge(&["parent", "--parent", &parent]);
        // Again: the tree the steps read may have changed since, while the run waited or worked.
        self.loosened_rules_check(&parent);
        self.part_end("parent");

        self.passes_mark(&inputs)?;
        self.golden_passes_mark()?;
        self.open_tests_list();
        let today = self.program_run("date", &["+%Y-%m-%d"]).stdout;
        self.timebox_check(&phase.name, &phase.header, today.trim());
        self.part_times_print();
        if self.mode == Mode::Fast {
            self.tests_left_out_print(&inputs);
        }
        Ok(())
    }

    fn checks_alone_run(&mut self) -> Result<(), Failures> {
        let parent = self.parent_resolve()?;
        let phase = self.phase_read()?;
        let inputs = self.inputs_read(&phase)?;
        self.checks_run(&parent, &phase, &inputs);
        Ok(())
    }

    /// The tests of the targets named, on the development build with the `nya` they spawn; without a name those that
    /// the gate runs on that build. The passes of the full tier, which the gate judges in release, are not marked.
    fn targets_run(&mut self, names: &[String]) -> Result<(), Failures> {
        let phase = self.phase_read()?;
        let mut inputs = self.inputs_read(&phase)?;
        let targets = &inputs.plan.targets;
        if let Some(name) = names.iter().find(|name| !targets.iter().any(|target| target.name == **name)) {
            let known: Vec<&str> = targets.iter().map(|target| target.name.as_str()).collect();
            let message = format!("is no test target of {MANIFEST_PATH}: {}", known.join(", "));
            return Err(Failures::one("test", name, message));
        }
        self.nya_build(false, &inputs.plan);
        if names.iter().any(|name| name == SHIPPED_TARGET) {
            self.xtask_command_run(&["archives"]);
        }
        if self.failures > 0 {
            return Ok(());
        }
        let run = TestRun { targets: inputs.targets_named(names), units: names.is_empty(), ..inputs.tier(false) };
        self.tests_run(&run, &inputs.plan);
        self.tests_beside_await(phase.index);
        let targets = &inputs.plan.targets;
        inputs.tests.retain(|test| !target_is_full(targets, &test.function.target));
        self.passes_mark(&inputs)?;
        self.golden_passes_mark()?;
        self.open_tests_list();
        Ok(())
    }

    // ------------------------------------------------------------------------------------------------------------ read

    /// The commit the change is measured against, resolved before any step runs, since the bench step's ratchet or
    /// cargo's lock files leave a clean tree dirty, whose parent would be the change itself; the `xtask` alias passes
    /// `--locked`, so building this command wrote no lock file either.
    fn parent_resolve(&mut self) -> Result<String, Failures> {
        let Parent { commit, remote_missing } = parent_commit("ci", &self.root)?;
        let parent = commit.unwrap_or_else(|| PARENT_NONE.to_owned());
        self.print(&format!("ci: parent {parent}"));
        if remote_missing {
            self.print(REMOTE_MISSING_LINE);
        }
        Ok(parent)
    }

    fn phase_read(&self) -> Result<CurrentPhase, Failures> {
        let header = todo_header(&self.file_read(TODO_PATH)?);
        let name = header.get("phase").cloned().unwrap_or_default();
        let Some(index) = phase_index(&name) else {
            let message = format!("phase {name:?} is not one of {}", PHASES.join(", "));
            return Err(Failures::one("ci", TODO_PATH, message));
        };
        Ok(CurrentPhase { name, index, header })
    }

    /// A phase gate's run, PROJECT_SPEC, Development: `full` while the header's `gate:` names the current phase runs
    /// the gate's seed and input budgets and the hour of fuzzing; a `gate:` naming another phase is stale.
    fn gate_budgets_select(&mut self, phase: &CurrentPhase) {
        if self.mode == Mode::Full && phase.header.get("gate") == Some(&phase.name) {
            self.environment_set("NYA_GATE", "1");
            let name = &phase.name;
            self.print(&format!("ci: gate {name}, the gate's seed and input budgets and an hour of fuzzing run"));
        }
    }

    fn inputs_read(&self, phase: &CurrentPhase) -> Result<RunInputs, Failures> {
        let manifest = toml_parse(MANIFEST_PATH, &self.file_read(MANIFEST_PATH)?)?;
        let targets = test_targets_parse(&manifest)?;
        let listed = gate_tests(&targets, &listed_tests_parse(&self.file_read(REQUIREMENTS_PATH)?)?);
        let shuttle_names = manifest_names(&manifest, "shuttle");
        let (shuttle_tests, tests): (Vec<GateTest>, Vec<GateTest>) =
            listed.into_iter().partition(|test| shuttle_names.contains(&test.id));
        let budgets = toml_parse(BUDGETS_PATH, &self.file_read(BUDGETS_PATH)?)?;
        let temporaries = temporaries_allowed(&self.file_read(PROJECT_SPEC_PATH)?, phase.index);
        let plan = Plan { current: phase.index, targets, alone: manifest_names(&manifest, "alone") };
        Ok(RunInputs { plan, tests, shuttle_names, shuttle_tests, budgets, temporaries })
    }

    // ------------------------------------------------------------------------------------------ checks without a build

    fn checks_run(&mut self, parent: &str, phase: &CurrentPhase, inputs: &RunInputs) {
        self.formatting_check();
        self.xtask_command_run(&["commits"]);
        self.xtask_command_run(&["gitleaks"]);
        self.xtask_command_run(&["typos"]);
        self.xtask_command_run(&["documents", "--parent", parent]);
        self.xtask_command_run(&["lines", "--parent", parent]);
        self.loosened_rules_check(parent);
        self.not_supported_calls_check(phase.index, &inputs.tests);
        self.markers_check(&inputs.temporaries);
        self.tool_versions_check(&inputs.budgets);
        self.xtask_command_run(&["structure"]);
        self.xtask_command_run(&["style", "--parent", parent]);
        self.xtask_command_run(&["archives", "--pins"]);
        // Without a test that failed: what is wrong with the lists themselves.
        self.xtask_command_run(&["trace", "--mode", self.mode.name()]);
        self.part_end("checks");
    }

    fn formatting_check(&mut self) {
        let outcome = self.cargo_outcome(&["fmt", "--all", "--check"]);
        if outcome.succeeded() {
            return;
        }
        let root = format!("{}/", self.root.display());
        let mut files: BTreeSet<&str> = BTreeSet::new();
        for line in outcome.stdout.lines() {
            let Some((_, difference)) = line.split_once("Diff in ") else { continue };
            let Some(file) = difference.split_whitespace().next() else { continue };
            files.insert(file.strip_prefix(&root).unwrap_or(file));
        }
        if files.is_empty() {
            self.fail_with_stderr("fmt", "workspace", "failed without naming a file", &outcome.stderr);
        }
        for file in files {
            self.fail("fmt", file, "is not formatted");
        }
    }

    /// The budgets and the gate tests the change loosens.
    fn loosened_rules_check(&mut self, parent: &str) {
        self.xtask_command_run(&["budgets", "--parent", parent]);
        self.xtask_command_run(&["hash", "--check", "--parent", parent]);
    }

    /// The honesty check of Development a search decides: no `harness::not_supported` call under `crates/` or in a
    /// listed gate test's file names a passed phase. A test of the mechanism itself lives in neither, so it never trips
    /// it.
    fn not_supported_calls_check(&mut self, current: usize, tests: &[GateTest]) {
        let test_files: BTreeSet<&str> = tests.iter().filter_map(|test| test.id.split("::").next()).collect();
        let mut paths = vec!["crates"];
        paths.extend(test_files.into_iter().filter(|path| self.root.join(path).exists()));
        for found in self.lines_search("honesty", NOT_SUPPORTED_PATTERN, &paths) {
            for call in found.text.split("not_supported(\"").skip(1) {
                let Some((phase, _)) = call.split_once("\")") else { continue };
                if phase_index(phase) < Some(current) {
                    self.fail("honesty", &found.place, format!("calls not_supported for {phase}, which has passed"));
                }
            }
        }
    }

    fn markers_check(&mut self, temporaries: &BTreeMap<String, String>) {
        for found in self.lines_search("markers", MARKER_PATTERN, MARKER_ROOTS) {
            if let Some(message) = marker_problem(&found.text, temporaries) {
                self.fail("markers", &found.place, message);
            }
        }
    }

    /// The lines under `paths` that match `rg`'s `pattern`.
    fn lines_search(&mut self, step: &str, pattern: &str, paths: &[&str]) -> Vec<FoundLine> {
        let shown = ["--line-number", "--no-heading", "--with-filename", "--sort", "path"];
        let options = [shown.as_slice(), &["--glob", THIRD_PARTY_GLOB, pattern]].concat();
        let outcome = self.program_run("rg", &[options.as_slice(), paths].concat());
        // `rg` exits with 1 when nothing matches.
        if !matches!(outcome.code, Some(0 | 1)) {
            let reason = outcome.stderr.lines().next().unwrap_or("no message");
            // It searched less than it was told to, whatever it found.
            self.fail(step, paths[0], format!("rg failed: {reason}"));
            return Vec::new();
        }
        outcome.stdout.lines().filter_map(found_line_parse).collect()
    }

    fn tool_versions_check(&mut self, budgets: &toml::Table) {
        let Some(tools) = budgets.get("tools").and_then(toml::Value::as_table) else {
            return self.fail("tools", BUDGETS_PATH, "has no [tools] table");
        };
        for probe in TOOL_PROBES.iter().filter(|probe| !tools.contains_key(probe.name)) {
            self.fail("tools", probe.name, format!("is not in [tools] of {BUDGETS_PATH}"));
        }
        for (name, required) in tools {
            if let Err(message) = self.tool_check(name, required.as_str().unwrap_or_default()) {
                self.fail("tools", name, message);
            }
        }
    }

    /// Whether the tool on this machine is the version required, or else what is wrong.
    fn tool_check(&self, name: &str, required: &str) -> Result<(), String> {
        let probe = TOOL_PROBES.iter().find(|probe| probe.name == name).ok_or("has no version probe in ci")?;
        let mut program = PathBuf::from(probe.command[0]);
        if let Some(prefix) = probe.prefix {
            let directory = std::env::var_os(prefix).filter(|directory| !directory.is_empty());
            let directory = directory.ok_or_else(|| format!("{prefix} unset"))?;
            program = Path::new(&directory).join(program);
        }
        let outcome = self.program_run(program, &probe.command[1..]);
        let found = if outcome.started { version_in_output(&outcome, probe.before) } else { None };
        let found = found.unwrap_or("none");
        if found == required { Ok(()) } else { Err(format!("{found} found, {required} required")) }
    }

    /// Waits for one of the machine's slots. No step's limit runs yet and no part's time counts the wait.
    fn slot_wait(&mut self) -> Result<Ticket, Failures> {
        // Resolved only here, so that a machine without a place for it has run the checks before it fails.
        let queue = match self.queue.take() {
            Some(queue) => queue,
            None => Queue::machine()?,
        };
        let ticket = queue.ticket_take()?;
        let mut told = false;
        while let Some(runs) = queue.runs_before(&ticket)? {
            if !told {
                let slots = queue.slots;
                self.print(&format!(
                    "ci: waiting until {runs} earlier runs end, this machine works on {slots} at once"
                ));
                told = true;
            }
            std::thread::sleep(POLL);
        }
        self.lap = Instant::now();
        Ok(ticket)
    }

    // ------------------------------------------------------------------------------------------------ builds and tests

    /// The workspace, whose tests turn every feature of `crates/fuzz` on, and that crate without one, as a fuzz wrapper
    /// that reaches no backend builds it.
    fn clippy_check(&mut self) {
        self.clippy_run_on("workspace", &["--workspace", "--all-targets"]);
        self.clippy_run_on("crates/fuzz", &["--package", "fuzz", "--lib"]);
    }

    fn clippy_run_on(&mut self, subject: &str, selection: &[&str]) {
        let options = ["--message-format", "short", "--", "-D", "warnings"];
        let outcome = self.cargo_outcome(&[&["clippy"], selection, &options].concat());
        if outcome.succeeded() {
            return;
        }
        let findings: Vec<ClippyFinding> = outcome.stderr.lines().filter_map(clippy_finding_parse).collect();
        if findings.is_empty() {
            self.fail_with_stderr("clippy", subject, "failed without a finding", &outcome.stderr);
        }
        for finding in findings {
            self.fail("clippy", finding.location, finding.message);
        }
    }

    /// Builds `nya` and exports the path cargo says it built, wherever its target directory is, as `NYA_BIN`.
    fn nya_build(&mut self, release: bool, plan: &Plan) {
        let step = if release { "build-release" } else { "build-debug" };
        let build = nya_build_arguments(release, &plan.targets);
        let outcome =
            self.cargo_outcome(&[build.as_slice(), &["--message-format", "json-render-diagnostics"]].concat());
        if !outcome.succeeded() {
            let message = format!("cargo {} failed", build.join(" "));
            return self.fail_with_stderr(step, "crates/nya", message, &outcome.stderr);
        }
        match executable_built(&outcome.stdout) {
            Some(nya) => self.environment_set("NYA_BIN", &nya),
            None => self.fail(step, "crates/nya", "cargo build names no nya executable"),
        }
    }

    /// Runs the targets, with the workspace's unit tests when `units` is set, passing `--exact --skip` for every listed
    /// test, then the listed tests of each target.
    fn tests_run(&mut self, run: &TestRun, plan: &Plan) {
        if run.units || !run.targets.is_empty() {
            self.tests_unlisted_run(run);
            self.part_end(&format!("{} unlisted", run.step));
        }
        let (beside, listed): (Vec<&GateTest>, Vec<&GateTest>) =
            run.listed.iter().partition(|test| self.test_runs_beside(test, run, plan));
        for test in beside {
            self.test_beside_begin(test, run.step);
        }
        for target in &run.targets {
            let listed: Vec<&GateTest> =
                listed.iter().copied().filter(|test| test.function.target == target.name).collect();
            let alone = self.target_runs_alone(&target.name, plan);
            let golden_runs = self.golden_runs;
            let verdicts = self.tests_judge(run.release, &target.name, &listed, alone, plan.current);
            if target.name == GOLDEN_TARGET && self.golden_runs == golden_runs {
                self.fail(run.step, GOLDEN_TARGET, "did not say that it ran every case, `ci: golden ran <n> cases`");
            }
            for (test, verdict) in listed.iter().zip(verdicts) {
                let run = VerdictOf { step: run.step, release: run.release, current: plan.current };
                self.verdict_report(run, test, verdict);
            }
            self.part_end(&format!("{} {}", run.step, target.name));
        }
    }

    /// Whether each listed test of the target runs alone: a clause measured beside other tests is wrong, and a test may
    /// pass on what another left in its process, which a phase gate's run does not accept.
    fn target_runs_alone(&self, target: &str, plan: &Plan) -> bool {
        plan.alone.iter().any(|alone| alone == target)
            || self.environment_holds("NYA_REFERENCE")
            || self.environment_holds("NYA_GATE")
    }

    /// Only a test marked `slow_passing` runs beside others, and only in debug: the release tests hold wall-time
    /// clauses.
    fn test_runs_beside(&self, test: &GateTest, run: &TestRun, plan: &Plan) -> bool {
        let target = &test.function.target;
        test.slow_mark == Some(SlowMark::Passing)
            && !run.release
            && run.targets.iter().any(|ran| ran.name == *target)
            && !self.target_runs_alone(target, plan)
    }

    /// Starts a test alone, to its end or to the limit of a hanging one.
    fn test_beside_begin(&mut self, test: &GateTest, step: &str) {
        let arguments = [&["test"], tests_packages(false), &["--test", &test.function.target]].concat();
        let mut command = self.cargo_limited_command(&ALONE_LIMITS, &arguments, &[&test.function.name]);
        let process = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        self.beside.push(BesideRun { step: step.to_owned(), test: test.clone(), process });
    }

    /// Waits for the tests that run beside the steps and judges each as any listed test.
    fn tests_beside_await(&mut self, current: usize) {
        for beside in std::mem::take(&mut self.beside) {
            let ended = beside.process.and_then(Child::wait_with_output);
            let outcome = Outcome::from_ended(Path::new("timeout"), ended);
            self.skipped_wall_time_print(&outcome.stdout);
            let run = VerdictOf { step: &beside.step, release: false, current };
            self.verdict_report(run, &beside.test, alone_verdict(&outcome));
        }
    }

    /// The unlisted tests of every target in one call, a target that fails hiding none behind it.
    fn tests_unlisted_run(&mut self, run: &TestRun) {
        let outcome = self.cargo_outcome(&unlisted_arguments(run));
        self.skipped_wall_time_print(&outcome.stdout);
        self.scaling_lines_print(&outcome.stdout);
        let started = targets_started(&outcome.stdout);
        let failed = if outcome.succeeded() { Vec::new() } else { failed_tests_read(&outcome.stdout) };
        for test in &failed {
            self.fail(run.step, &test.name, "failed");
            self.failed_test_explain(run.step, test);
        }
        let mut failures = Failures::default();
        // Without one no target was built, which is one failure and not one for each.
        if !started.is_empty() {
            targets_unfinished_push(run, &started, &mut failures);
        }
        if failed.is_empty() && failures.lines.is_empty() && (started.is_empty() || !outcome.succeeded()) {
            let command = [&["cargo test"], release_flags(run.release)].concat().join(" ");
            self.fail_with_stderr(run.step, "workspace", format!("{command} failed to build or run"), &outcome.stderr);
        }
        self.failures_add(failures);
    }

    fn golden_passes_keep(&mut self, stdout: &str) {
        let Some(passes) = golden_passes_read(stdout) else { return };
        self.golden_runs += 1;
        self.golden_passing = Some(match self.golden_passing.take() {
            None => passes,
            Some(before) => &before & &passes,
        });
    }

    /// The verdict of each listed test of a target, in order; one that does not build fails its own tests only. Those
    /// without a verdict from running together run alone, all of them when `alone` is set. One that may be stopped is
    /// never run with others, so that stopping it loses no other's result.
    fn tests_judge(
        &mut self,
        release: bool,
        target: &str,
        listed: &[&GateTest],
        alone: bool,
        current: usize,
    ) -> Vec<Verdict> {
        if listed.is_empty() {
            return Vec::new();
        }
        let test = [&["test"], release_flags(release), tests_packages(release), &["--test", target]].concat();
        let build = self.cargo_outcome(&[test.as_slice(), &["--no-run"]].concat());
        if !build.succeeded() {
            self.stderr_print(&format!("test {target}"), &build.stderr);
            return vec![Verdict::Failed { output: String::new() }; listed.len()];
        }
        let (stoppable, others): (Vec<&GateTest>, Vec<&GateTest>) =
            listed.iter().partition(|test| self.test_may_be_stopped(test, current));
        let names: Vec<&str> = others.iter().map(|test| test.function.name.as_str()).collect();
        // Without a name libtest would run every test of the target.
        let run_together = !alone && !names.is_empty();
        let mut settled = if run_together { self.tests_run_together(&test, &names) } else { BTreeMap::new() };
        for stoppable in stoppable {
            let name = &stoppable.function.name;
            settled.insert(name.clone(), self.open_test_run(&test, name));
        }
        let mut verdicts = Vec::new();
        for listed in listed {
            let name = &listed.function.name;
            let verdict = settled.remove(name);
            let verdict = verdict.unwrap_or_else(|| self.test_run_alone(&test, name));
            verdicts.push(self.clause_judge(&test, listed, verdict));
        }
        verdicts
    }

    /// Only `fast` stops a test, only one marked `slow_while_open`, and only while its phase has not passed.
    fn test_may_be_stopped(&self, test: &GateTest, current: usize) -> bool {
        self.mode == Mode::Fast
            && test.slow_mark == Some(SlowMark::WhileOpen)
            && phase_index(&test.phase) >= Some(current)
    }

    /// The verdicts that running a target's listed tests together settles. A pass counts only from a process that
    /// exited 0, as it does for a test alone, so the tests that passed beside a failure run together once more without
    /// it.
    fn tests_run_together(&mut self, test: &[&str], names: &[&str]) -> BTreeMap<String, Verdict> {
        let first = self.tests_run_in_one_process(test, names);
        if first.succeeded {
            return first.verdicts;
        }
        let (passed, mut settled): (BTreeMap<_, _>, BTreeMap<_, _>) =
            first.verdicts.into_iter().partition(|(_, verdict)| *verdict == Verdict::Passed);
        if passed.is_empty() {
            return settled;
        }
        let passed: Vec<&str> = passed.keys().map(String::as_str).collect();
        let second = self.tests_run_in_one_process(test, &passed);
        if second.succeeded {
            settled.extend(second.verdicts);
        }
        settled
    }

    /// Runs the tests together in one process. A test has a verdict when it has exactly one result line: one without is
    /// missing or ignored, it ended or hung the process, or another did before it finished; one with more shares its
    /// lines with another process.
    fn tests_run_in_one_process(&mut self, test: &[&str], names: &[&str]) -> ProcessVerdicts {
        let outcome = self.cargo_limited(&["--kill-after", "10s", TOGETHER_LIMIT], test, names);
        let mut results: BTreeMap<&str, Vec<bool>> = BTreeMap::new();
        // Every result line comes before `failures:`, under which libtest repeats what the failed tests printed.
        let lines = outcome.stdout.lines().take_while(|line| *line != "failures:");
        for result in lines.filter_map(result_line_parse) {
            if names.contains(&result.name) {
                results.entry(result.name).or_default().push(result.passed);
            }
        }
        let mut outputs: BTreeMap<String, String> =
            failed_tests_read(&outcome.stdout).into_iter().map(|test| (test.name, test.output)).collect();
        let mut verdicts = BTreeMap::new();
        for (name, passes) in results {
            let [passed] = passes[..] else { continue };
            let output = outputs.remove(name).unwrap_or_default();
            verdicts.insert(name.to_owned(), if passed { Verdict::Passed } else { Verdict::Failed { output } });
        }
        ProcessVerdicts { succeeded: outcome.succeeded(), verdicts }
    }

    /// A test that passed once but for its clause of wall time runs again without the clause where it failed with it: its
    /// mark says nothing of the clause and holds all the rest.
    fn clause_judge(&mut self, test: &[&str], listed: &GateTest, verdict: Verdict) -> Verdict {
        let Verdict::Failed { output } = verdict else { return verdict };
        if listed.passed != PassMark::AllButWallTime || !self.environment_holds("NYA_REFERENCE") {
            return Verdict::Failed { output };
        }
        let environment = self.environment.clone();
        self.environment.insert("NYA_REFERENCE".to_owned(), None);
        let without_clause = self.test_run_alone(test, &listed.function.name);
        self.environment = environment;
        if without_clause == Verdict::Passed { Verdict::ClauseFailed { output } } else { Verdict::Failed { output } }
    }

    fn test_run_alone(&mut self, test: &[&str], name: &str) -> Verdict {
        let outcome = self.cargo_limited(&ALONE_LIMITS, test, &[name]);
        alone_verdict(&outcome)
    }

    /// Runs a test alone that is stopped past the limit of an open one.
    fn open_test_run(&mut self, test: &[&str], name: &str) -> Verdict {
        let limit = format!("{}s", self.open_limit.as_secs());
        let start = Instant::now();
        // KILL at once: cargo ends at the milder signal, and `timeout` with it, before a child that ignores it does.
        let outcome = self.cargo_limited(&["--signal", "KILL", &limit], test, &[name]);
        if outcome.started && !outcome.succeeded() && start.elapsed() >= self.open_limit {
            return Verdict::Stopped;
        }
        alone_verdict(&outcome)
    }

    /// `cargo test ... -- --exact <name>...` under `timeout` with the options `limit`, which kills every process of its
    /// group past the limit.
    fn cargo_limited(&mut self, limit: &[&str], test: &[&str], names: &[&str]) -> Outcome {
        let ended = self.cargo_limited_command(limit, test, names).output();
        let outcome = Outcome::from_ended(Path::new("timeout"), ended);
        self.skipped_wall_time_print(&outcome.stdout);
        self.golden_passes_keep(&outcome.stdout);
        outcome
    }

    fn cargo_limited_command(&self, limit: &[&str], test: &[&str], names: &[&str]) -> Command {
        let cargo = self.cargo.display().to_string();
        self.program_command("timeout", &[limit, &[&cargo], test, &["--", "--exact"], names].concat())
    }

    /// Prints the `ci: skip <test> wall time` line of each clause a test left out, once a run; libtest may have started
    /// it on the line of the test's name.
    fn skipped_wall_time_print(&mut self, stdout: &str) {
        for line in stdout.lines() {
            let Some((_, skipped)) = line.split_once("ci: skip ") else { continue };
            let Some((test, _)) = skipped.split_once(" wall time") else { continue };
            if test.contains(' ') {
                continue;
            }
            let line = wall_time_skipped_line(test);
            if self.clauses_skipped.insert(line.clone()) {
                self.print(&line);
            }
        }
    }

    /// Prints what the scaling gate says of the rows of `[scaling]`, their sum and each that changed, once a run.
    fn scaling_lines_print(&mut self, stdout: &str) {
        for line in stdout.lines() {
            let Some((_, said)) = line.split_once("ci: scaling ") else { continue };
            let line = format!("ci: scaling {said}");
            if self.scaling_said.insert(line.clone()) {
                self.print(&line);
            }
        }
    }

    /// Fails a listed test that is missing, or that fails though its phase or it has passed, or in the gate's run of its
    /// phase; any other is open.
    /// One that failed on the development build is not said again for the release.
    fn verdict_report(&mut self, run: VerdictOf, test: &GateTest, verdict: Verdict) {
        let VerdictOf { step, release, .. } = run;
        let was_said = self.failing.contains(&test.id);
        if matches!(verdict, Verdict::Stopped | Verdict::Failed { .. } | Verdict::ClauseFailed { .. }) {
            let failing = if release { &mut self.failing.in_release } else { &mut self.failing.in_debug };
            failing.insert(test.id.clone());
        }
        if was_said {
            return;
        }
        match verdict {
            Verdict::Passed if test.slow_mark == Some(SlowMark::WhileOpen) => self.slow_test_passed_report(step, test),
            Verdict::Passed => {
                self.passing.insert(test.id.clone());
            }
            Verdict::Stopped => {
                let reason = format!("stopped after {} s", self.open_limit.as_secs());
                self.open_print(&format!("{}, {reason}", test.id));
                self.open.push(OpenTest { id: test.id.clone(), phase: test.phase.clone(), reason });
            }
            Verdict::Missing => self.fail(step, &test.id, "is listed but does not exist"),
            Verdict::ClauseFailed { output } => {
                let unheld = GateTest { passed: PassMark::Nothing, ..test.clone() };
                self.failure_report(run, &unheld, output);
            }
            Verdict::Failed { output } => self.failure_report(run, test, output),
        }
    }

    fn failure_report(&mut self, run: VerdictOf, test: &GateTest, output: String) {
        let VerdictOf { step, current, .. } = run;
        let TestFunction { target, name } = test.function.clone();
        let failed = FailedTest { target, name, output };
        let is_gate = self.environment_holds("NYA_GATE");
        let Some(reason) = test_failure_reason(test, current, is_gate) else {
            self.open_print(&test.id);
            let reason = reason_lines(&failed, OPEN_REASON_LINES_MAX).join(" ");
            let reason = reason.chars().take(STDERR_LINE_LENGTH_MAX).collect();
            return self.open.push(OpenTest { id: test.id.clone(), phase: test.phase.clone(), reason });
        };
        self.fail(step, &test.id, reason);
        self.failed_test_explain(step, &failed);
    }

    fn open_print(&mut self, test: &str) {
        if self.prints_open {
            self.print(&format!("ci: open {test}"));
        }
    }

    /// Prints why a failed test failed and the file that holds all it printed, as lines that count as no failure.
    fn failed_test_explain(&mut self, step: &str, test: &FailedTest) {
        if test.output.is_empty() {
            return;
        }
        let mut lines = reason_lines(test, STDERR_LINES_MAX - 1).join("\n");
        let kept = match output_keep(&self.root, step, test) {
            Ok(path) => format!("the whole output is in {path}"),
            Err(error) => format!("the whole output cannot be kept: {error}"),
        };
        lines.push('\n');
        lines.push_str(&kept);
        self.stderr_print(step, &lines);
    }

    /// A marked test that passes is not open. `fast` fails it, since a pass within the limit needs no mark; `full`,
    /// which ran it to its end, says so.
    fn slow_test_passed_report(&mut self, step: &str, test: &GateTest) {
        let message = format!("passes, so its slow_while_open in {REQUIREMENTS_PATH} is to go");
        match self.mode {
            Mode::Fast => self.fail(step, &test.id, message),
            Mode::Full => self.print(&format!("ci: slow {} {message}", test.id)),
        }
    }

    /// The Neovim plugin's headless test, R-402, from P0 by the designer's decision: a missing `nvim` fails, never
    /// skips; each `FAIL <check>` line the test prints is one failure, and a failing run that prints none is one.
    fn nvim_plugin_test(&mut self) {
        let arguments = ["--headless", "--clean", "--cmd", "set rtp^=editors/nvim", "-l", NVIM_TEST_PATH];
        let outcome = self.program_run("nvim", &arguments);
        if !outcome.started {
            return self.fail("nvim", "editors/nvim", "nvim missing");
        }
        if outcome.succeeded() {
            return;
        }
        let printed = format!("{}\n{}", outcome.stdout, outcome.stderr);
        let failed = printed.lines().filter_map(|line| line.strip_prefix("FAIL "));
        let checks: Vec<&str> = failed.filter(|check| !nvim_line_is_total(check)).collect();
        if checks.is_empty() {
            let code = outcome.code.map_or_else(|| "by a signal".to_owned(), |code| code.to_string());
            self.fail("nvim", NVIM_TEST_PATH, format!("exit {code}: {}", last_line_said(&printed)));
        }
        for check in checks {
            self.fail("nvim", NVIM_TEST_PATH, check);
        }
    }

    // ------------------------------------------------------------------------------------------------------------ full

    /// `full`'s wall-time clauses hold only on the idle reference machine of `benches/budgets.toml`: its CPU, and no
    /// other session's `fence` job running. There `NYA_REFERENCE=1` lets them run; elsewhere they print `ci: skip
    /// <test> wall time` and the rest of the run holds. Load that bypasses `fence` is the operator's to keep off.
    fn reference_machine_detect(&mut self, budgets: &toml::Table) {
        let cpu = budgets.get("reference_machine").and_then(|machine| machine.get("cpu")?.as_str());
        let Some(cpu) = cpu else {
            return self.fail("reference", BUDGETS_PATH, "[reference_machine] has no cpu");
        };
        let model = cpu.split(',').next().unwrap_or_default().trim();
        match self.reference_machine_problem(model) {
            None => self.environment_set("NYA_REFERENCE", "1"),
            Some(problem) => {
                self.print(&format!("ci: skip reference {problem}, so the wall-time clauses do not run"));
            }
        }
    }

    /// Why this machine is not the idle one whose CPU is `model`.
    fn reference_machine_problem(&self, model: &str) -> Option<String> {
        let information = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let host = information.lines().find(|line| line.starts_with("model name")).unwrap_or_default();
        let host = host.rsplit(':').next().unwrap_or_default().trim();
        if !host.starts_with(model) {
            return Some(format!("{host} is not {model}"));
        }
        match self.fence_jobs_other() {
            None => Some("cannot list fence jobs".to_owned()),
            Some(0) => None,
            Some(others) => Some(format!("{others} other fence jobs run")),
        }
    }

    /// The `fence` jobs running beside this run: the scopes `fence` starts, whose command begins `choom -n 1000`, but
    /// the ones this run's own process chain sits in; `None` when they cannot be listed.
    fn fence_jobs_other(&self) -> Option<usize> {
        let own_units = own_systemd_units()?;
        let list = ["--user", "list-units", "--type=scope", "--state=running", "--no-legend", "--plain", "run-*"];
        let listed = self.program_run("systemctl", &list);
        if !listed.succeeded() {
            return None;
        }
        let jobs = listed.stdout.lines().filter(|line| line.contains("choom -n 1000 "));
        let units = jobs.filter_map(|line| line.split_whitespace().next());
        Some(units.filter(|unit| !own_units.contains(*unit)).count())
    }

    /// The listed tests under `--cfg shuttle`, which maps the `sync` facade to the `shuttle` crate, COMPILER_SPEC,
    /// Deterministic simulation with seeds and faults, built in release into a target directory of their own. A name in
    /// `[package.metadata.ci] shuttle` that `tests/requirements.toml` does not list fails, so no shuttle test skips
    /// unseen.
    fn shuttle_tests_run(&mut self, inputs: &RunInputs) {
        let plan = &inputs.plan;
        let shuttle_tests = &inputs.shuttle_tests;
        let is_listed = |name: &str| shuttle_tests.iter().any(|test| test.id == name);
        let unlisted: Vec<&String> = inputs.shuttle_names.iter().filter(|name| !is_listed(name)).collect();
        if !unlisted.is_empty() {
            for name in unlisted {
                self.fail("shuttle", name, "is in [package.metadata.ci] shuttle but no requirement lists it");
            }
            return;
        }
        if shuttle_tests.is_empty() {
            return self.print("ci: skip shuttle");
        }
        let holds_shuttle_test = |target: &str| shuttle_tests.iter().any(|test| test.function.target == target);
        let targets = plan.targets.iter().filter(|target| holds_shuttle_test(&target.name)).collect();
        let skipped: Vec<GateTest> =
            inputs.tests.iter().filter(|test| holds_shuttle_test(&test.function.target)).cloned().collect();
        let run =
            TestRun { step: "shuttle", release: true, units: false, targets, listed: shuttle_tests, skipped: &skipped };
        let environment = self.environment.clone();
        self.environment_set("RUSTFLAGS", SHUTTLE_FLAGS);
        self.environment_set("CARGO_TARGET_DIR", SHUTTLE_TARGET_PATH);
        self.tests_run(&run, plan);
        self.environment = environment;
    }

    /// The simulation driver in release, so the replay line a full-tier failure prints runs the shipped build. Skipped
    /// while the driver has no source.
    fn simulation_driver_build(&mut self) {
        if !self.root.join(NYA_SIM_PATH).exists() {
            return self.print("ci: skip nya-sim");
        }
        let build = ["build", "--release", "--package", "cli", "--features", "simulation", "--bin", "nya-sim"];
        let outcome = self.cargo_outcome(&build);
        if !outcome.succeeded() {
            let message = format!("cargo {} failed", build.join(" "));
            self.fail_with_stderr("nya-sim", NYA_SIM_PATH, message, &outcome.stderr);
        }
    }

    fn mutants_check(&mut self, current: usize) {
        if Some(current) < phase_index("P2") {
            return self.print("ci: skip mutants");
        }
        let message = "cargo-mutants over the checker, resolver, expansion and lowering lands with P2";
        self.fail("mutants", "crates", message);
    }

    /// Runs an xtask command that judges by the listed tests that failed.
    fn failing_tests_judge(&mut self, command: &[&str]) {
        let failing = self.failing.clone();
        let mut arguments = [command, &["--mode", self.mode.name(), "--failing"]].concat();
        arguments.extend(failing.in_debug.iter().map(String::as_str));
        if !failing.in_release.is_empty() {
            arguments.push("--failing-release");
            arguments.extend(failing.in_release.iter().map(String::as_str));
        }
        self.xtask_command_run(&arguments);
    }

    // --------------------------------------------------------------------------------------------------------- the end

    /// The days remaining of the phase's timebox. At twice the timebox the phase stops for a dated decision that cuts,
    /// splits or extends it, and the run fails until the header's `timebox_decision` is dated on or after that day.
    fn timebox_check(&mut self, phase: &str, header: &BTreeMap<String, String>, today: &str) {
        let header_day = |key: &str| header.get(key).and_then(|day| day_parse(day));
        let timebox = header.get("timebox_days").and_then(|days| days.parse::<i64>().ok());
        let unread = "its header's started or timebox_days, or `date`, does not read";
        let Some(started) = header_day("started") else { return self.fail("timebox", TODO_PATH, unread) };
        let Some(timebox) = timebox else { return self.fail("timebox", TODO_PATH, unread) };
        let Some(today) = day_parse(today) else { return self.fail("timebox", TODO_PATH, unread) };
        let elapsed = today - started;
        let remaining = timebox - elapsed;
        let designer = header.get("designer_days").map_or("0", String::as_str);
        self.print(&format!("ci: {phase} days remaining {remaining} of {timebox}, designer days {designer}"));
        let stop = started + 2 * timebox;
        let decided = header_day("timebox_decision").is_some_and(|day| day >= stop);
        if today < stop || decided {
            return;
        }
        let message = format!(
            "{phase} ran {elapsed} days, twice its timebox, and needs `timebox_decision:` dated {} or later, \
             cutting, splitting or extending it",
            day_format(stop)
        );
        self.fail("timebox", TODO_PATH, message);
    }

    /// Marks each listed test that this run is the first to see pass, last of all, since the change the steps judged does
    /// not hold the marks. One that left its clause of wall time out is marked as passed but for that, and one that
    /// passed in a build failed where another build has it failing.
    fn passes_mark(&mut self, inputs: &RunInputs) -> Result<(), Failures> {
        let listed = inputs.tests.iter().chain(&inputs.shuttle_tests);
        let mut first_passes = BTreeMap::new();
        for test in listed.filter(|test| self.passing.contains(&test.id) && !self.failing.contains(&test.id)) {
            let function = test.function.name.rsplit("::").next().unwrap_or_default();
            let skipped = self.clauses_skipped.contains(&wall_time_skipped_line(function));
            let mark = if skipped { PassMark::AllButWallTime } else { PassMark::Whole };
            if mark > test.passed {
                first_passes.insert(test.id.as_str(), mark);
            }
        }
        if first_passes.is_empty() {
            return Ok(());
        }
        let marked = requirements_mark(&self.file_read(REQUIREMENTS_PATH)?, &first_passes);
        list_replace(&self.root, REQUIREMENTS_PATH, &marked)?;
        for (test, mark) in first_passes {
            let left_out = if mark == PassMark::Whole { "" } else { " but for its clause of wall time" };
            self.print(&format!("ci: passed {test}{left_out}, marked in {REQUIREMENTS_PATH}"));
        }
        Ok(())
    }

    fn golden_passes_mark(&mut self) -> Result<(), Failures> {
        let passing = self.golden_passing.take().unwrap_or_default();
        if passing.is_empty() {
            return Ok(());
        }
        let listed = golden_mark(&self.file_read(GOLDEN_PASSING_PATH)?, &passing);
        list_replace(&self.root, GOLDEN_PASSING_PATH, &listed)?;
        self.print(&format!("ci: passed {} golden cases more, listed in {GOLDEN_PASSING_PATH}", passing.len()));
        Ok(())
    }

    /// Writes the open tests of the run to their file and counts them.
    fn open_tests_list(&mut self) {
        match open_tests_write(&self.root, &self.open) {
            Ok(path) if !self.open.is_empty() => {
                let counts = open_tests_line(&self.open);
                self.print(&format!("ci: open {} listed tests, {counts}: {path}", self.open.len()));
            }
            Ok(_) => {}
            Err(error) => self.fail("open", "target", error),
        }
    }

    /// What the run took, and each part of a second or more, the longest first.
    fn part_times_print(&mut self) {
        let total: Duration = self.times.iter().map(|time| time.duration).sum();
        let mut parts: Vec<&PartTime> = self.times.iter().filter(|time| time.duration.as_secs() > 0).collect();
        parts.sort_by_key(|time| std::cmp::Reverse(time.duration));
        let parts: String = parts.iter().map(|time| format!(", {} {} s", time.part, time.duration.as_secs())).collect();
        self.print(&format!("ci: took {} s{parts}", total.as_secs()));
    }

    fn tests_left_out_print(&mut self, inputs: &RunInputs) {
        let full_tier = inputs.tests.iter().filter(|test| target_is_full(&inputs.plan.targets, &test.function.target));
        let left_out = full_tier.chain(&inputs.shuttle_tests);
        if let Some(line) = not_run_line(left_out.map(|test| test.function.target.as_str())) {
            self.print(&line);
        }
    }

    // ------------------------------------------------------------------------------------------------------- processes

    /// An xtask command as a process of its own, whose `ci: ` lines are the step's. A line the run has said, a finding
    /// of a check that runs twice, is said and counted once.
    fn xtask_command_run(&mut self, arguments: &[&str]) {
        let outcome = self.program_run(&self.xtask, arguments);
        let mut failed = false;
        for line in outcome.stdout.lines().filter(|line| line.starts_with("ci: ")) {
            let failure = !outcome.succeeded() && line.starts_with("ci: FAIL");
            failed |= failure;
            if self.lines_said.insert(line.to_owned()) {
                self.failures += usize::from(failure);
                self.print(line);
            }
        }
        if !outcome.succeeded() && !failed {
            self.fail(arguments[0], "xtask", last_line_said(&outcome.stderr));
        }
    }

    fn cargo_outcome(&self, arguments: &[&str]) -> Outcome {
        self.program_run(&self.cargo, arguments)
    }

    fn program_run(&self, program: impl AsRef<Path>, arguments: &[&str]) -> Outcome {
        let ended = self.program_command(&program, arguments).output();
        Outcome::from_ended(program.as_ref(), ended)
    }

    fn program_command(&self, program: impl AsRef<Path>, arguments: &[&str]) -> Command {
        let mut command = Command::new(program.as_ref());
        command.args(arguments).current_dir(&self.root).stdin(Stdio::null());
        for (name, value) in &self.environment {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
    }

    fn environment_set(&mut self, name: &str, value: &str) {
        self.environment.insert(name.to_owned(), Some(value.to_owned()));
    }

    fn environment_holds(&self, name: &str) -> bool {
        self.environment.get(name).is_some_and(Option::is_some)
    }

    fn file_read(&self, path: &str) -> Result<String, Failures> {
        fs::read_to_string(self.root.join(path)).map_err(|error| Failures::one("read", path, error))
    }

    // ---------------------------------------------------------------------------------------------- lines and failures

    /// Ends a part of the run, which began where the one before it ended.
    fn part_end(&mut self, part: &str) {
        let now = Instant::now();
        self.times.push(PartTime { part: part.to_owned(), duration: now - self.lap });
        self.lap = now;
    }

    fn fail(&mut self, step: &str, location: &str, message: impl std::fmt::Display) {
        self.failures_add(Failures::one(step, location, message));
    }

    /// A failure of a command that names no finding of its own, then the last lines it wrote to standard error.
    fn fail_with_stderr(&mut self, step: &str, location: &str, message: impl std::fmt::Display, stderr: &str) {
        self.fail(step, location, message);
        self.stderr_print(step, stderr);
    }

    fn stderr_print(&mut self, step: &str, stderr: &str) {
        for line in stderr_lines_last(step, stderr) {
            self.print(&line);
        }
    }

    fn failures_add(&mut self, failures: Failures) {
        self.failures += failures.lines.len();
        for line in failures.lines {
            self.print(&line);
        }
    }

    fn print(&mut self, line: &str) {
        // A gate running these tests would relay the lines as its own.
        #[cfg(test)]
        self.printed.push(line.to_owned());
        #[cfg(not(test))]
        line_print(line);
    }
}

// -------------------------------------------------------------------------------------------------- reading the inputs

/// The `<key>: <value>` lines of `TODO.md` up to its first empty line.
fn todo_header(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(": "))
        .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
        .collect()
}

/// Why the failure of a listed test fails the run; `None` where the test is open.
fn test_failure_reason(test: &GateTest, current: usize, is_gate: bool) -> Option<String> {
    let phase = phase_index(&test.phase);
    if phase < Some(current) {
        return Some(format!("fails, and {} has passed", test.phase));
    }
    if is_gate && phase == Some(current) {
        return Some(format!("fails, and this run is the gate of {}", test.phase));
    }
    test.passed.is_held().then(|| format!("fails, and it passed once, as its row in {REQUIREMENTS_PATH} says"))
}

fn wall_time_skipped_line(test: &str) -> String {
    format!("ci: skip {test} wall time")
}

/// The verdict of a test that ran alone, to its end or to the limit of a hanging one.
fn alone_verdict(outcome: &Outcome) -> Verdict {
    if !outcome.succeeded() {
        return Verdict::Failed { output: format!("{}{}", outcome.stdout, outcome.stderr) };
    }
    if outcome.stdout.contains("1 passed") { Verdict::Passed } else { Verdict::Missing }
}

/// The listed tests a declared target owns; `cargo xtask trace` fails every other.
fn gate_tests(targets: &[TestTarget], listed: &[ListedTest]) -> Vec<GateTest> {
    let gate_test = |test: &ListedTest| {
        let function = listed_function(targets, test).ok()?;
        Some(GateTest {
            id: test.id.clone(),
            phase: test.phase.clone(),
            function,
            slow_mark: test.slow_mark,
            passed: test.passed,
        })
    };
    listed.iter().filter_map(gate_test).collect()
}

/// The rows of PROJECT_SPEC's temporaries table whose phase has not passed or come, each name with its phase.
fn temporaries_allowed(specification: &str, current: usize) -> BTreeMap<String, String> {
    let mut allowed = BTreeMap::new();
    for line in specification.lines().filter(|line| line.starts_with("| `")) {
        let cells = table_row_cells(line);
        let [name, phase, ..] = cells.as_slice() else { continue };
        let Some(name) = name.strip_prefix('`').and_then(|name| name.strip_suffix('`')) else { continue };
        let is_marker_name = name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_');
        if is_marker_name && phase_index(phase) > Some(current) {
            allowed.insert(name.to_owned(), phase.clone());
        }
    }
    allowed
}

// --------------------------------------------------------------------------------------- reading what the checks print

struct FoundLine {
    place: String,
    text: String,
}

/// A line of `rg`, `<path>:<line>:<text>`.
fn found_line_parse(line: &str) -> Option<FoundLine> {
    let (path, rest) = line.split_once(':')?;
    let (number, text) = rest.split_once(':')?;
    Some(FoundLine { place: format!("{path}:{number}"), text: text.to_owned() })
}

struct TemporaryMarker<'a> {
    name: &'a str,
    phase: &'a str,
}

/// Why a line `MARKER_PATTERN` matched fails; `None` for a temporary its open row allows and for a line whose only
/// marker is the name of `TODO.md`, the file that holds where work stands.
fn marker_problem(line: &str, temporaries: &BTreeMap<String, String>) -> Option<String> {
    let line = line.replace(TODO_NAME, "");
    if line.contains(IGNORED) {
        return Some("an ignored test".to_owned());
    }
    if let Some(marker) = temporary_marker_parse(&line) {
        let name = marker.name;
        return match temporaries.get(name) {
            None => Some(format!("{TEMPORARY}{name}) has no open row in the temporaries table")),
            Some(row) if row != marker.phase => Some(format!("{TEMPORARY}{name}) is removed at {row}")),
            Some(_) => None,
        };
    }
    if text_names_word(&line, "temporary") && line.contains(TEMPORARY) {
        return Some(format!("a temporary marker is `// {TEMPORARY}<name>): until P<n>`"));
    }
    if MARKERS.iter().any(|marker| text_names_word(&line, marker)) {
        let [first, second, third, last] = MARKERS;
        return Some(format!("a {first}, {second}, {third} or {last} marker"));
    }
    None
}

/// The first well-formed marker of a temporary in the line: its name and the phase that removes it.
fn temporary_marker_parse(line: &str) -> Option<TemporaryMarker<'_>> {
    line.split(TEMPORARY).skip(1).find_map(|rest| {
        let (name, after) = rest.split_once(')')?;
        let until = after.strip_prefix(": until ")?;
        let phase = until.split(|character: char| !character.is_ascii_alphanumeric()).next()?;
        phase_index(phase).is_some().then_some(TemporaryMarker { name, phase })
    })
}

/// The version after `before` in what a tool printed.
fn version_in_output<'a>(outcome: &'a Outcome, before: &str) -> Option<&'a str> {
    let mut printed = outcome.stdout.lines().chain(outcome.stderr.lines());
    printed.find_map(|line| version_after(line, before))
}

/// The version that stands after `before` in a line, up to a space or a `/`.
fn version_after<'line>(line: &'line str, before: &str) -> Option<&'line str> {
    let (_, version) = line.split_once(before)?;
    version.trim_start().split(|character: char| character.is_whitespace() || character == '/').next()
}

#[derive(Debug, PartialEq, Eq)]
struct ClippyFinding<'a> {
    location: &'a str,
    message: &'a str,
}

/// A short-format compiler message, `<file>:<line>:<column>: error[E0277]: <message>`, its code optional.
fn clippy_finding_parse(line: &str) -> Option<ClippyFinding<'_>> {
    let (location, finding) = line.split_once(": ")?;
    let (file_and_row, column) = location.rsplit_once(':')?;
    let (file, row) = file_and_row.rsplit_once(':')?;
    let is_number = |text: &str| text.parse::<u32>().is_ok();
    if file.contains([' ', ':']) || !is_number(row) || !is_number(column) {
        return None;
    }
    let (level_and_code, message) = finding.split_once(": ")?;
    let level = level_and_code.split('[').next()?;
    matches!(level, "error" | "warning").then_some(ClippyFinding { location, message })
}

/// The `nya` that cargo's JSON messages name, among the test targets built in the same call, which end in any order.
fn executable_built(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let target = &message["target"];
        if message["reason"] == "compiler-artifact"
            && target["name"] == "nya"
            && target["kind"][0] == "bin"
            && let Some(executable) = message["executable"].as_str()
        {
            return Some(executable.to_owned());
        }
    }
    None
}

// ---------------------------------------------------------------------------------------- reading what the tests print

fn release_flags(release: bool) -> &'static [&'static str] {
    if release { &["--release"] } else { &[] }
}

/// The packages that every test call names. Cargo builds a dependency with the features that all the packages of a call
/// ask of it, so two calls that name others compile the compiler twice. The development build has the workspace's unit
/// tests; in release the benches are built as those of the one package are.
pub fn tests_packages(release: bool) -> &'static [&'static str] {
    if release { &["--package", TESTS_PACKAGE] } else { &["--workspace"] }
}

/// The arguments that have cargo build `nya`. The shipped build is one of its own. The development build takes the
/// libraries that the tests are built with: their profile, the workspace's features, and those that tests alone ask
/// for, which cargo adds as soon as the call names a test target beside.
pub fn nya_build_arguments(release: bool, targets: &[TestTarget]) -> Vec<&str> {
    if release {
        return vec!["build", "--release", "--package", "nya", "--bin", "nya"];
    }
    let mut arguments = vec!["build", "--profile", "test", "--workspace", "--bin", "nya"];
    let beside = targets.iter().find(|target| target.tier.runs_in_debug());
    arguments.extend(beside.into_iter().flat_map(|target| ["--test", target.name.as_str()]));
    arguments
}

/// The arguments that have cargo run every test of the run's targets but the listed ones.
fn unlisted_arguments<'a>(run: &'a TestRun) -> Vec<&'a str> {
    let mut arguments = vec!["test", "--no-fail-fast", "--config", TARGET_RUNNER];
    arguments.extend(release_flags(run.release));
    arguments.extend(tests_packages(run.release));
    if run.units {
        arguments.extend(["--lib", "--bins"]);
    }
    for target in &run.targets {
        arguments.extend(["--test", &target.name]);
    }
    arguments.extend(["--", "--exact"]);
    for test in run.listed.iter().chain(run.skipped) {
        arguments.extend(["--skip", &test.function.name]);
    }
    arguments
}

/// A test process that started. A package's library and binary may share a name.
struct StartedTarget<'a> {
    package: &'a str,
    name: &'a str,
    /// Whether it printed its summary.
    ended: bool,
}

fn targets_started(stdout: &str) -> Vec<StartedTarget<'_>> {
    let mut targets: Vec<StartedTarget> = Vec::new();
    for line in stdout.lines() {
        if let Some((package, executable)) = line.strip_prefix(TARGET_LINE).and_then(|rest| rest.split_once(' ')) {
            // Cargo ends the name of the executable with `-<hash>`.
            let name = executable.rsplit_once('-').map_or(executable, |(name, _hash)| name);
            targets.push(StartedTarget { package, name, ended: false });
        } else if let Some(running) = targets.last_mut() {
            running.ended |= line.starts_with("test result: ");
        }
    }
    targets
}

/// Fails each target of the run that never started, and each that started and printed no summary line: it ended early,
/// whatever its exit code, and what it had left to run is not run.
fn targets_unfinished_push(run: &TestRun, started: &[StartedTarget], failures: &mut Failures) {
    for target in &run.targets {
        if !started.iter().any(|started| started.package == TESTS_PACKAGE && started.name == target.name) {
            failures.push(run.step, format!("{TESTS_PACKAGE} {}", target.name), "was not run");
        }
    }
    for target in started.iter().filter(|target| !target.ended) {
        let message = "ended without results, so some of its unlisted tests did not run";
        failures.push(run.step, format!("{} {}", target.package, target.name), message);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct TestResult<'a> {
    pub name: &'a str,
    pub passed: bool,
}

/// libtest's `test <name> ... ok` or `... FAILED`.
pub fn result_line_parse(line: &str) -> Option<TestResult<'_>> {
    let (name, result) = line.strip_prefix("test ")?.split_once(" ... ")?;
    let name = name.strip_suffix(" - should panic").unwrap_or(name);
    match result {
        "ok" => Some(TestResult { name, passed: true }),
        "FAILED" => Some(TestResult { name, passed: false }),
        _ => None,
    }
}

/// Whether what follows `FAIL ` is the Neovim test's closing `<n> checks, <m> failed`.
fn nvim_line_is_total(check: &str) -> bool {
    check.split_once(" checks, ").is_some_and(|(count, _)| count.parse::<u32>().is_ok())
}

/// The systemd units this process and those above it sit in; `None` when `/proc` does not say.
fn own_systemd_units() -> Option<BTreeSet<String>> {
    let mut units = BTreeSet::new();
    let mut process: u32 = std::process::id();
    while process > 1 {
        let groups = fs::read_to_string(format!("/proc/{process}/cgroup")).ok()?;
        let unit = groups.lines().next().and_then(|line| line.rsplit('/').next());
        units.extend(unit.map(str::to_owned));
        // `<pid> (<name>) <state> <ppid> ...`, the name free to hold spaces and parentheses.
        let status = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
        let (_, after_name) = status.rsplit_once(") ")?;
        process = after_name.split(' ').nth(1)?.parse().ok()?;
    }
    Some(units)
}

// ------------------------------------------------------------------------------------------------------------- the end

/// The days from 1970-01-01 to a `YYYY-MM-DD` of the Gregorian calendar.
fn day_parse(text: &str) -> Option<i64> {
    let parts: Vec<i64> = text.split('-').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let [year, month, day] = parts.as_slice() else { return None };
    if text.len() != 10 || !(1..=12).contains(month) || !(1..=31).contains(day) {
        return None;
    }
    // Years start in March, so a leap day is a year's last, and each five months from there hold 153 days.
    let year = if *month <= 2 { year - 1 } else { *year };
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    Some(365 * year + year / 4 - year / 100 + year / 400 + day_of_year - 719_468)
}

/// The `YYYY-MM-DD` of a day from 1970-01-01 on.
fn day_format(day: i64) -> String {
    let first_of = |year: i64, month: i64| day_parse(&format!("{year:04}-{month:02}-01"));
    let has_begun = |year: i64, month: i64| first_of(year, month).is_some_and(|first| first <= day);
    let year = (1970..=1970 + day / 365).rev().find(|year| has_begun(*year, 1)).unwrap_or(1970);
    let month = (1..=12).rev().find(|month| has_begun(year, *month)).unwrap_or(1);
    let day_of_month = day - first_of(year, month).unwrap_or(day) + 1;
    format!("{year:04}-{month:02}-{day_of_month:02}")
}

/// How many listed tests a fast run left out, given the target of each, and the command that judges them.
fn not_run_line<'a>(targets: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for target in targets {
        *counts.entry(target).or_default() += 1;
    }
    if counts.is_empty() {
        return None;
    }
    let total: usize = counts.values().sum();
    let counts: Vec<String> = counts.iter().map(|(target, count)| format!("{target} {count}")).collect();
    let judged = "cargo xtask parent --tier full compares the full tier with the parent";
    Some(format!("ci: not run {total} listed tests, {}; {judged}", counts.join(", ")))
}

// ------------------------------------------------------------------------------------------------------ standard error

/// The last lines a failed command wrote to standard error that say something, each marked as `step`'s, so that none
/// reads as a failure of its own.
pub fn stderr_lines_last(step: &str, stderr: &str) -> Vec<String> {
    let written: Vec<&str> = stderr.lines().map(str::trim_end).filter(|line| !line.is_empty()).collect();
    let last = &written[written.len().saturating_sub(STDERR_LINES_MAX)..];
    let mut marked = Vec::new();
    for line in last {
        let shown: String = line.chars().take(STDERR_LINE_LENGTH_MAX).collect();
        marked.push(format!("ci: stderr {step}: {shown}"));
    }
    marked
}

/// The last line that says something, for a command that failed without a finding of its own.
fn last_line_said(text: &str) -> &str {
    text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("no output")
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::change::scratch::{Scratch, program_write, write};
    use crate::traceability::Tier;

    /// A run over a scratch tree, its `cargo` and `xtask` shell scripts that append their arguments to `cargo.log` and
    /// `xtask.log` before their body.
    fn stand_in(name: &str, mode: Mode, cargo: &str, xtask: &str) -> (Scratch, Ci) {
        let scratch = Scratch::new(name);
        let root = fs::canonicalize(&scratch.0).expect("the scratch directory exists");
        fs::create_dir(root.join("bin")).expect("the directory is made");
        for (program, body) in [("cargo", cargo), ("xtask", xtask)] {
            let script = format!("#!/bin/sh\necho \"$*\" >> {program}.log\n{body}\n");
            program_write(&root.join("bin").join(program), &script);
        }
        let queue = Queue { directory: root.join("slots"), slots: 1 };
        let ci = Ci::new(
            root.clone(),
            root.join("bin/cargo"),
            root.join("bin/xtask"),
            mode,
            Some(queue),
            std::iter::empty(),
        );
        (scratch, ci)
    }

    fn calls(ci: &Ci, program: &str) -> Vec<String> {
        ci.file_read(&format!("{program}.log")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    fn failing_in_debug(ci: &Ci) -> Vec<&str> {
        ci.failing.in_debug.iter().map(String::as_str).collect()
    }

    fn gate_test(name: &str, phase: &str) -> GateTest {
        let function = TestFunction { target: "t".to_owned(), name: name.to_owned() };
        GateTest {
            id: format!("tests/t.rs::{name}"),
            phase: phase.to_owned(),
            function,
            slow_mark: None,
            passed: PassMark::Nothing,
        }
    }

    fn slow_test(name: &str, phase: &str) -> GateTest {
        GateTest { slow_mark: Some(SlowMark::WhileOpen), ..gate_test(name, phase) }
    }

    fn plan(alone: &[&str]) -> Plan {
        let targets = vec![TestTarget { name: "t".to_owned(), path: "tests/t.rs".to_owned(), tier: Tier::Fast }];
        Plan { current: 1, targets, alone: alone.iter().map(|name| (*name).to_owned()).collect() }
    }

    fn listed_run(ci: &mut Ci, listed: &[GateTest], plan: &Plan) {
        let targets = plan.targets.iter().collect();
        let run = TestRun { step: "test", release: false, units: false, targets, listed, skipped: &[] };
        ci.tests_run(&run, plan);
    }

    #[test]
    fn new_clears_every_variable_that_steers_a_test_or_a_build() {
        let kept = [
            "CARGO_HOME",
            "CARGO_INSTALL_ROOT",
            "CARGO_TARGET_DIR",
            "GIT_AUTHOR_NAME",
            "NYA_CI_DEVENV",
            "NYA_COMPILER_CACHE",
            "NYA_C_LIBRARY_HEADERS",
            "NYA_FENCED",
            "NYA_FUZZ_TOOLCHAIN",
            "NYA_PRLIMIT",
            "NYA_SDL3",
            "NYA_VULKAN_DRIVER",
            "NYA_VULKAN_HEADERS",
            "NYA_VULKAN_LAYERS",
            "NYA_VULKAN_LOADER",
            "PATH",
            "RUST_BACKTRACE",
        ];
        let steering = [
            "ASAN_OPTIONS",
            "CARGO_ALIAS_XTASK",
            "CARGO_BUILD_RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_INCREMENTAL",
            "CARGO_PROFILE_DEV_DEBUG_ASSERTIONS",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
            "CARGO_TERM_QUIET",
            "CLIPPY_CONF_DIR",
            "DIVAN_SAMPLE_COUNT",
            "GIT_DIR",
            "GIT_INDEX_FILE",
            "GUNGRAUN_CALLGRIND_ARGS",
            "LD_LIBRARY_PATH",
            "NYA_BLESS",
            "NYA_COMPILER_LOG",
            "NYA_GATE",
            "NYA_SEED",
            "RIPGREP_CONFIG_PATH",
            "RUSTC_WRAPPER",
            "RUSTDOCFLAGS",
            "RUSTFLAGS",
            "RUST_MIN_STACK",
            "RUST_TEST_THREADS",
            "SOURCE_DATE_EPOCH",
            "VALGRIND_OPTS",
        ];
        let inherited = kept.iter().chain(&steering).chain(&["NYA_CI"]).map(|name| (*name).to_owned());
        let queue = Queue { directory: "slots".into(), slots: 1 };
        let ci = Ci::new(".".into(), "cargo".into(), "xtask".into(), Mode::Fast, Some(queue), inherited);
        let cleared: Vec<&String> =
            ci.environment.iter().filter(|(_, value)| value.is_none()).map(|(n, _)| n).collect();
        assert_eq!(cleared, steering);
        assert_eq!(ci.environment.get("NYA_CI"), Some(&Some("fast".to_owned())));
        assert!(kept.iter().all(|name| !ci.environment.contains_key(*name)));
    }

    /// Nix's shell exports 1980-01-01 as `SOURCE_DATE_EPOCH`, which `crates/nya/build.rs` would record as every build's
    /// time, R-010; the gate clears the variable, so only the shell's own definition shows what a build by hand sees.
    #[test]
    fn the_devenv_leaves_a_build_its_commits_time_and_runs_no_script() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../devenv.nix");
        let shell = fs::read_to_string(path).expect("devenv.nix reads");
        assert!(shell.lines().any(|line| line.trim() == "enterShell = \"unset SOURCE_DATE_EPOCH\";"), "{shell}");
        assert!(!shell.lines().any(|line| line.trim_start().starts_with("scripts")), "{shell}");
    }

    #[test]
    fn simulation_driver_build_builds_the_driver_once_it_has_a_source() {
        let (_scratch, mut ci) = stand_in("ci-nya-sim", Mode::Full, "exit 1", "");
        ci.simulation_driver_build();
        assert_eq!(ci.printed, ["ci: skip nya-sim"]);
        assert!(calls(&ci, "cargo").is_empty());
        write(&ci.root, NYA_SIM_PATH, "fn main() {}\n");
        ci.simulation_driver_build();
        assert_eq!(ci.failures, 1);
        assert_eq!(calls(&ci, "cargo"), ["build --release --package cli --features simulation --bin nya-sim"]);
    }

    #[test]
    fn clippy_check_also_judges_the_fuzz_crate_without_its_features() {
        let body = "case \"$*\" in *'--package fuzz'*) echo 'a.rs:1:2: error: unresolved import' >&2; exit 1;; esac";
        let (_scratch, mut ci) = stand_in("ci-clippy", Mode::Fast, body, "");
        ci.clippy_check();
        assert_eq!(ci.printed, ["ci: FAIL clippy a.rs:1:2 unresolved import"]);
        let selections = ["--workspace --all-targets", "--package fuzz --lib"];
        let expected = selections.map(|selection| format!("clippy {selection} --message-format short -- -D warnings"));
        assert_eq!(calls(&ci, "cargo"), expected);
    }

    /// The compiler is built once in a fast run, whatever features one package of the workspace asks of another.
    #[test]
    fn development_builds_share_every_library() {
        let scratch = Scratch::new("ci-one-build");
        let root = &scratch.0;
        write(
            root,
            MANIFEST_PATH,
            "[workspace]\nmembers = [\"compiler\", \"nya\", \"tests\", \"other\"]\nresolver = \"3\"\n",
        );
        for (package, rest, source) in [
            ("compiler", "[features]\ntests = []\nother = []\n", "src/lib.rs"),
            ("nya", "[dependencies]\ncompiler.path = \"../compiler\"\n", "src/main.rs"),
            (
                "tests",
                "[dev-dependencies]\ncompiler = { path = \"../compiler\", features = [\"tests\"] }\n\
                 [[test]]\nname = \"fast\"\npath = \"fast.rs\"\n",
                "src/lib.rs",
            ),
            ("other", "[dependencies]\ncompiler = { path = \"../compiler\", features = [\"other\"] }\n", "src/lib.rs"),
        ] {
            let name = if package == "tests" { TESTS_PACKAGE } else { package };
            let manifest = format!("[package]\nname = \"{name}\"\nedition = \"2024\"\n{rest}");
            write(root, &format!("{package}/Cargo.toml"), &manifest);
            write(root, &format!("{package}/{source}"), if package == "nya" { "fn main() {}" } else { "" });
        }
        write(root, "tests/fast.rs", "#[test]\nfn holds() {}\n");

        // The libraries and programs a call compiles anew, but for the tests themselves.
        let compiled = |arguments: &[&str]| {
            let mut command = Command::new("cargo");
            command.arg(arguments[0]).args(["--message-format", "json"]).args(&arguments[1..]);
            let output = command.current_dir(root).env("CARGO_TARGET_DIR", "target").output().expect("cargo runs");
            assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
            let mut names = BTreeSet::new();
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
                if message["fresh"] == false && message["profile"]["test"] == false {
                    names.insert(message["target"]["name"].as_str().unwrap_or_default().to_owned());
                }
            }
            names.into_iter().collect::<Vec<String>>().join(" ")
        };
        let targets = [TestTarget { name: "fast".to_owned(), path: String::new(), tier: Tier::Fast }];
        let build = nya_build_arguments(false, &targets);
        assert_eq!(compiled(&build), "compiler nya nya_tests");
        let targets = targets.iter().collect();
        let run = TestRun { step: "test", release: false, units: true, targets, listed: &[], skipped: &[] };
        assert_eq!(compiled(&unlisted_arguments(&run)), "");
        let listed = [&["test"], tests_packages(false), &["--test", "fast"]].concat();
        assert_eq!(compiled(&listed), "");
        assert_eq!(compiled(&build), "");
    }

    #[test]
    fn nya_build_exports_the_executable_cargo_names() {
        let body = "echo '{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"nya\",\"kind\":[\"bin\"]},\"executable\":\"/elsewhere/debug/nya\"}'\n\
                    echo '{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"backend\",\"kind\":[\"test\"]},\"executable\":\"/elsewhere/backend-0a\"}'\n\
                    echo '{\"reason\":\"compiler-artifact\",\"executable\":null}'\n\
                    echo '{\"reason\":\"build-finished\",\"success\":true}'";
        let (_scratch, mut ci) = stand_in("ci-build", Mode::Fast, body, "");
        ci.nya_build(false, &plan(&[]));
        assert_eq!(ci.environment.get("NYA_BIN"), Some(&Some("/elsewhere/debug/nya".to_owned())));
        assert!(ci.printed.is_empty(), "{:?}", ci.printed);
        let (_scratch, mut ci) = stand_in("ci-build-none", Mode::Fast, "", "");
        ci.nya_build(true, &plan(&[]));
        assert_eq!(ci.printed, ["ci: FAIL build-release crates/nya cargo build names no nya executable"]);
    }

    #[test]
    fn xtask_command_run_fails_a_command_that_cannot_run_and_counts_its_failures() {
        let (_scratch, mut ci) = stand_in("ci-step", Mode::Fast, "", "exit 101");
        ci.xtask_command_run(&["lines", "--parent", "none"]);
        assert_eq!((ci.failures, ci.printed.as_slice()), (1, ["ci: FAIL lines xtask no output".to_owned()].as_slice()));
        let body = "echo 'ci: FAIL trace a b'; echo 'ci: skip trace c'; echo note; echo 'ci: FAIL trace d e'; exit 1";
        let (_scratch, mut ci) = stand_in("ci-step-lines", Mode::Fast, "", body);
        ci.xtask_command_run(&["trace"]);
        assert_eq!(ci.printed, ["ci: FAIL trace a b", "ci: skip trace c", "ci: FAIL trace d e"]);
        assert_eq!(ci.failures, 2);
    }

    /// `cargo xtask` sets `LD_LIBRARY_PATH` to the libraries of the toolchain that built it, with which the devenv's rustc
    /// does not start.
    #[test]
    fn reentry_command_keeps_the_arguments_and_drops_the_calling_cargos_libraries() {
        let arguments = ["ci", "fast"].map(OsString::from);
        let words = |command: &Command| {
            let words = [command.get_program()].into_iter().chain(command.get_args());
            words.map(|word| word.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        let removed = |command: &Command| {
            let removed = command.get_envs().filter(|(_, value)| value.is_none());
            removed.map(|(name, _)| name.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        let inherited = || ["CARGO_TARGET_DIR", "LD_LIBRARY_PATH", "PATH", "RUSTFLAGS"].map(str::to_owned).into_iter();
        let program = Some(Path::new("/x/xtask"));
        let entering = reentry_command(None, true, &arguments, inherited());
        assert_eq!(words(&entering), "fence devenv shell -- cargo xtask ci fast");
        assert_eq!(removed(&entering), ["LD_LIBRARY_PATH", "RUSTFLAGS", "RUSTUP_TOOLCHAIN"]);
        for command in [&entering, &reentry_command(program, true, &arguments, inherited())] {
            for name in [FENCED_VARIABLE, DEVENV_ENTERED_VARIABLE] {
                assert!(command.get_envs().any(|(set, value)| set == name && value.is_some()), "{name}");
            }
        }
        assert_eq!(words(&reentry_command(program, true, &arguments, inherited())), "fence /x/xtask ci fast");
        assert_eq!(
            words(&reentry_command(None, false, &arguments, inherited())),
            "devenv shell -- cargo xtask ci fast"
        );
    }

    /// A tree git cannot read has no parent commit, so no check of the change can run.
    #[test]
    fn run_ends_with_the_failure_count_when_the_parent_does_not_resolve() {
        let (_scratch, mut ci) = stand_in("ci-no-parent", Mode::Fast, "", "");
        fs::remove_dir_all(ci.root.join(".git")).expect("the scratch repository is there");
        write(&ci.root, ".git", "gitdir: gone\n");
        let ended = ci.steps_run();
        assert_eq!(ci.verdict_print(ended, ""), ExitCode::FAILURE);
        assert!(ci.printed[0].starts_with("ci: FAIL ci git_rev-parse "), "{:?}", ci.printed);
        assert_eq!(ci.printed.last().map(String::as_str), Some("ci: FAIL 1"));
        assert!(calls(&ci, "cargo").is_empty() && calls(&ci, "xtask").is_empty());
    }

    /// `rg` fails on a tree without every searched directory, whatever it found in the others, and a version neither
    /// listed nor probed goes unchecked.
    #[test]
    fn a_search_that_errors_and_a_tool_not_listed_fail() {
        let (_scratch, mut ci) = stand_in("ci-search", Mode::Fast, "", "");
        write(&ci.root, "crates/a.rs", &format!("// {}: x\n", MARKERS[0]));
        ci.markers_check(&BTreeMap::new());
        assert!(ci.printed[0].starts_with("ci: FAIL markers crates rg failed: rg: tests: "), "{:?}", ci.printed);
        assert_eq!(ci.failures, 1);
        let (_scratch, mut ci) = stand_in("ci-tools", Mode::Fast, "", "");
        ci.tool_versions_check(&toml::Table::new());
        assert_eq!(ci.printed, ["ci: FAIL tools benches/budgets.toml has no [tools] table"]);
        ci.tool_versions_check(&"[tools]\nneovim = \"0\"\n".parse().expect("parses"));
        for tool in ["tree_sitter", "cargo_fuzz", "cargo_mutants", "valgrind", "llvm", "sdl3", "mesa"] {
            let failure = format!("ci: FAIL tools {tool} is not in [tools] of benches/budgets.toml");
            assert!(ci.printed.contains(&failure), "{:?}", ci.printed);
        }
    }

    #[test]
    fn tests_run_judges_each_listed_test_by_its_own_result() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *'--exact good bad past gone dies') echo 'test good ... ok'; echo 'test bad ... FAILED'\n\
                echo 'test past - should panic ... FAILED'; echo 'failures:'; echo 'test gone ... FAILED'; exit 101 ;;\n\
            *'--exact good') echo 'test good ... ci: skip b wall time'; echo ok; echo 'test result: ok. 1 passed' ;;\n\
            *'--exact gone') echo 'test result: ok. 0 passed' ;;\n\
            *'--exact dies') exit 101 ;;\n\
            *--skip*) echo 'ci: ran nya-tests t-0'; echo 'test a ... ci: skip a wall time'; echo ok\n\
                echo 'test c ... ci: scaling 4 rows above 0, 9 calls'; echo ok\n\
                echo 'test result: ok. 1 passed' ;;\n\
            *) exit 1 ;;\nesac";
        let (_scratch, mut ci) = stand_in("ci-verdicts", Mode::Fast, body, "");
        let listed = [("good", "P0"), ("bad", "P1a"), ("past", "P0"), ("gone", "P13"), ("dies", "P2")];
        let listed = listed.map(|(name, phase)| gate_test(name, phase));
        listed_run(&mut ci, &listed, &plan(&[]));
        assert_eq!(
            ci.printed,
            [
                "ci: skip a wall time",
                "ci: scaling 4 rows above 0, 9 calls",
                "ci: skip b wall time",
                "ci: open tests/t.rs::bad",
                "ci: FAIL test tests/t.rs::past fails, and P0 has passed",
                "ci: FAIL test tests/t.rs::gone is listed but does not exist",
                "ci: open tests/t.rs::dies",
            ]
        );
        assert_eq!(ci.failures, 2);
        assert_eq!(failing_in_debug(&ci), ["tests/t.rs::bad", "tests/t.rs::dies", "tests/t.rs::past"]);
    }

    #[test]
    fn a_risen_row_of_the_scaling_gate_fails_the_run_beside_its_open_law() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *'--exact law') echo 'test law ... FAILED'; exit 101 ;;\n\
            *--skip*) echo 'ci: ran nya-tests t-0'; echo 'ci: scaling harness.files 7 now 9'\n\
                echo 'test rows ... FAILED'; echo 'failures:'; echo; echo '---- rows stdout ----'; echo; echo 'failures:'\n\
                echo '    rows'; echo; echo 'test result: FAILED. 0 passed; 1 failed'; exit 101 ;;\n\
            *) exit 1 ;;\nesac";
        let (_scratch, mut ci) = stand_in("ci-scaling", Mode::Fast, body, "");
        listed_run(&mut ci, &[gate_test("law", "P1a")], &plan(&[]));
        assert!(ci.printed.contains(&"ci: scaling harness.files 7 now 9".to_owned()), "{:?}", ci.printed);
        assert!(ci.printed.contains(&"ci: FAIL test rows failed".to_owned()), "{:?}", ci.printed);
        assert!(ci.printed.contains(&"ci: open tests/t.rs::law".to_owned()), "{:?}", ci.printed);
        assert_eq!(ci.failures, 1);
    }

    /// The marked test sleeps with a child that ignores the milder signal: under `fast` both end at the limit and it is
    /// open, while the tests beside it keep their results. No other test is stopped, however long it sleeps: not one
    /// without the mark, nor one whose phase has passed, nor any under `full`.
    #[test]
    fn only_a_marked_open_test_is_stopped_and_only_under_fast() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *'--exact beside unmarked past') sleep 2; echo 'test beside ... FAILED'\n\
                echo 'test unmarked ... ok'; echo 'test past ... FAILED'; exit 101 ;;\n\
            *'--exact unmarked') echo 'test unmarked ... ok'; echo 'test result: ok. 1 passed' ;;\n\
            *'--exact past') sleep 2; exit 101 ;;\n\
            *'--exact sleeps') [ \"$NYA_CI\" = full ] && { sleep 2; exit 101; }\n\
                sh -c 'trap \"\" TERM; echo > began; for i in 1 2 3 4 5 6; do sleep 1; done; echo > ended' &\n\
                wait; exit 101 ;;\n\
            *) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\nesac";
        let unmarked = ["beside", "unmarked"].map(|name| gate_test(name, "P3"));
        let listed = [&unmarked[..], &[slow_test("past", "P0"), slow_test("sleeps", "P3")]].concat();
        let run = |mode: Mode| {
            let (scratch, mut ci) = stand_in(&format!("ci-open-limit-{}", mode.name()), mode, body, "");
            ci.open_limit = Duration::from_secs(1);
            let alone = if mode == Mode::Full { &["t"][..] } else { &[] };
            listed_run(&mut ci, &listed, &plan(alone));
            (scratch, ci)
        };
        let past = "ci: FAIL test tests/t.rs::past fails, and P0 has passed";
        let (_scratch, ci) = run(Mode::Fast);
        let stopped = "ci: open tests/t.rs::sleeps, stopped after 1 s";
        assert_eq!(ci.printed, ["ci: open tests/t.rs::beside", past, stopped]);
        assert_eq!(failing_in_debug(&ci), ["tests/t.rs::beside", "tests/t.rs::past", "tests/t.rs::sleeps"]);
        assert!(ci.root.join("began").exists(), "the child ran");
        assert!(!ci.root.join("ended").exists(), "the child ends with its test, not by itself");

        let (_scratch, ci) = run(Mode::Full);
        assert!(ci.printed.contains(&"ci: open tests/t.rs::sleeps".to_owned()), "{:?}", ci.printed);
        assert!(!ci.printed.iter().any(|line| line.contains("stopped after")), "{:?}", ci.printed);
    }

    /// `fast` sees a broken test of a target of both tiers and leaves the full tier's out; `full` runs the first on both
    /// builds, so a fault of the release alone shows too, and says one that both builds have once.
    #[test]
    fn a_target_of_both_tiers_is_judged_under_fast_and_again_in_release() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *--release*'--exact optimized broken') echo 'test optimized ... FAILED'; echo 'test broken ... FAILED'\n\
                exit 101 ;;\n\
            *'--exact optimized broken') echo 'test optimized ... ok'; echo 'test broken ... FAILED'; exit 101 ;;\n\
            *'--exact optimized') echo 'test optimized ... ok' ;;\n\
            *'--exact slow') echo 'test slow ... FAILED'; exit 101 ;;\n\
            *) for name in spawns slow; do echo \"ci: ran nya-tests $name-0\"; echo 'test result: ok. 0 passed'; done ;;\nesac";
        let test = |target: &str, name: &str| {
            let function = TestFunction { target: target.to_owned(), name: name.to_owned() };
            GateTest { function, ..gate_test(name, "P0") }
        };
        let target = |name: &str, tier: Tier| TestTarget { name: name.to_owned(), path: String::new(), tier };
        let plan = || Plan {
            current: 1,
            targets: vec![target("spawns", Tier::Both), target("slow", Tier::Full)],
            alone: Vec::new(),
        };
        let inputs = RunInputs {
            plan: plan(),
            tests: vec![test("spawns", "optimized"), test("spawns", "broken"), test("slow", "slow")],
            shuttle_names: Vec::new(),
            shuttle_tests: Vec::new(),
            budgets: toml::Table::new(),
            temporaries: BTreeMap::new(),
        };
        let failed = |name: &str| format!("ci: FAIL test tests/t.rs::{name} fails, and P0 has passed");
        let (_scratch, mut ci) = stand_in("ci-both-tiers", Mode::Full, body, "");
        ci.tests_run(&inputs.tier(false), &inputs.plan);
        assert_eq!(ci.printed, [failed("broken")]);
        ci.tests_left_out_print(&inputs);
        assert!(ci.printed[1].starts_with("ci: not run 1 listed tests, slow 1; "), "{:?}", ci.printed);
        ci.tests_run(&inputs.tier(true), &inputs.plan);
        assert_eq!(ci.printed[2..], [failed("optimized"), failed("slow")]);
        assert_eq!(failing_in_debug(&ci), ["tests/t.rs::broken"]);
        let in_release: Vec<&String> = ci.failing.in_release.iter().collect();
        assert_eq!(in_release, ["tests/t.rs::broken", "tests/t.rs::optimized", "tests/t.rs::slow"]);
        ci.failing_tests_judge(&["parent"]);
        let failing = "--failing tests/t.rs::broken --failing-release tests/t.rs::broken tests/t.rs::optimized \
                       tests/t.rs::slow";
        assert_eq!(calls(&ci, "xtask"), [format!("parent --mode full {failing}")]);
    }

    /// The second run is one after a change that broke a test: what the first saw pass and marked is a failure there,
    /// whatever its phase, and what never passed is open.
    #[test]
    fn a_listed_test_that_passed_once_is_marked_and_then_fails_the_run() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *'--exact clause later never') echo 'ci: skip clause wall time'; echo 'test later ... ok'\n\
                echo 'test never ... FAILED'; echo 'test clause ... ok'; exit 101 ;;\n\
            *'--exact clause later') echo 'ci: skip clause wall time'; echo 'test later ... ok'\n\
                echo 'test clause ... ok' ;;\n\
            *) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\nesac";
        let row = |name: &str, mark: &str| format!("    {{ test = \"tests/t.rs::{name}\", phase = \"P2\"{mark} }},\n");
        let requirements = |mark: &str| {
            let clause = if mark.is_empty() { "" } else { ", passed = \"all but wall time\"" };
            format!("[R-1]\ntests = [\n{}{}{}]\n", row("later", mark), row("never", ""), row("clause", clause))
        };
        let inputs = |ci: &Ci| {
            let listed = listed_tests_parse(&ci.file_read(REQUIREMENTS_PATH).unwrap_or_default());
            let plan = plan(&[]);
            let tests = gate_tests(&plan.targets, &listed.unwrap_or_default());
            RunInputs {
                plan,
                tests,
                shuttle_names: Vec::new(),
                shuttle_tests: Vec::new(),
                budgets: toml::Table::new(),
                temporaries: BTreeMap::new(),
            }
        };
        let end = |ci: &mut Ci, inputs: &RunInputs| {
            ci.tests_run(&inputs.tier(false), &inputs.plan);
            assert!(ci.passes_mark(inputs).is_ok());
            ci.open_tests_list();
        };
        let (_scratch, mut ci) = stand_in("ci-passed", Mode::Fast, body, "");
        write(&ci.root, REQUIREMENTS_PATH, &requirements(""));
        let read = inputs(&ci);
        end(&mut ci, &read);
        assert_eq!(ci.file_read(REQUIREMENTS_PATH).ok(), Some(requirements(", passed = true")));
        for passed in ["later", "clause but for its clause of wall time"] {
            let marked = format!("ci: passed tests/t.rs::{passed}, marked in tests/requirements.toml");
            assert!(ci.printed.contains(&marked), "{:?}", ci.printed);
        }
        assert!(
            ci.printed.contains(&"ci: open 1 listed tests, P2 1: target/ci-open.txt".to_owned()),
            "{:?}",
            ci.printed
        );
        assert_eq!(
            ci.file_read("target/ci-open.txt").ok(),
            Some("P2 tests/t.rs::never: said nothing, or did not build\n".to_owned())
        );

        let broken = body.replace("test later ... ok", "test later ... FAILED").replace("clause later')", "clause')");
        let (_scratch, mut ci) = stand_in("ci-passed-broken", Mode::Fast, &broken, "");
        write(&ci.root, REQUIREMENTS_PATH, &requirements(", passed = true"));
        let read = inputs(&ci);
        end(&mut ci, &read);
        let once = "fails, and it passed once, as its row in tests/requirements.toml says";
        let failed: Vec<&String> = ci.printed.iter().filter(|line| line.starts_with("ci: FAIL")).collect();
        assert_eq!(failed, [&format!("ci: FAIL test tests/t.rs::later {once}")]);
        assert_eq!(ci.file_read(REQUIREMENTS_PATH).ok(), Some(requirements(", passed = true")));
    }

    /// With its clause of wall time the test fails and so is open; what breaks the rest of it fails the run, though its
    /// mark says nothing of the clause.
    #[test]
    fn a_test_marked_without_its_clause_is_held_to_the_rest() {
        let judged = |without_clause: &str| {
            let body = format!(
                "case \"$*\" in\n*--no-run) ;;\n*'--exact clause')\n\
                    [ -z \"$NYA_REFERENCE\" ] && {{ echo 'test clause ... ok'; echo '1 passed'; {without_clause}; }}\n\
                    echo 'test clause ... FAILED'; exit 101 ;;\n\
                *) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\nesac"
            );
            let (_scratch, mut ci) = stand_in("ci-clause", Mode::Full, &body, "");
            ci.environment_set("NYA_REFERENCE", "1");
            listed_run(
                &mut ci,
                &[GateTest { passed: PassMark::AllButWallTime, ..gate_test("clause", "P2") }],
                &plan(&[]),
            );
            assert_eq!(failing_in_debug(&ci), ["tests/t.rs::clause"]);
            assert!(ci.environment_holds("NYA_REFERENCE"));
            ci.printed.into_iter().filter(|line| !line.starts_with("ci: stderr")).collect::<Vec<_>>()
        };
        assert_eq!(judged("exit 0"), ["ci: open tests/t.rs::clause"]);
        let once = "fails, and it passed once, as its row in tests/requirements.toml says";
        assert_eq!(judged("exit 101"), [format!("ci: FAIL test tests/t.rs::clause {once}")]);
    }

    /// The run of P0's gate holds P0's listed tests, and no later phase's; the same run without the header's line does not.
    #[test]
    fn a_red_listed_test_of_the_phase_fails_the_run_of_its_gate() {
        let phase = |gate: &str| CurrentPhase {
            name: "P1a".to_owned(),
            index: 1,
            header: BTreeMap::from([("gate".to_owned(), gate.to_owned())]),
        };
        let judged = |mode: Mode, gate: &str| {
            let (_scratch, mut ci) = stand_in("ci-gate-red", mode, "", "");
            ci.gate_budgets_select(&phase(gate));
            for (name, listed_phase) in [("now", "P1a"), ("later", "P1b")] {
                let verdict = Verdict::Failed { output: String::new() };
                let run = VerdictOf { step: "test", release: false, current: 1 };
                ci.verdict_report(run, &gate_test(name, listed_phase), verdict);
            }
            ci.printed.retain(|line| !line.starts_with("ci: gate "));
            ci.printed
        };
        let open = ["ci: open tests/t.rs::now", "ci: open tests/t.rs::later"];
        let failed = "ci: FAIL test tests/t.rs::now fails, and this run is the gate of P1a";
        assert_eq!(judged(Mode::Full, "P1a"), [failed, open[1]]);
        assert_eq!(judged(Mode::Full, "P0"), open);
        assert_eq!(judged(Mode::Fast, "P1a"), open);
    }

    /// `full` runs the document on two builds: a case counts as passing where both say so. A run that says of no case
    /// that it ran is a failure in each build, though its test passes.
    #[test]
    fn golden_cases_that_pass_on_every_build_are_listed() {
        let body = "case \"$*\" in\n*--no-run) exit ;;\n*--release*) ;;\n*) echo 'ci: golden passes s02_debug bb' ;;\n\
            esac\necho 'ci: ran nya-tests golden-0'\necho 'ci: golden passes s03_both cc'\n\
            echo 'ci: golden ran 3 cases'\necho 'test golden ... ok'\necho 'test result: ok. 1 passed'";
        let judged = |body: &str, builds: &[bool]| {
            let (scratch, mut ci) = stand_in("ci-golden", Mode::Full, body, "");
            write(&ci.root, GOLDEN_PASSING_PATH, "# Cases.\ns01_old aa\n");
            let golden = TestTarget { name: GOLDEN_TARGET.to_owned(), path: String::new(), tier: Tier::Both };
            let function = TestFunction { target: GOLDEN_TARGET.to_owned(), name: "golden".to_owned() };
            let listed = [GateTest { function, ..gate_test("golden", "P0") }];
            for release in builds {
                let targets = vec![&golden];
                let run =
                    TestRun { step: "test", release: *release, units: false, targets, listed: &listed, skipped: &[] };
                ci.tests_run(&run, &plan(&[]));
            }
            assert!(ci.golden_passes_mark().is_ok());
            let listed = ci.file_read(GOLDEN_PASSING_PATH).unwrap_or_default();
            drop(scratch);
            (ci, listed)
        };
        for (builds, listed) in
            [(&[false][..], "s01_old aa\ns02_debug bb\ns03_both cc\n"), (&[false, true], "s01_old aa\ns03_both cc\n")]
        {
            let (ci, list) = judged(body, builds);
            assert_eq!(list, format!("# Cases.\n{listed}"));
            assert_eq!(ci.failures, 0, "{:?}", ci.printed);
        }
        let (silent, _) = judged(&body.replace("ci: golden ran 3 cases", ""), &[false, true]);
        let untold = "ci: FAIL test golden did not say that it ran every case, `ci: golden ran <n> cases`";
        assert_eq!(silent.printed, [untold; 2]);
    }

    /// The slow test waits for a file that a test after it writes, so it passes only where both run at once.
    #[test]
    fn a_slow_passing_test_runs_beside_the_others_and_its_result_counts() {
        let body = |slow_end: &str| {
            format!(
                "case \"$*\" in\n\
                *--no-run) ;;\n\
                *'--exact slow') for i in $(seq 100); do [ -e written ] && break; sleep 0.1; done\n\
                    [ -e written ] || exit 101; {slow_end} ;;\n\
                *'--exact other') echo > written; echo 'test other ... ok'; echo 'test result: ok. 1 passed' ;;\n\
                *) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\nesac"
            )
        };
        let slow = |phase: &str| GateTest { slow_mark: Some(SlowMark::Passing), ..gate_test("slow", phase) };
        let run = |name: &str, end: &str, phase: &str, alone: &[&str]| {
            let (scratch, mut ci) = stand_in(&format!("ci-beside-{name}"), Mode::Fast, &body(end), "");
            listed_run(&mut ci, &[gate_test("other", "P0"), slow(phase)], &plan(alone));
            let begun = ci.beside.len();
            ci.tests_beside_await(1);
            (scratch, ci, begun)
        };
        let (_scratch, ci, begun) = run("passes", "echo 'test result: ok. 1 passed'", "P3", &[]);
        assert_eq!((begun, ci.failures, ci.printed), (1, 0, vec![]));

        let (_scratch, ci, _) = run("fails", "exit 101", "P0", &[]);
        assert_eq!(ci.printed, ["ci: FAIL test tests/t.rs::slow fails, and P0 has passed"]);
        assert_eq!(failing_in_debug(&ci), ["tests/t.rs::slow"]);

        let (_scratch, ci, _) = run("missing", "echo 'test result: ok. 0 passed'", "P3", &[]);
        assert_eq!(ci.printed, ["ci: FAIL test tests/t.rs::slow is listed but does not exist"]);

        let (_scratch, ci, begun) = run("alone", "echo 'test result: ok. 1 passed'", "P3", &["t"]);
        assert_eq!((begun, ci.failures), (0, 0), "a target that runs one test at a time runs none beside");
    }

    /// The mark leaves the list with the test's first pass: `fast` demands it, and `full` finds a pass past the limit.
    #[test]
    fn a_marked_test_that_passes_is_to_lose_its_mark() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *'--exact slow') echo 'test slow ... ok'; echo 'test result: ok. 1 passed' ;;\n\
            *) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\nesac";
        let passes = "tests/t.rs::slow passes, so its slow_while_open in tests/requirements.toml is to go";
        for (mode, failures, line) in
            [(Mode::Fast, 1, format!("ci: FAIL test {passes}")), (Mode::Full, 0, format!("ci: slow {passes}"))]
        {
            let (_scratch, mut ci) = stand_in(&format!("ci-slow-passes-{}", mode.name()), mode, body, "");
            listed_run(&mut ci, &[slow_test("slow", "P3")], &plan(&[]));
            assert!(failing_in_debug(&ci).is_empty());
            assert_eq!((ci.printed, ci.failures), (vec![line], failures));
        }
    }

    /// A real cargo: the targets behind a failing one run, and one that ends early is named, though it exits 0.
    #[test]
    fn tests_unlisted_run_runs_every_target_and_names_one_without_results() {
        let scratch = Scratch::new("ci-unlisted");
        let root = fs::canonicalize(&scratch.0).expect("the scratch directory exists");
        let body = |body: &str| format!("#[test]\nfn {body}\n");
        let files = [
            ("a_fails", "a_first() { panic!(); }"),
            // By the one signal that leaves no core dump among the machine's.
            (
                "b_dies",
                "b_second() { let id = std::process::id().to_string(); \
                 std::process::Command::new(\"kill\").args([\"-KILL\", &id]).status().unwrap(); }",
            ),
            ("c_leaves", "c_third() { std::process::exit(0); }"),
            ("d_fails", "d_fourth() { panic!(); }"),
            ("e_passes", "e_fifth() {}"),
        ];
        write(&root, MANIFEST_PATH, "[package]\nname = \"nya-tests\"\nedition = \"2024\"\n\n[workspace]\n");
        write(&root, "src/lib.rs", &body("unit() {}"));
        for (name, text) in files {
            write(&root, &format!("tests/{name}.rs"), &body(text));
        }
        let target = |name: &str| TestTarget { name: name.to_owned(), path: String::new(), tier: Tier::Fast };
        let targets: Vec<TestTarget> = files.iter().map(|(name, _)| target(name)).collect();
        let run = |units: bool, names: &[&str]| {
            let queue = Queue { directory: root.join("slots"), slots: 1 };
            let inherited = std::iter::empty();
            let mut ci = Ci::new(root.clone(), "cargo".into(), "xtask".into(), Mode::Fast, Some(queue), inherited);
            ci.environment_set("CARGO_TARGET_DIR", "target");
            let targets = targets.iter().filter(|target| names.contains(&target.name.as_str())).collect();
            ci.tests_unlisted_run(&TestRun { step: "test", release: false, units, targets, listed: &[], skipped: &[] });
            ci.printed
        };
        let early = |name: &str| {
            format!("ci: FAIL test nya-tests {name} ended without results, so some of its unlisted tests did not run")
        };
        let printed = run(true, &["a_fails", "b_dies", "c_leaves", "d_fails", "e_passes"]);
        let (said, failures): (Vec<String>, Vec<String>) =
            printed.into_iter().partition(|line| line.starts_with("ci: stderr test: "));
        assert!(said.iter().any(|line| line.ends_with(" panicked at tests/a_fails.rs:2:16:")), "{said:?}");
        assert!(said.iter().any(|line| line.ends_with(" panicked at tests/d_fails.rs:2:17:")), "{said:?}");
        assert_eq!(
            failures,
            [
                "ci: FAIL test a_first failed".to_owned(),
                "ci: FAIL test d_fourth failed".to_owned(),
                early("b_dies"),
                early("c_leaves")
            ]
        );
        assert_eq!(run(false, &["c_leaves", "e_passes"]), [early("c_leaves")], "cargo exits 0");
        assert!(run(true, &["e_passes"]).is_empty());
        write(&root, "tests/d_fails.rs", "broken");
        let unbuilt = run(false, &["d_fails", "e_passes"]);
        assert_eq!(unbuilt[0], "ci: FAIL test workspace cargo test failed to build or run", "none of them runs");
        assert!(unbuilt[1..].iter().all(|line| line.starts_with("ci: stderr test: ")), "{unbuilt:?}");
        assert!(unbuilt.iter().any(|line| line.contains("could not compile `nya-tests`")), "{unbuilt:?}");
    }

    /// What cargo wrote before it gave up stands behind the failure, its last lines alone, and counts as none.
    #[test]
    fn a_cargo_that_fails_without_a_finding_tells_its_last_lines() {
        let body = "i=0; while [ $i -lt 40 ]; do i=$((i+1)); echo \"line $i\" >&2; done\n\
                    printf 'ci: FAIL no space left\\n\\n%0400d\\n' 0 >&2; exit 101";
        let mut last: Vec<String> = (31..=40).map(|line| format!("line {line}")).collect();
        last.extend(["ci: FAIL no space left".to_owned(), "0".repeat(STDERR_LINE_LENGTH_MAX)]);
        let plan = plan(&[]);
        let run = |units: bool| TestRun {
            step: "test",
            release: false,
            units,
            targets: plan.targets.iter().collect(),
            listed: &[],
            skipped: &[],
        };
        type Step<'a> = (&'a str, &'a str, &'a dyn Fn(&mut Ci));
        let steps: [Step; 5] = [
            ("fmt", "workspace failed without naming a file", &|ci| ci.formatting_check()),
            ("build-debug", "crates/nya cargo build --profile test --workspace --bin nya --test t failed", &|ci| {
                ci.nya_build(false, &plan)
            }),
            ("test", "workspace cargo test failed to build or run", &|ci| ci.tests_unlisted_run(&run(true))),
            ("clippy", "workspace failed without a finding", &|ci| ci.clippy_check()),
            ("test t", "", &|ci| assert!(ci.tests_judge(false, "t", &[&gate_test("a", "P0")], false, 1).len() == 1)),
        ];
        for (index, (step, failure, run)) in steps.into_iter().enumerate() {
            let (_scratch, mut ci) = stand_in(&format!("ci-told-{index}"), Mode::Fast, body, "");
            run(&mut ci);
            let told: Vec<String> = last.iter().map(|line| format!("ci: stderr {step}: {line}")).collect();
            let failed = if failure.is_empty() { 0 } else { 1 };
            assert_eq!(ci.printed[failed..failed + told.len()], told, "{step}");
            assert!(failed == 0 || ci.printed[0] == format!("ci: FAIL {step} {failure}"), "{:?}", ci.printed);
            let failures = ci.printed.iter().filter(|line| line.starts_with("ci: FAIL ")).count();
            assert_eq!(ci.failures, failures, "{step}");
        }
    }

    /// The reason of a failure stands behind it, in at most twelve lines that count as none, and the last names the file
    /// that holds the whole output. A backtrace is left to that file, and an open test says nothing.
    #[test]
    fn a_failed_test_tells_its_panic_and_keeps_its_output() {
        let block = |name: &str| {
            format!(
                "echo '---- {name} stdout ----'; echo 'printed before'; echo; \
                 echo \"thread '{name}' (7) panicked at tests/t.rs:3:9:\"; \
                 i=0; while [ $i -lt 40 ]; do i=$((i+1)); echo \"message $i\"; done; echo 'stack backtrace:'; echo '   0: main'"
            )
        };
        let output = |name: &str| {
            let block = block(name);
            format!(
                "echo 'test {name} ... FAILED'; echo; echo 'failures:'; echo; {block}; echo; echo 'failures:'; \
                 echo '    {name}'; echo; echo 'test result: FAILED. 0 passed'; exit 101"
            )
        };
        let body = format!(
            "case \"$*\" in\n*--no-run) ;;\n*'--exact old') {} ;;\n*'--exact open') {} ;;\n\
             *'--exact dies') echo 'running 1 test'; echo 'it ran out of stack' >&2; exit 101 ;;\n\
             *) echo 'ci: ran nya-tests t-0'; {} ;;\nesac",
            output("old"),
            output("open"),
            output("module::unlisted")
        );
        let (_scratch, mut ci) = stand_in("ci-reason", Mode::Fast, &body, "");
        let listed = [gate_test("old", "P0"), gate_test("open", "P3"), gate_test("dies", "P0")];
        listed_run(&mut ci, &listed, &plan(&["t"]));

        let told = |name: &str, file: &str| {
            let mut told = vec![format!("ci: stderr test: thread '{name}' (7) panicked at tests/t.rs:3:9:")];
            told.extend((1..=10).map(|line| format!("ci: stderr test: message {line}")));
            told.push(format!("ci: stderr test: the whole output is in {file}"));
            told
        };
        let unlisted_file = "target/ci-failed/test-t-module-unlisted.txt";
        let old_file = "target/ci-failed/test-t-old.txt";
        let expected = [
            vec!["ci: FAIL test module::unlisted failed".to_owned()],
            told("module::unlisted", unlisted_file),
            vec!["ci: FAIL test tests/t.rs::old fails, and P0 has passed".to_owned()],
            told("old", old_file),
            vec![
                "ci: open tests/t.rs::open".to_owned(),
                "ci: FAIL test tests/t.rs::dies fails, and P0 has passed".to_owned(),
                "ci: stderr test: running 1 test".to_owned(),
                "ci: stderr test: it ran out of stack".to_owned(),
                "ci: stderr test: the whole output is in target/ci-failed/test-t-dies.txt".to_owned(),
            ],
        ];
        assert_eq!(ci.printed, expected.concat());
        assert_eq!(ci.failures, 3);
        for file in [unlisted_file, old_file] {
            let kept = ci.file_read(file).unwrap_or_default();
            assert!(kept.contains("printed before") && kept.contains("message 40"), "{kept}");
            assert!(kept.contains("   0: main"), "{kept}");
        }
    }

    /// A target cargo never came to, killed on the way, is named.
    #[test]
    fn tests_unlisted_run_names_a_target_that_never_started() {
        let body = "echo 'ci: ran cli t-0'; echo 'test result: ok. 1 passed'; exit 101";
        let (_scratch, mut ci) = stand_in("ci-unstarted", Mode::Fast, body, "");
        let plan = plan(&[]);
        let targets = plan.targets.iter().collect();
        ci.tests_unlisted_run(&TestRun {
            step: "test",
            release: false,
            units: true,
            targets,
            listed: &[],
            skipped: &[],
        });
        assert_eq!(ci.printed, ["ci: FAIL test nya-tests t was not run"]);
    }

    /// The batch reports both tests as passed and exits badly, so neither line counts and each runs alone, as every
    /// test does in a target named `alone`; a target that does not build fails its listed tests.
    #[test]
    fn tests_run_trusts_no_pass_of_a_process_that_ends_badly() {
        let body = "case \"$*\" in\n\
            *--no-run) ;;\n\
            *'--exact a b') echo 'test a ... ok'; echo 'test b ... ok'; exit 101 ;;\n\
            *'--exact a') echo 'test result: ok. 1 passed' ;;\n\
            *'--exact b') exit 101 ;;\n\
            *) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\nesac";
        let listed = [gate_test("a", "P0"), gate_test("b", "P0")];
        let failed = ["ci: FAIL test tests/t.rs::b fails, and P0 has passed"];
        for (alone, batches) in [(&[][..], 2), (&["t"][..], 0)] {
            let (_scratch, mut ci) = stand_in(&format!("ci-crash-{batches}"), Mode::Fast, body, "");
            listed_run(&mut ci, &listed, &plan(alone));
            assert_eq!(ci.printed, failed);
            assert_eq!(calls(&ci, "cargo").iter().filter(|call| call.ends_with("--exact a b")).count(), batches);
        }
        let body = "case \"$*\" in *--no-run) exit 101 ;; esac\necho 'ci: ran nya-tests t-0'; echo 'test result: ok.'";
        let (_scratch, mut ci) = stand_in("ci-no-build", Mode::Fast, body, "");
        listed_run(&mut ci, &[gate_test("a", "P1a"), gate_test("b", "P0")], &plan(&[]));
        assert_eq!(ci.printed, ["ci: open tests/t.rs::a", failed[0]]);
    }

    /// A whole `full` run whose every cargo and xtask call a stand-in answers: the parent is resolved before a step
    /// may write a tracked file, and every check of the change is handed it.
    #[test]
    fn steps_run_resolves_the_parent_before_any_step_and_hands_it_to_each_check() {
        let (scratch, mut ci) = stand_in("ci-full", Mode::Full, "echo x >> docs/TODO.md", "");
        let root = ci.root.clone();
        write(&root, ".gitignore", "*.log\nbin/\n");
        write(&root, TODO_PATH, "phase: P0\nstarted: 2026-12-22\ntimebox_days: 100000\ngate: P0\n\n");
        write(&root, MANIFEST_PATH, "[package]\nname = \"scratch\"\n");
        write(&root, REQUIREMENTS_PATH, "[R-001]\ntests = []\n");
        write(&root, BUDGETS_PATH, &format!("{}[reference_machine]\ncpu = \"no such machine\"\n", tools_table()));
        for searched in MARKER_ROOTS {
            write(&root, &format!("{searched}/a.rs"), "");
        }
        write(&root, PROJECT_SPEC_PATH, "");
        let parent = scratch.commit("first");
        write(&root, "file", "");
        scratch.commit("second");
        assert!(ci.steps_run().is_ok());
        assert_eq!(ci.printed[0], format!("ci: parent {parent}"));
        assert_eq!(ci.printed[1], REMOTE_MISSING_LINE);
        assert_eq!(ci.printed[2], "ci: gate P0, the gate's seed and input budgets and an hour of fuzzing run");
        let calls = calls(&ci, "xtask");
        let expected = [
            "commits".to_owned(),
            "gitleaks".to_owned(),
            "typos".to_owned(),
            format!("documents --parent {parent}"),
            format!("lines --parent {parent}"),
            format!("budgets --parent {parent}"),
            format!("hash --check --parent {parent}"),
            "structure".to_owned(),
            format!("style --parent {parent}"),
            "archives --pins".to_owned(),
            "trace --mode full".to_owned(),
            "archives --check".to_owned(),
            "fuzz-smoke".to_owned(),
            "bench --check".to_owned(),
            "trace --mode full --failing".to_owned(),
            format!("parent --parent {parent} --mode full --failing"),
            format!("budgets --parent {parent}"),
            format!("hash --check --parent {parent}"),
        ];
        assert_eq!(calls, expected);
        assert!(ci.printed.last().is_some_and(|line| line.starts_with("ci: took ")), "{:?}", ci.printed);
        // The stand-in for cargo writes into it at every call.
        let written = "ci: FAIL tree docs/TODO.md was written while the tests ran";
        assert_eq!(ci.printed.iter().filter(|line| line.starts_with(written)).count(), 1, "{:?}", ci.printed);
    }

    #[test]
    fn not_run_line_counts_by_target() {
        let line = not_run_line(["lsp", "cli", "lsp"].into_iter());
        let judged = "cargo xtask parent --tier full compares the full tier with the parent";
        assert_eq!(line, Some(format!("ci: not run 3 listed tests, cli 1, lsp 2; {judged}")));
        assert_eq!(not_run_line(std::iter::empty()), None);
    }

    /// The `[tools]` of the checkout, whose versions the devenv holds, for a scratch tree that passes each check.
    fn tools_table() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(BUDGETS_PATH);
        let budgets = toml_parse(BUDGETS_PATH, &fs::read_to_string(path).expect("the budgets read"));
        let tools = budgets.unwrap_or_default().remove("tools").expect("the budgets hold the tools");
        format!("[tools]\n{tools}\n", tools = tools.as_table().expect("the tools are a table"))
    }

    /// Commits the files a run reads before its first step and the directories its checks search.
    fn project_commit(scratch: &Scratch) {
        let root = &scratch.0;
        for searched in MARKER_ROOTS {
            write(root, &format!("{searched}/a.rs"), "");
        }
        write(root, TODO_PATH, "phase: P0\nstarted: 2026-12-22\ntimebox_days: 100000\n\n");
        write(root, MANIFEST_PATH, "[package]\nname = \"scratch\"\n");
        write(root, REQUIREMENTS_PATH, "[R-001]\ntests = []\n");
        write(root, BUDGETS_PATH, &tools_table());
        write(root, PROJECT_SPEC_PATH, "");
        scratch.commit("first");
    }

    /// The check of the frozen tests passes at the start and fails once a step of the run has changed the tree.
    #[test]
    fn steps_run_judges_the_change_again_before_the_verdict() {
        let xtask = "echo 'ci: skip said twice'\nif [ $1 = hash ] && [ -e weakened ]; then\n\
                     echo 'ci: FAIL frozen t rehashed'; exit 1; fi";
        let (scratch, mut ci) = stand_in("ci-again", Mode::Fast, "[ $1 = clippy ] && touch weakened; exit 0", xtask);
        project_commit(&scratch);
        assert!(ci.steps_run().is_ok());
        let place = |wanted: &str| {
            let places: Vec<usize> = (0..ci.printed.len()).filter(|index| ci.printed[*index] == wanted).collect();
            assert_eq!(places.len(), 1, "{wanted}: {:?}", ci.printed);
            places[0]
        };
        assert!(place("ci: skip said twice") < place("ci: FAIL frozen t rehashed"));
        let xtask = calls(&ci, "xtask");
        let order: Vec<&str> = xtask.iter().filter_map(|call| call.split(' ').next()).collect();
        let expected = [
            "commits",
            "gitleaks",
            "typos",
            "documents",
            "lines",
            "budgets",
            "hash",
            "structure",
            "style",
            "archives",
            "trace",
            "trace",
            "parent",
            "budgets",
            "hash",
        ];
        assert_eq!(order, expected);

        // A finding of both is one failure.
        let (scratch, mut ci) = stand_in("ci-twice", Mode::Fast, "", "echo \"ci: FAIL $1 x\"; exit 1");
        project_commit(&scratch);
        ci.loosened_rules_check("none");
        ci.loosened_rules_check("none");
        for check in ["hash", "budgets"] {
            let line = format!("ci: FAIL {check} x");
            assert_eq!(ci.printed.iter().filter(|printed| **printed == line).count(), 1, "{:?}", ci.printed);
        }
        let failures = ci.printed.iter().filter(|line| line.starts_with("ci: FAIL")).count();
        assert_eq!(ci.failures, failures, "{:?}", ci.printed);
    }

    /// One check that fails ends the run after the others: it takes no slot, builds nothing and says how to run them
    /// again. `cargo xtask checks` finds the same.
    #[test]
    fn steps_run_stops_at_a_check_that_fails_before_it_waits_or_builds() {
        let body = "[ $1 = structure ] && { echo 'ci: FAIL structure x'; exit 1; }; exit 0";
        let (scratch, mut ci) = stand_in("ci-stopped", Mode::Fast, "", body);
        project_commit(&scratch);
        assert!(ci.steps_run().is_ok());
        assert!(!ci.root.join("slots").exists(), "the run took a slot");
        assert_eq!(calls(&ci, "cargo"), ["fmt --all --check"]);
        assert_eq!(calls(&ci, "xtask").last().map(String::as_str), Some("trace --mode fast"));
        assert!(ci.printed.contains(&"ci: FAIL structure x".to_owned()), "{:?}", ci.printed);
        let stopped = "ci: stopped before the first build, `cargo xtask checks` runs what ran so far";
        assert_eq!(ci.printed.last().map(String::as_str), Some(stopped));

        let (scratch, mut alone) = stand_in("ci-checks", Mode::Fast, "", body);
        project_commit(&scratch);
        let ended = alone.checks_alone_run();
        assert_eq!(calls(&alone, "xtask").len(), calls(&ci, "xtask").len());
        assert_eq!(alone.verdict_print(ended, "checks "), ExitCode::FAILURE);
        assert_eq!(alone.printed.last().map(String::as_str), Some("ci: checks FAIL 1"));
    }

    /// `cargo xtask test t` runs that target alone over the `nya` it built, says what is not open and counts the rest.
    #[test]
    fn targets_run_gives_the_tests_their_nya_and_leaves_the_open_ones_to_the_file() {
        let body = "case \"$*\" in\n\
            build*) echo '{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"nya\",\"kind\":[\"bin\"]},\"executable\":\"/built/nya\"}' ;;\n\
            *--no-run) ;;\n\
            *'--exact'*'--skip'*) echo 'ci: ran nya-tests t-0'; echo 'test result: ok. 0 passed' ;;\n\
            *) echo \"test open ... FAILED\"; echo \"test passed ... FAILED\"; echo $NYA_BIN > nya.log; exit 101 ;;\nesac";
        let (scratch, mut ci) = stand_in("ci-test", Mode::Fast, body, "");
        project_commit(&scratch);
        let targets = "[[test]]\nname = \"t\"\npath = \"tests/t.rs\"\n[[test]]\nname = \"u\"\npath = \"tests/u.rs\"\n";
        write(&ci.root, MANIFEST_PATH, targets);
        let row = |name: &str, mark: &str| format!("{{ test = \"tests/t.rs::{name}\", phase = \"P1a\"{mark} }}");
        let rows = format!("[R-1]\ntests = [{}, {}]\n", row("open", ""), row("passed", ", passed = true"));
        write(&ci.root, REQUIREMENTS_PATH, &rows);
        ci.prints_open = false;
        assert!(ci.targets_run(&["t".to_owned()]).is_ok());
        let once = "fails, and it passed once, as its row in tests/requirements.toml says";
        let open = "ci: open 1 listed tests, P1a 1: target/ci-open.txt";
        assert_eq!(ci.printed, [format!("ci: FAIL test tests/t.rs::passed {once}"), open.to_owned()]);
        assert_eq!(ci.file_read("nya.log").ok(), Some("/built/nya\n".to_owned()));
        assert!(calls(&ci, "cargo").iter().all(|call| !call.contains("--test u")), "{:?}", calls(&ci, "cargo"));
        assert!(calls(&ci, "xtask").is_empty(), "{:?}", calls(&ci, "xtask"));

        let unknown = ci.targets_run(&["v".to_owned()]).err().unwrap_or_default().lines;
        assert_eq!(unknown, ["ci: FAIL test v is no test target of Cargo.toml: t, u"]);

        write(&ci.root, MANIFEST_PATH, &targets.replace("\"u\"", "\"shipped\""));
        assert!(ci.targets_run(&["shipped".to_owned()]).is_ok());
        assert_eq!(calls(&ci, "xtask"), ["archives"]);
    }

    /// The checks that build nothing run while the run still waits, and no build starts before its slot.
    #[test]
    fn steps_run_checks_what_needs_no_build_before_it_waits_for_a_slot() {
        let (scratch, mut ci) = stand_in("ci-slot", Mode::Fast, "", "echo \"ci: checked $1\"");
        project_commit(&scratch);
        let Some(queue) = &ci.queue else { panic!("the run has its own queue") };
        let Ok(held) = queue.ticket_take() else { panic!("the slot is free") };
        // Gives the slot back a while after the run has its ticket, and says how long the run waited at least.
        let ticket = queue.directory.join("1");
        let begun = Instant::now();
        let release = std::thread::spawn(move || {
            while !ticket.exists() && begun.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(POLL);
            }
            let waits = Instant::now();
            std::thread::sleep(4 * POLL);
            let waited = waits.elapsed();
            drop(held);
            waited
        });
        let started = ci.lap;
        assert!(ci.steps_run().is_ok());
        let waited = release.join().expect("the slot is given back");
        let waiting = "ci: waiting until 1 earlier runs end, this machine works on 1 at once";
        let place = |wanted: &str| ci.printed.iter().position(|line| line == wanted).expect(wanted);
        for check in ["lines", "hash", "budgets", "structure"] {
            assert!(place(&format!("ci: checked {check}")) < place(waiting), "{check}: {:?}", ci.printed);
        }
        assert!(place(waiting) < place("ci: checked parent"), "{:?}", ci.printed);
        assert_eq!(calls(&ci, "cargo")[0], "fmt --all --check");
        let worked: Duration = ci.times.iter().map(|time| time.duration).sum();
        assert!(worked + waited <= started.elapsed(), "no part counts the wait: {worked:?}");
    }

    #[test]
    fn findings_and_results_parse_only_their_own_form() {
        let finding = "crates/a/src/b.rs:3:14: error[E0277]: no: `x`";
        assert_eq!(
            clippy_finding_parse(finding),
            Some(ClippyFinding { location: "crates/a/src/b.rs:3:14", message: "no: `x`" })
        );
        assert_eq!(
            clippy_finding_parse("a.rs:1:2: warning: w"),
            Some(ClippyFinding { location: "a.rs:1:2", message: "w" })
        );
        for line in ["error: could not compile `a`", "a.rs:1:2: note: n", "a b.rs:1:2: error: e", "a.rs:1: error: e"] {
            assert_eq!(clippy_finding_parse(line), None, "{line}");
        }
        assert_eq!(result_line_parse("test a::b ... ok"), Some(TestResult { name: "a::b", passed: true }));
        assert_eq!(
            result_line_parse("test a - should panic ... FAILED"),
            Some(TestResult { name: "a", passed: false })
        );
        for line in ["test a ... ignored", "test a ... ci: skip a wall time", "test result: ok. 1 passed", "a ... ok"] {
            assert_eq!(result_line_parse(line), None, "{line}");
        }
        assert!(nvim_line_is_total("3 checks, 1 failed") && !nvim_line_is_total("opens 3 checks, late"));
    }

    #[test]
    fn version_after_reads_a_printed_version_and_a_store_path() {
        assert_eq!(version_after("NVIM v0.13.0", "NVIM v"), Some("0.13.0"));
        assert_eq!(version_after("23.1.7", ""), Some("23.1.7"));
        assert_eq!(version_after("/nix/store/k2-mesa-26.3.2/share/vulkan/icd.d/lvp.json", "-mesa-"), Some("26.3.2"));
        assert_eq!(version_after("/nix/store/8z-sdl3-3.4.21", "-sdl3-"), Some("3.4.21"));
        assert_eq!(version_after("/usr/bin/spirv-val", "-spirv-tools-"), None);
    }

    /// The markers of a third party's header stay, one beside it is found.
    #[test]
    fn markers_check_leaves_the_headers_of_a_third_party() {
        let (_scratch, mut ci) = stand_in("ci-third-party", Mode::Fast, "", "");
        for root in MARKER_ROOTS {
            write(&ci.root, &format!("{root}/a.rs"), "");
        }
        let marked = format!("// {}: x\n", MARKERS[0]);
        write(&ci.root, "tests/bind/library/include/a.h", &marked);
        ci.markers_check(&BTreeMap::new());
        assert_eq!(ci.failures, 0, "{:?}", ci.printed);
        write(&ci.root, "tests/bind/own.rs", &marked);
        ci.markers_check(&BTreeMap::new());
        assert_eq!(ci.failures, 1, "{:?}", ci.printed);
    }

    #[test]
    fn marker_problem_allows_only_an_open_row() {
        let table = "| `first_one` | P5 | x |\n| `passed` | P0 | y |\n| P2 | `no_row` | z |\n";
        let rows = temporaries_allowed(table, 1);
        assert_eq!(rows, BTreeMap::from([("first_one".to_owned(), "P5".to_owned())]));
        // Spelled with an `@`, so that the gate does not find them in this file.
        for (line, message) in [
            ("// temporary@(first_one): until P5", None),
            ("// temporary@(first_one): until P6", Some("temporary@(first_one) is removed at P5")),
            ("// temporary@(passed): until P0", Some("temporary@(passed) has no open row in the temporaries table")),
            ("// temporary@(first_one)", Some("a temporary marker is `// temporary@(<name>): until P<n>`")),
            ("see TODO.md", None),
            ("see docs/TODO.md", None),
            ("// TO@DO: x", Some("a TO@DO, FIX@ME, XX@X or HA@CK marker")),
            ("#@[ignore]", Some("an ignored test")),
        ] {
            let (line, message) = (line.replace('@', ""), message.map(|message| message.replace('@', "")));
            assert_eq!(marker_problem(&line, &rows), message, "{line}");
        }
    }

    #[test]
    fn timebox_check_stops_at_twice_the_timebox_without_its_decision() {
        assert_eq!(day_parse("1970-01-01"), Some(0));
        assert_eq!(day_parse("2026-12-23"), Some(20_810));
        assert_eq!(day_parse("2026-13-01"), None);
        for day in ["1970-01-01", "2024-02-29", "2026-12-31", "2027-01-01", "2028-03-01"] {
            assert_eq!(day_parse(day).map(day_format).as_deref(), Some(day));
        }
        let header = "phase: P0\nstarted: 2026-12-22\ntimebox_days: 28\ndesigner_days: 2\n";
        let ran = |header: &str, today: &str| {
            let (_scratch, mut ci) = stand_in(&format!("ci-days-{today}-{}", header.len()), Mode::Fast, "", "");
            ci.timebox_check("P0", &todo_header(header), today);
            ci.printed
        };
        assert_eq!(ran(header, "2027-02-15"), ["ci: P0 days remaining -27 of 28, designer days 2"]);
        let stopped = ran(header, "2027-02-16");
        assert!(
            stopped[1].starts_with("ci: FAIL timebox docs/TODO.md P0 ran 56 days, twice its timebox"),
            "{stopped:?}"
        );
        assert!(stopped[1].contains("dated 2027-02-16 or later"), "{stopped:?}");
        assert_eq!(ran(&format!("{header}timebox_decision: 2027-02-16\n"), "2027-02-20").len(), 1);
        assert_eq!(ran(&format!("{header}timebox_decision: 2027-02-15\n"), "2027-02-20").len(), 2);
    }
}
