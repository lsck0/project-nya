//! `cargo xtask trace`: traceability through `tests/requirements.toml`, PROJECT_SPEC, Development.
//!
//! In go the specs, the listed tests and those of them that failed; out comes a failure for each rule that does not
//! hold. `trace_run` reads them, and then these steps judge:
//!
//! 1. `traceability_check` holds the lists to the specs: `definitions_once_check`, `listed_tests_check`,
//!    `requirements_with_tests_check`, `ticks_check`, `closed_requirements_check`, `gate_harness_items_check`.
//! 2. `listed_tests_exist_check` finds each listed test as a `#[test]` function of its file.
//! 3. `binary_users_tier_check` holds every test file that spawns a built binary to a tier that runs in release.
//!
//! The modes, the test targets, their tiers and the test functions found in a tree live here too, since `cargo xtask
//! parent` reads the same.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display};
use std::fs;
use std::path::Path;

use syn::spanned::Spanned;

use crate::change::git;
use crate::commands::command_usage;
use crate::{
    Failures, ListedTest, PHASES, PROJECT_SPEC_PATH, REQUIREMENTS_PATH, TODO_PATH, file_read, phase_index,
    requirements_listed_tests, toml_parse,
};

const SPEC_PATHS: &[&str] = &["docs/LANGUAGE_SPEC.md", "docs/COMPILER_SPEC.md", PROJECT_SPEC_PATH];
const MANIFEST_PATH: &str = "Cargo.toml";
const TESTS_PATH: &str = "tests";
/// The names whose mention in a test file spawns a built binary, whose target runs in release too.
const SPAWNED_BINARIES: &[&str] = &["NYA_BIN", "nya-sim"];
/// How long a requirement's id is, `R-` and exactly three digits.
const REQUIREMENT_LENGTH: usize = 5;

// --------------------------------------------------------------------------------------------------------- the command

/// `trace --mode <fast|full> [--failing <id>...] [--failing-release <id>...]`.
pub fn trace_run(arguments: &[String]) -> Result<(), Failures> {
    let arguments = arguments_parse("trace", arguments)?;
    let current = current_phase_read()?;
    let listed = requirements_listed_tests()?;
    let requirements = toml_parse(REQUIREMENTS_PATH, &file_read(REQUIREMENTS_PATH)?)?;
    let mut definitions = Vec::new();
    for path in SPEC_PATHS {
        definitions.extend(definitions_parse(path, &file_read(path)?));
    }
    let rows = phase_rows_parse(&file_read(PROJECT_SPEC_PATH)?);
    if rows.is_empty() {
        return Err(Failures::one("trace", PROJECT_SPEC_PATH, "holds no Phases table"));
    }
    let targets = test_targets()?;
    let mut failures = Failures::default();
    let trace = Traceability {
        current: &current,
        mode: arguments.mode,
        listed: &listed,
        requirements: &requirements,
        definitions: &definitions,
        rows: &rows,
        targets: &targets,
        failing: &arguments.failing,
    };
    for line in traceability_check(&trace, &mut failures) {
        line_print(&line);
    }
    listed_tests_exist_check(&targets, &listed, &mut failures);
    let test_files = rust_files(&test_paths("trace")?, |path| fs::read_to_string(path).ok());
    binary_users_tier_check(&targets, &test_files, &mut failures);
    failures.into_result()
}

/// The mode of `cargo xtask ci` a command runs under, PROJECT_SPEC, Development.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Fast,
    Full,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "fast" => Some(Self::Fast),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Full => "full",
        }
    }
}

/// The listed tests that ran in a `cargo xtask ci` run and failed, by id, for each build they failed in.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct FailingTests {
    pub in_debug: BTreeSet<String>,
    pub in_release: BTreeSet<String>,
}

impl FailingTests {
    pub fn contains(&self, id: &str) -> bool {
        self.in_debug.contains(id) || self.in_release.contains(id)
    }

    pub fn of_build(&self, release: bool) -> &BTreeSet<String> {
        if release { &self.in_release } else { &self.in_debug }
    }
}

/// `<command> --mode <fast|full> [--failing <id>...] [--failing-release <id>...]`.
pub struct Arguments {
    pub mode: Mode,
    pub failing: FailingTests,
}

pub fn arguments_parse(command: &str, arguments: &[String]) -> Result<Arguments, Failures> {
    let usage = || Failures::one("xtask", command, command_usage(command));
    let [mode_flag, mode, ids @ ..] = arguments else { return Err(usage()) };
    if mode_flag != "--mode" {
        return Err(usage());
    }
    let mode = Mode::parse(mode).ok_or_else(usage)?;
    let mut failing = FailingTests::default();
    let mut build = None;
    for word in ids {
        match word.as_str() {
            "--failing" => build = Some(&mut failing.in_debug),
            "--failing-release" => build = Some(&mut failing.in_release),
            flag if flag.starts_with("--") => return Err(usage()),
            _ => _ = build.as_mut().ok_or_else(usage)?.insert(word.clone()),
        }
    }
    Ok(Arguments { mode, failing })
}

/// The `phase:` line of `TODO.md`'s header.
pub fn current_phase_read() -> Result<String, Failures> {
    let text = file_read(TODO_PATH)?;
    let phase = text
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix("phase:"))
        .map(|phase| phase.trim().to_owned())
        .ok_or_else(|| Failures::one("trace", TODO_PATH, "its header has no phase line"))?;
    if phase_index(&phase).is_none() {
        return Err(Failures::one("trace", TODO_PATH, format!("phase {phase} is not one of {}", PHASES.join(", "))));
    }
    Ok(phase)
}

/// Writes a `ci: ` line that is no failure, a skip, to stdout.
pub fn line_print(line: &str) {
    // A closed stdout leaves only the exit code to report with.
    let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), format!("{line}\n").as_bytes());
}

// --------------------------------------------------------------------------------------------------------------- specs

/// A requirement's definition line, `- [ ] **R-NNN** ...` or ticked `- [x] **R-NNN** ...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub id: String,
    pub ticked: bool,
    pub location: String,
}

pub fn definitions_parse(path: &str, text: &str) -> Vec<Definition> {
    let mut definitions = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let open = line.strip_prefix("- [ ] **");
        let ticked = line.strip_prefix("- [x] **");
        let Some(rest) = open.or(ticked) else { continue };
        let Some((id, _)) = rest.split_once("**") else { continue };
        if requirement_number(id).is_some() {
            let location = format!("{path}:{}", index + 1);
            definitions.push(Definition { id: id.to_owned(), ticked: ticked.is_some(), location });
        }
    }
    definitions
}

/// The requirement id at the start of `text`.
fn requirement_id_at_start(text: &str) -> Option<u32> {
    let number = requirement_number(text.get(..REQUIREMENT_LENGTH)?)?;
    let next = text.as_bytes().get(REQUIREMENT_LENGTH);
    (!next.is_some_and(u8::is_ascii_digit)).then_some(number)
}

fn requirement_number(id: &str) -> Option<u32> {
    let digits = id.strip_prefix("R-")?;
    if digits.len() != 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// A row of PROJECT_SPEC's Phases table: the requirements it closes, its harness column and its exit gate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhaseRow {
    pub phase: String,
    pub closed: BTreeSet<u32>,
    pub harness: String,
    pub gate: String,
}

pub fn phase_rows_parse(text: &str) -> Vec<PhaseRow> {
    let mut rows = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with("## ") {
            inside = line == "## Phases";
            continue;
        }
        if !inside || !line.starts_with("| P") {
            continue;
        }
        let cells = table_row_cells(line);
        let [phase, _goal, closed, harness, gate, ..] = cells.as_slice() else { continue };
        if phase_index(phase).is_none() {
            continue;
        }
        rows.push(PhaseRow {
            phase: phase.clone(),
            closed: requirements_named(closed),
            harness: harness.clone(),
            gate: gate.clone(),
        });
    }
    rows
}

/// A table row's cells, split at each `|` that no backslash escapes.
pub fn table_row_cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut characters = line.trim().trim_start_matches('|').chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' if characters.peek() == Some(&'|') => {
                cell.push('|');
                characters.next();
            }
            '|' => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            _ => cell.push(character),
        }
    }
    if !cell.trim().is_empty() {
        cells.push(cell.trim().to_owned());
    }
    cells
}

/// The requirement numbers a cell names, `R-026 to R-028` naming the three.
pub fn requirements_named(text: &str) -> BTreeSet<u32> {
    const RANGE_WORD: &str = " to ";
    let mut named = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find("R-") {
        rest = &rest[start..];
        let Some(first) = requirement_id_at_start(rest) else {
            rest = &rest["R-".len()..];
            continue;
        };
        rest = &rest[REQUIREMENT_LENGTH..];
        let last = rest.strip_prefix(RANGE_WORD).and_then(requirement_id_at_start);
        match last {
            Some(last) if last >= first => {
                named.extend(first..=last);
                rest = &rest[RANGE_WORD.len() + REQUIREMENT_LENGTH..];
            }
            _ => {
                named.insert(first);
            }
        }
    }
    named
}

/// The backticked spans of a cell.
fn code_spans(text: &str) -> BTreeSet<&str> {
    text.split('`').skip(1).step_by(2).filter(|span| !span.is_empty()).collect()
}

/// The harness items of a harness cell: its backticked benches, tests, fuzz targets and xtask commands, the
/// artifacts a gate runs. Its other spans name language items and examples, which later rows mention again.
fn harness_items(text: &str) -> BTreeSet<&str> {
    const PREFIXES: &[&str] = &["benches/", "tests/", "fuzz/", "xtask/", "cargo xtask "];
    code_spans(text).into_iter().filter(|span| PREFIXES.iter().any(|prefix| span.starts_with(prefix))).collect()
}

// -------------------------------------------------------------------------------------------------------------- checks

pub struct Traceability<'a> {
    pub current: &'a str,
    /// Under `fast` the full tier's tests did not run, so a tick they hold is left to `cargo xtask ci full`.
    pub mode: Mode,
    pub listed: &'a [ListedTest],
    pub requirements: &'a toml::Table,
    pub definitions: &'a [Definition],
    pub rows: &'a [PhaseRow],
    pub targets: &'a [TestTarget],
    /// The listed tests that ran in this `cargo xtask ci` run and failed, by id.
    pub failing: &'a FailingTests,
}

/// The listed tests of each requirement, by its id.
type HeldTests<'a> = BTreeMap<String, Vec<&'a ListedTest>>;

/// Pushes every failure of the checks and returns the `ci: skip` lines of the ticks left to `cargo xtask ci full`.
pub fn traceability_check(trace: &Traceability, failures: &mut Failures) -> Vec<String> {
    let held = tests_group_by_requirement(trace.requirements, trace.listed);
    definitions_once_check(trace, failures);
    listed_tests_check(trace, failures);
    requirements_with_tests_check(trace, &held, failures);
    let skipped = ticks_check(trace, &held, failures);
    let current = phase_index(trace.current).unwrap_or(0);
    closed_requirements_check(trace, &held, current, failures);
    gate_harness_items_check(trace, current, failures);
    skipped
}

fn tests_group_by_requirement<'a>(requirements: &toml::Table, listed: &'a [ListedTest]) -> HeldTests<'a> {
    let mut held: BTreeMap<String, Vec<&ListedTest>> = BTreeMap::new();
    for (requirement, row) in requirements {
        let entries = row.get("tests").and_then(toml::Value::as_array).into_iter().flatten();
        let ids: BTreeSet<&str> = entries.filter_map(|entry| entry.get("test")?.as_str()).collect();
        held.insert(requirement.clone(), listed.iter().filter(|test| ids.contains(test.id.as_str())).collect());
    }
    held
}

fn definitions_once_check(trace: &Traceability, failures: &mut Failures) {
    let mut defined: BTreeMap<&str, &Definition> = BTreeMap::new();
    for definition in trace.definitions {
        if let Some(first) = defined.insert(&definition.id, definition) {
            let message = format!("defines {}, defined first at {}", definition.id, first.location);
            failures.push("trace", &definition.location, message);
        }
    }
}

/// Every listed test has a phase of the Plan and a declared target.
fn listed_tests_check(trace: &Traceability, failures: &mut Failures) {
    for test in trace.listed {
        if phase_index(&test.phase).is_none() {
            failures.push("trace", &test.id, format!("is tagged {}, no phase of the Plan", test.phase));
        }
        if let Err(message) = listed_function(trace.targets, test) {
            failures.push("trace", &test.id, message);
        }
    }
}

/// Every requirement with tests is defined, and closed by the row of each test's phase.
fn requirements_with_tests_check(trace: &Traceability, held: &HeldTests, failures: &mut Failures) {
    for (requirement, tests) in held {
        if !trace.definitions.iter().any(|definition| definition.id == *requirement) {
            failures.push("trace", REQUIREMENTS_PATH, format!("lists {requirement}, which no spec defines"));
        }
        let Some(number) = requirement_number(requirement) else { continue };
        for test in tests {
            let row = trace.rows.iter().find(|row| row.phase == test.phase);
            if row.is_some_and(|row| !row.closed.contains(&number)) {
                let message = format!("is tagged {}, whose row does not close {requirement}", test.phase);
                failures.push("trace", &test.id, message);
            }
        }
    }
}

/// Every ticked requirement has tests and none that failed; gives the skip line of each test a fast run leaves out.
fn ticks_check(trace: &Traceability, held: &HeldTests, failures: &mut Failures) -> Vec<String> {
    let mut skipped = Vec::new();
    for Definition { id, location, .. } in trace.definitions.iter().filter(|definition| definition.ticked) {
        let tests = held.get(id).map(Vec::as_slice).unwrap_or_default();
        if tests.is_empty() {
            failures.push("trace", location, format!("ticks {id}, which lists no test"));
        }
        for test in tests {
            let in_full_tier = listed_function(trace.targets, test)
                .is_ok_and(|function| target_is_full(trace.targets, &function.target));
            if trace.mode == Mode::Fast && in_full_tier {
                let test = &test.id;
                skipped.push(format!("ci: skip trace {location} ticks {id}, and {test} runs in cargo xtask ci full"));
            } else if trace.failing.contains(&test.id) {
                failures.push("trace", location, format!("ticks {id}, and {} does not pass", test.id));
            }
        }
    }
    skipped
}

/// Every phase up to the current one names tests, one at least for each requirement its row closes.
fn closed_requirements_check(trace: &Traceability, held: &HeldTests, current: usize, failures: &mut Failures) {
    for row in trace.rows.iter().filter(|row| phase_has_begun(&row.phase, current)) {
        let phase = &row.phase;
        if !trace.listed.iter().any(|test| test.phase == *phase) {
            failures.push("trace", REQUIREMENTS_PATH, format!("the gate of {phase} names no test"));
        }
        for number in &row.closed {
            let requirement = format!("R-{number:03}");
            let tests = held.get(&requirement).map(Vec::as_slice).unwrap_or_default();
            if !tests.iter().any(|test| test.phase == *phase) {
                let message = format!("{phase} closes {requirement}, which lists no {phase} test");
                failures.push("trace", REQUIREMENTS_PATH, message);
            }
        }
    }
}

/// No gate of a phase up to the current one names a harness item that only a later row adds.
fn gate_harness_items_check(trace: &Traceability, current: usize, failures: &mut Failures) {
    for (index, row) in trace.rows.iter().enumerate() {
        if !phase_has_begun(&row.phase, current) {
            continue;
        }
        let (rows_so_far, rows_later) = trace.rows.split_at(index + 1);
        let added_so_far: BTreeSet<&str> = rows_so_far.iter().flat_map(|row| harness_items(&row.harness)).collect();
        let named = code_spans(&row.gate);
        for later in rows_later {
            for item in harness_items(&later.harness) {
                if named.contains(item) && !added_so_far.contains(item) {
                    let message =
                        format!("the gate of {} names `{item}`, a harness item of {}", row.phase, later.phase);
                    failures.push("trace", PROJECT_SPEC_PATH, message);
                }
            }
        }
    }
}

fn phase_has_begun(phase: &str, current: usize) -> bool {
    phase_index(phase).is_some_and(|index| index <= current)
}

fn listed_tests_exist_check(targets: &[TestTarget], listed: &[ListedTest], failures: &mut Failures) {
    // Each file parsed once: the listed tests are a hundred times the files.
    let mut found_by_path = BTreeMap::new();
    for test in listed {
        let found = found_by_path.entry(&test.path).or_insert_with(|| {
            let text = fs::read_to_string(&test.path)
                .map_err(|error| FileUnread::Read(format!("its file does not read: {error}")))?;
            file_tests_find(targets, &test.path, &text)
        });
        if let Some(message) = listed_test_missing(targets, test, found) {
            failures.push("trace", &test.id, message);
        }
    }
}

/// Why the tests of a file cannot be found.
enum FileUnread {
    Read(String),
    Parse(String),
}

/// The test functions of the text of the file at `path`.
fn file_tests_find(
    targets: &[TestTarget],
    path: &str,
    text: &str,
) -> Result<BTreeMap<TestFunction, String>, FileUnread> {
    if let Err(error) = syn::parse_file(text) {
        return Err(FileUnread::Parse(format!("its file does not parse: {error}")));
    }
    Ok(tests_found(targets, &[RustFile { path: path.to_owned(), text: text.to_owned() }]))
}

/// Why a listed test is none of the `#[test]` functions `found` in its file under its target's module path, if it is
/// not; a test whose file reads but belongs to no target is the traceability check's to report.
fn listed_test_missing(
    targets: &[TestTarget],
    test: &ListedTest,
    found: &Result<BTreeMap<TestFunction, String>, FileUnread>,
) -> Option<String> {
    if let Err(FileUnread::Read(message)) = found {
        return Some(message.clone());
    }
    let function = listed_function(targets, test).ok()?;
    match found {
        Err(FileUnread::Read(message) | FileUnread::Parse(message)) => Some(message.clone()),
        Ok(found) => (!found.contains_key(&function)).then(|| "is no #[test] function of its file".to_owned()),
    }
}

pub fn binary_users_tier_check(targets: &[TestTarget], files: &[RustFile], failures: &mut Failures) {
    for file in files {
        let Some(target) = target_owning(targets, &file.path) else { continue };
        if target.tier.runs_in_release() {
            continue;
        }
        for binary in SPAWNED_BINARIES.iter().filter(|binary| file.text.contains(*binary)) {
            failures.push(
                "tiers",
                &file.path,
                format!("names {binary} in {}, a target that never runs in release", target.name),
            );
        }
    }
}

// -------------------------------------------------------------------------------------------------------- test targets

/// The builds the gate runs a target on. `Fast` is the development build alone, under both modes. `Full` is release alone,
/// under `cargo xtask ci full`, `[package.metadata.ci] full`. `Both`, `[package.metadata.ci] both`, is the development
/// build under both modes and release beside it under `full`, since a fault of the optimized `nya` shows only there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Fast,
    Full,
    Both,
}

impl Tier {
    pub fn runs_in_debug(self) -> bool {
        self != Self::Full
    }

    pub fn runs_in_release(self) -> bool {
        self != Self::Fast
    }
}

/// A `[[test]]` target of the root package and its tier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestTarget {
    pub name: String,
    pub path: String,
    pub tier: Tier,
}

impl TestTarget {
    /// The directory a `tests/<dir>/main.rs` target owns, or `None` for a one-file target.
    fn directory(&self) -> Option<&str> {
        self.path.strip_suffix("/main.rs")
    }

    fn owns(&self, path: &str) -> bool {
        match self.directory() {
            Some(directory) => path.strip_prefix(directory).is_some_and(|rest| rest.starts_with('/')),
            None => path == self.path,
        }
    }

    /// The module path of a file this target owns: empty for its root, `a::b` for `tests/<dir>/a/b.rs`.
    fn module_path(&self, path: &str) -> Vec<String> {
        let Some(directory) = self.directory() else { return Vec::new() };
        let relative = path[directory.len() + 1..].trim_end_matches(".rs");
        let mut modules: Vec<String> = relative.split('/').map(str::to_owned).collect();
        if modules.last().is_some_and(|last| last == "main" || last == "mod") {
            modules.pop();
        }
        modules
    }
}

pub fn test_targets() -> Result<Vec<TestTarget>, Failures> {
    test_targets_parse(&toml_parse(MANIFEST_PATH, &file_read(MANIFEST_PATH)?)?)
}

pub fn test_targets_parse(manifest: &toml::Table) -> Result<Vec<TestTarget>, Failures> {
    let full = manifest_names(manifest, "full");
    let both = manifest_names(manifest, "both");
    let mut failures = Failures::default();
    let mut targets = Vec::new();
    for entry in manifest.get("test").and_then(toml::Value::as_array).into_iter().flatten() {
        match test_target_parse(entry, &full, &both) {
            Some(target) => targets.push(target),
            None => failures.push("trace", MANIFEST_PATH, "a [[test]] target lacks its name or path"),
        }
    }
    for name in both.iter().filter(|name| full.contains(name)) {
        failures.push("trace", MANIFEST_PATH, format!("[package.metadata.ci] names {name} in full and in both"));
    }
    for key in ["full", "both", "alone"] {
        for name in manifest_names(manifest, key) {
            if !targets.iter().any(|target| target.name == name) {
                let message = format!("[package.metadata.ci] {key} names {name}, no test target");
                failures.push("trace", MANIFEST_PATH, message);
            }
        }
    }
    failures.into_result()?;
    Ok(targets)
}

fn test_target_parse(entry: &toml::Value, full: &[String], both: &[String]) -> Option<TestTarget> {
    let name = entry.get("name")?.as_str()?.to_owned();
    let path = entry.get("path")?.as_str()?.to_owned();
    let mut tier = Tier::Fast;
    if full.contains(&name) {
        tier = Tier::Full;
    } else if both.contains(&name) {
        tier = Tier::Both;
    }
    Some(TestTarget { name, path, tier })
}

/// The names `[package.metadata.ci] <key>` lists.
pub fn manifest_names(manifest: &toml::Table, key: &str) -> Vec<String> {
    let listed = manifest.get("package").and_then(|package| package.get("metadata")?.get("ci")?.get(key)?.as_array());
    let names = listed.into_iter().flatten().filter_map(toml::Value::as_str);
    names.map(str::to_owned).collect()
}

pub fn target_owning<'a>(targets: &'a [TestTarget], path: &str) -> Option<&'a TestTarget> {
    targets.iter().find(|target| target.owns(path))
}

/// Whether `cargo xtask ci full` alone runs the target.
pub fn target_is_full(targets: &[TestTarget], name: &str) -> bool {
    targets.iter().any(|target| target.name == name && !target.tier.runs_in_debug())
}

/// Whether the target may spawn the built `nya`, as every target that runs in release may.
pub fn target_runs_in_release(targets: &[TestTarget], name: &str) -> bool {
    targets.iter().any(|target| target.name == name && target.tier.runs_in_release())
}

/// For a step, the working tree's files under `tests/`, tracked and untracked, ignored ones left out.
pub fn test_paths(step: &str) -> Result<Vec<String>, Failures> {
    let arguments = ["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", TESTS_PATH];
    let listing = git(step, &arguments, Path::new("."))?;
    Ok(listing.split('\0').filter(|path| !path.is_empty() && Path::new(path).is_file()).map(str::to_owned).collect())
}

/// A Rust file's path and text.
pub struct RustFile {
    pub path: String,
    pub text: String,
}

/// Each Rust file among the paths that `read` gives a text for.
pub fn rust_files<Read>(paths: &[String], read: Read) -> Vec<RustFile>
where
    Read: Fn(&str) -> Option<String>,
{
    let mut files = Vec::new();
    for path in paths.iter().filter(|path| path.ends_with(".rs")) {
        if let Some(text) = read(path) {
            files.push(RustFile { path: path.clone(), text });
        }
    }
    files
}

// ------------------------------------------------------------------------------------------------------ test functions

/// A `#[test]` function of a target, by the name `cargo test --test <target> -- --exact` takes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TestFunction {
    pub target: String,
    pub name: String,
}

impl Display for TestFunction {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{}::{}", self.target, self.name)
    }
}

/// The listed test's target and `--exact` name, or why it is no test function of a declared target.
pub fn listed_function(targets: &[TestTarget], test: &ListedTest) -> Result<TestFunction, String> {
    let target = target_owning(targets, &test.path).ok_or("its file belongs to no [[test]] target of Cargo.toml")?;
    let mut name = target.module_path(&test.path);
    name.push(test.function.clone());
    Ok(TestFunction { target: target.name.clone(), name: name.join("::") })
}

/// Every test function of the given files that a target owns, with its body hash; a file that does not
/// parse holds none.
pub fn tests_found(targets: &[TestTarget], files: &[RustFile]) -> BTreeMap<TestFunction, String> {
    let mut found = BTreeMap::new();
    for file in files {
        let Some(target) = target_owning(targets, &file.path) else { continue };
        let Ok(syntax) = syn::parse_file(&file.text) else { continue };
        let Some(source) = text_parsed(&file.text, &syntax) else { continue };
        let mut bodies = Vec::new();
        if test_bodies(source, &syntax.items, &target.module_path(&file.path), &mut bodies).is_none() {
            continue;
        }
        for body in bodies {
            found.insert(TestFunction { target: target.name.clone(), name: body.name }, body.hash);
        }
    }
    found
}

/// A `#[test]` function of a file: its path from the crate root and the hash of its body.
struct TestBody {
    name: String,
    hash: String,
}

/// The `#[test]` functions of a file's items, each named under `modules` and the inline modules around it; none when a
/// span does not index `source`.
fn test_bodies(source: &str, items: &[syn::Item], modules: &[String], found: &mut Vec<TestBody>) -> Option<()> {
    let path_of = |name: &syn::Ident| [modules, &[name.to_string()]].concat();
    for item in items {
        match item {
            syn::Item::Fn(function) if item_is_test(&function.attrs) => {
                let name = path_of(&function.sig.ident).join("::");
                found.push(TestBody { name, hash: body_hash(source, function)? });
            }
            syn::Item::Mod(module) => {
                if let Some((_, inner)) = &module.content {
                    test_bodies(source, inner, &path_of(&module.ident), found)?;
                }
            }
            _ => {}
        }
    }
    Some(())
}

/// The text `syn::parse_file` parses: `text` past the byte order mark and the shebang line it strips first.
pub fn text_parsed<'text>(text: &'text str, file: &syn::File) -> Option<&'text str> {
    let after_mark = text.strip_prefix('\u{feff}').unwrap_or(text);
    let shebang_length = file.shebang.as_ref().map_or(0, String::len);
    after_mark.get(shebang_length..)
}

fn item_is_test(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| attribute.path().is_ident("test"))
}

/// The xxh3-128 of a test's body, its block re-lexed so comments and whitespace drop out: a test renamed or moved
/// keeps it. `source` is the text `syn` parsed, past the byte order mark and shebang it strips, so spans index it.
fn body_hash(source: &str, function: &syn::ItemFn) -> Option<String> {
    let body = source.get(function.block.span().byte_range())?;
    let tokens = body.parse::<proc_macro2::TokenStream>().map_or_else(|_| body.to_owned(), |tokens| tokens.to_string());
    Some(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(tokens.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, phase: &str) -> ListedTest {
        let (path, function) = id.split_once("::").expect("a test id has a path");
        ListedTest {
            id: id.to_owned(),
            path: path.to_owned(),
            function: function.to_owned(),
            phase: phase.to_owned(),
            hash: None,
            slow_mark: None,
            passed: crate::PassMark::Nothing,
        }
    }

    fn targets() -> Vec<TestTarget> {
        let manifest: toml::Table = "[package.metadata.ci]\nfull = [\"simulation\"]\nboth = [\"commands\"]\n\
            [[test]]\nname = \"cli\"\npath = \"tests/cli/main.rs\"\n\
            [[test]]\nname = \"simulation\"\npath = \"tests/simulation/main.rs\"\n\
            [[test]]\nname = \"commands\"\npath = \"tests/commands.rs\"\n\
            [[test]]\nname = \"checklist\"\npath = \"tests/checklist.rs\"\n"
            .parse()
            .expect("the manifest parses");
        let Ok(targets) = test_targets_parse(&manifest) else { panic!("the targets parse") };
        targets
    }

    #[test]
    fn test_targets_read_their_tier() {
        let tiers: Vec<Tier> = targets().iter().map(|target| target.tier).collect();
        assert_eq!(tiers, [Tier::Fast, Tier::Full, Tier::Both, Tier::Fast]);
        for (name, only_full, in_release) in
            [("cli", false, false), ("simulation", true, true), ("commands", false, true), ("checklist", false, false)]
        {
            assert_eq!(target_is_full(&targets(), name), only_full, "{name}");
            assert_eq!(target_runs_in_release(&targets(), name), in_release, "{name}");
        }
        let manifest: toml::Table =
            "[package.metadata.ci]\nfull = [\"absent\"]\nboth = [\"absent\"]\nalone = [\"gone\"]\n"
                .parse()
                .expect("parses");
        let failures = test_targets_parse(&manifest).expect_err("a full name that is no target fails");
        assert_eq!(
            failures.lines,
            [
                "ci: FAIL trace Cargo.toml [package.metadata.ci] names absent in full and in both",
                "ci: FAIL trace Cargo.toml [package.metadata.ci] full names absent, no test target",
                "ci: FAIL trace Cargo.toml [package.metadata.ci] both names absent, no test target",
                "ci: FAIL trace Cargo.toml [package.metadata.ci] alone names gone, no test target",
            ]
        );
    }

    #[test]
    fn listed_function_names_the_target_and_module_path() {
        let targets = targets();
        let function = |id| listed_function(&targets, &listed(id, "P0"));
        let expected = |target: &str, name: &str| Ok(TestFunction { target: target.into(), name: name.into() });
        assert_eq!(function("tests/cli/commands.rs::r010_a"), expected("cli", "commands::r010_a"));
        assert_eq!(function("tests/cli/main.rs::r010_a"), expected("cli", "r010_a"));
        assert_eq!(function("tests/checklist.rs::r378_a"), expected("checklist", "r378_a"));
        assert!(function("tests/examples.rs::r106_a").is_err());
        assert!(function("tests/client/commands.rs::r010_a").is_err());
    }

    fn rust_file(path: &str, text: &str) -> RustFile {
        RustFile { path: path.to_owned(), text: text.to_owned() }
    }

    #[test]
    fn tests_found_walks_inline_modules_and_skips_non_tests() {
        let text = "#[test]\nfn a() {}\nfn helper() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn b() {}\n}\n";
        let files = [rust_file("tests/cli/commands.rs", text), rust_file("tests/examples.rs", text)];
        let found = tests_found(&targets(), &files);
        let names: Vec<&str> = found.keys().map(|test| test.name.as_str()).collect();
        assert_eq!(names, ["commands::a", "commands::tests::b"]);
    }

    #[test]
    fn requirements_named_expands_ranges() {
        let named = requirements_named("R-015 (part), R-026 to R-028, R-1, R-3001, R-100 to R-099");
        assert_eq!(named.into_iter().collect::<Vec<_>>(), [15, 26, 27, 28, 99, 100]);
    }

    #[test]
    fn phase_rows_split_unescaped_pipes_only() {
        let text = "## Phases\n\n| phase | goal | closed | harness | gate | risk |\n\
            | :- | :- | :- | :- | :- | :- |\n\
            | P0 | a \\| b | R-010, R-020 to R-021 | `tool` | runs `tool` | none |\n\n\
            ## Other\n| P1a | x | R-1 | y | z | w |\n";
        let rows = phase_rows_parse(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].phase, "P0");
        assert_eq!(rows[0].closed.iter().copied().collect::<Vec<_>>(), [10, 20, 21]);
        assert_eq!(rows[0].gate, "runs `tool`");
    }

    #[test]
    fn definitions_parse_reads_ticks_and_locations() {
        let text = "intro\n- [ ] **R-001** one\n- [x] **R-002** two\n- [ ] **bold** not one\n";
        let definitions = definitions_parse("docs/X.md", text);
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions[1], Definition { id: "R-002".into(), ticked: true, location: "docs/X.md:3".into() });
    }

    struct World {
        listed: Vec<ListedTest>,
        requirements: toml::Table,
        definitions: Vec<Definition>,
        rows: Vec<PhaseRow>,
        targets: Vec<TestTarget>,
    }

    fn world() -> World {
        World {
            listed: vec![listed("tests/cli/commands.rs::r010_a", "P0"), listed("tests/checklist.rs::r020_b", "P1a")],
            requirements: "[R-010]\ntests = [{ test = \"tests/cli/commands.rs::r010_a\", phase = \"P0\" }]\n\
                [R-020]\ntests = [{ test = \"tests/checklist.rs::r020_b\", phase = \"P1a\" }]\n"
                .parse()
                .expect("the requirements parse"),
            definitions: vec![
                Definition { id: "R-010".into(), ticked: false, location: "docs/A.md:1".into() },
                Definition { id: "R-020".into(), ticked: false, location: "docs/A.md:2".into() },
            ],
            rows: vec![
                PhaseRow {
                    phase: "P0".into(),
                    closed: BTreeSet::from([10]),
                    harness: "`seeds`".into(),
                    gate: "g".into(),
                },
                PhaseRow {
                    phase: "P1a".into(),
                    closed: BTreeSet::from([20]),
                    harness: "`fuzz`".into(),
                    gate: "h".into(),
                },
            ],
            targets: targets(),
        }
    }

    fn check(world: &World, failing: &[&str]) -> Vec<String> {
        let (failures, skipped) = check_in(Mode::Full, world, failing);
        assert_eq!(skipped, Vec::<String>::new());
        failures
    }

    /// The failure lines and the skip lines of a check under the mode.
    fn check_in(mode: Mode, world: &World, failing: &[&str]) -> (Vec<String>, Vec<String>) {
        let in_debug = failing.iter().map(|id| (*id).to_owned()).collect();
        let failing = FailingTests { in_debug, ..FailingTests::default() };
        let trace = Traceability {
            current: "P0",
            mode,
            listed: &world.listed,
            requirements: &world.requirements,
            definitions: &world.definitions,
            rows: &world.rows,
            targets: &world.targets,
            failing: &failing,
        };
        let mut failures = Failures::default();
        let skipped = traceability_check(&trace, &mut failures);
        (failures.lines, skipped)
    }

    #[test]
    fn traceability_passes_a_consistent_world() {
        assert_eq!(check(&world(), &[]), Vec::<String>::new());
    }

    #[test]
    fn traceability_judges_a_tick_by_its_tests_results_alone() {
        let mut world = world();
        world.definitions[0].ticked = true;
        assert_eq!(
            check(&world, &["tests/cli/commands.rs::r010_a"]),
            ["ci: FAIL trace docs/A.md:1 ticks R-010, and tests/cli/commands.rs::r010_a does not pass"]
        );
        world.definitions[0].ticked = false;
        world.definitions[1].ticked = true;
        assert_eq!(check(&world, &[]), Vec::<String>::new(), "a passing test of a later phase holds its tick");
        assert_eq!(
            check(&world, &["tests/checklist.rs::r020_b"]),
            ["ci: FAIL trace docs/A.md:2 ticks R-020, and tests/checklist.rs::r020_b does not pass"]
        );
    }

    #[test]
    fn traceability_fails_a_gate_naming_no_test_and_an_untested_closed_requirement() {
        let mut world = world();
        world.rows[0].closed.insert(11);
        world.definitions.push(Definition { id: "R-011".into(), ticked: false, location: "docs/A.md:3".into() });
        assert_eq!(
            check(&world, &[]),
            ["ci: FAIL trace tests/requirements.toml P0 closes R-011, which lists no P0 test"]
        );
        world.listed.remove(0);
        let lines = check(&world, &[]);
        assert!(
            lines.contains(&"ci: FAIL trace tests/requirements.toml the gate of P0 names no test".to_owned()),
            "{lines:?}"
        );
    }

    #[test]
    fn traceability_fails_an_undefined_or_twice_defined_requirement() {
        let mut world = world();
        world.definitions.push(Definition { id: "R-010".into(), ticked: false, location: "docs/B.md:9".into() });
        world.definitions.remove(1);
        assert_eq!(
            check(&world, &[]),
            [
                "ci: FAIL trace docs/B.md:9 defines R-010, defined first at docs/A.md:1",
                "ci: FAIL trace tests/requirements.toml lists R-020, which no spec defines"
            ]
        );
    }

    #[test]
    fn traceability_fails_a_test_of_a_phase_not_closing_its_requirement() {
        let mut world = world();
        world.listed[1].phase = "P0".into();
        world.requirements = "[R-010]\ntests = [{ test = \"tests/cli/commands.rs::r010_a\", phase = \"P0\" }]\n\
            [R-020]\ntests = [{ test = \"tests/checklist.rs::r020_b\", phase = \"P0\" }]\n"
            .parse()
            .expect("parses");
        assert_eq!(
            check(&world, &[]),
            ["ci: FAIL trace tests/checklist.rs::r020_b is tagged P0, whose row does not close R-020"]
        );
    }

    #[test]
    fn traceability_fails_a_gate_naming_a_later_harness_item() {
        let mut world = world();
        world.rows[1].harness = "`benches/runtime`, `first_light`".into();
        world.rows[0].gate = "`benches/runtime` and `first_light` pass".into();
        assert_eq!(
            check(&world, &[]),
            ["ci: FAIL trace docs/PROJECT_SPEC.md the gate of P0 names `benches/runtime`, a harness item of P1a"]
        );
        world.rows[0].harness = "`seeds`, `benches/runtime`".into();
        assert_eq!(check(&world, &[]), Vec::<String>::new());
    }

    #[test]
    fn traceability_leaves_a_later_gate_to_its_phase() {
        let mut world = world();
        world.rows.push(PhaseRow {
            phase: "P1b".into(),
            closed: BTreeSet::new(),
            harness: "`benches/later`".into(),
            gate: String::new(),
        });
        world.rows[1].gate = "`benches/later` passes".into();
        assert_eq!(check(&world, &[]), Vec::<String>::new());
    }

    #[test]
    fn traceability_fails_a_test_outside_any_target_or_phase() {
        let mut world = world();
        world.listed.push(listed("tests/examples.rs::r010_c", "P9x"));
        let lines = check(&world, &[]);
        assert_eq!(
            lines,
            [
                "ci: FAIL trace tests/examples.rs::r010_c is tagged P9x, no phase of the Plan",
                "ci: FAIL trace tests/examples.rs::r010_c its file belongs to no [[test]] target of Cargo.toml"
            ]
        );
    }

    #[test]
    fn traceability_leaves_a_full_tier_tick_to_full_mode() {
        let mut world = world();
        world.listed[0] = listed("tests/simulation/schedule.rs::r010_a", "P0");
        world.requirements = "[R-010]\ntests = [{ test = \"tests/simulation/schedule.rs::r010_a\", phase = \"P0\" }]\n\
            [R-020]\ntests = [{ test = \"tests/checklist.rs::r020_b\", phase = \"P1a\" }]\n"
            .parse()
            .expect("the requirements parse");
        world.definitions[0].ticked = true;
        assert_eq!(
            check_in(Mode::Fast, &world, &[]),
            (
                Vec::new(),
                vec![
                    concat!(
                        "ci: skip trace docs/A.md:1 ticks R-010, ",
                        "and tests/simulation/schedule.rs::r010_a runs in cargo xtask ci full"
                    )
                    .to_owned()
                ]
            )
        );
        assert_eq!(check_in(Mode::Full, &world, &[]), (Vec::new(), Vec::new()));
        assert_eq!(
            check(&world, &["tests/simulation/schedule.rs::r010_a"]),
            ["ci: FAIL trace docs/A.md:1 ticks R-010, and tests/simulation/schedule.rs::r010_a does not pass"]
        );
    }

    #[test]
    fn traceability_leaves_a_later_full_tier_tick_to_full_mode() {
        let mut world = world();
        world.listed[1] = listed("tests/simulation/main.rs::r020_b", "P1a");
        world.requirements = "[R-010]\ntests = [{ test = \"tests/cli/commands.rs::r010_a\", phase = \"P0\" }]\n\
            [R-020]\ntests = [{ test = \"tests/simulation/main.rs::r020_b\", phase = \"P1a\" }]\n"
            .parse()
            .expect("the requirements parse");
        world.definitions[1].ticked = true;
        assert_eq!(
            check_in(Mode::Fast, &world, &[]),
            (
                Vec::new(),
                vec![
                    "ci: skip trace docs/A.md:2 ticks R-020, and tests/simulation/main.rs::r020_b runs in cargo xtask \
                     ci full"
                        .to_owned()
                ]
            )
        );
        assert_eq!(check_in(Mode::Full, &world, &[]), (Vec::new(), Vec::new()));
    }

    #[test]
    fn tests_found_hashes_bodies_so_a_renamed_test_keeps_its_hash() {
        let before = "#[test]\nfn a() { assert_eq!(1, 1); }\n#[test]\nfn b() { assert!(true); }\n";
        let after = "#[test]\nfn renamed() {\n    // a comment\n    assert_eq!(1,  1);\n}\n";
        let found = |text: &str| tests_found(&targets(), &[rust_file("tests/checklist.rs", text)]);
        let (before, after) = (found(before), found(after));
        let hash = |found: &BTreeMap<TestFunction, String>, name: &str| {
            found[&TestFunction { target: "checklist".into(), name: name.into() }].clone()
        };
        assert_eq!(hash(&before, "a"), hash(&after, "renamed"));
        assert_ne!(hash(&before, "a"), hash(&before, "b"));
    }

    #[test]
    fn tests_found_hashes_the_same_body_behind_a_byte_order_mark_or_shebang() {
        let body = "#[test]\nfn a() { assert_eq!(\"\u{e9}\u{e9}\", \"\u{e9}\u{e9}\"); }\n";
        let hash = |text: String| {
            tests_found(&targets(), &[rust_file("tests/checklist.rs", &text)])
                [&TestFunction { target: "checklist".into(), name: "a".into() }]
                .clone()
        };
        let plain = hash(body.to_owned());
        assert_eq!(hash(format!("\u{feff}{body}")), plain);
        assert_eq!(hash(format!("#!/usr/bin/env run\n{body}")), plain);
        assert_eq!(hash(format!("\u{feff}#!/usr/bin/env run\n{body}")), plain);
    }

    #[test]
    fn listed_test_missing_finds_a_test_inside_an_inline_module() {
        let text =
            "#[test]\nfn r010_top() {}\nmod nested {\n    #[test]\n    fn r010_inner() {}\n}\nfn r010_plain() {}\n";
        let missing_from = |id: &str, text: &str| {
            let test = listed(id, "P0");
            listed_test_missing(&targets(), &test, &file_tests_find(&targets(), &test.path, text))
        };
        let missing = |id: &str| missing_from(id, text);
        assert_eq!(missing("tests/cli/commands.rs::r010_top"), None);
        assert_eq!(missing("tests/cli/commands.rs::nested::r010_inner"), None);
        assert_eq!(missing("tests/cli/commands.rs::r010_plain").as_deref(), Some("is no #[test] function of its file"));
        assert_eq!(
            missing("tests/cli/commands.rs::r010_absent").as_deref(),
            Some("is no #[test] function of its file")
        );
        assert_eq!(missing("tests/examples.rs::r010_top"), None, "a file outside every target is traceability's");
        let broken = missing_from("tests/cli/commands.rs::r010_top", "fn (");
        assert!(broken.is_some_and(|message| message.starts_with("its file does not parse")));
        assert_eq!(missing_from("tests/examples.rs::r010_top", "fn ("), None);
    }

    #[test]
    fn binary_users_tier_check_fails_a_fast_target_naming_a_spawned_binary() {
        let files = [
            rust_file("tests/cli/commands.rs", "env(\"NYA_BIN\"); Command::new(\"nya-sim\")"),
            rust_file("tests/simulation/main.rs", "env(\"NYA_BIN\")"),
            rust_file("tests/commands.rs", "env(\"NYA_BIN\")"),
            rust_file("tests/checklist.rs", "fn plain() {}"),
            rust_file("tests/examples.rs", "env(\"NYA_BIN\")"),
        ];
        let mut failures = Failures::default();
        binary_users_tier_check(&targets(), &files, &mut failures);
        assert_eq!(
            failures.lines,
            [
                "ci: FAIL tiers tests/cli/commands.rs names NYA_BIN in cli, a target that never runs in release",
                "ci: FAIL tiers tests/cli/commands.rs names nya-sim in cli, a target that never runs in release"
            ]
        );
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn arguments_parse_reads_mode_and_failing_ids() {
        let words = strings(&["--mode", "full", "--failing", "a", "b", "--failing-release", "b", "c"]);
        let Ok(parsed) = arguments_parse("trace", &words) else { panic!("parses") };
        assert_eq!(parsed.mode, Mode::Full);
        assert_eq!(parsed.failing.of_build(false).iter().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(parsed.failing.of_build(true).iter().collect::<Vec<_>>(), ["b", "c"]);
        let Ok(fast) = arguments_parse("trace", &strings(&["--mode", "fast"])) else { panic!("parses") };
        assert_eq!((fast.mode, fast.failing), (Mode::Fast, FailingTests::default()));
        for wrong in
            [&["--mode", "sample"][..], &["fast"], &[], &["--mode", "fast", "--other"], &["--mode", "fast", "a"]]
        {
            let Err(failures) = arguments_parse("parent", &strings(wrong)) else { panic!("{wrong:?} parses") };
            assert_eq!(failures.lines, [format!("ci: FAIL xtask parent {}", command_usage("parent"))], "{wrong:?}");
        }
    }

    #[test]
    fn test_function_displays_target_and_name() {
        let function = TestFunction { target: "cli".into(), name: "commands::new".into() };
        assert_eq!(function.to_string(), "cli::commands::new");
    }
}
