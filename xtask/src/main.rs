//! The project's commands, `cargo xtask <command>`, the gate `ci` and what it calls among them, outside the line
//! budget.
//!
//! `main` hands the command line to `commands::command_line_run`, whose table names every command. Every failure is one
//! line, `ci: FAIL <step> <path or test> <message>`, and a command with failures exits 1.
//!
//! These commands live in this file, and the others in a module each:
//!
//! - `hash_run` freezes the gate tests. Without a flag it prints each listed test's hash and with `--write` it writes
//!   them; `--check` compares the frozen ones with the tests, `frozen_check`, and with the parent's,
//!   `frozen_change_check`.
//! - `bench_run` measures the rows of `benches/budgets.toml`: `benches_build`, `BenchRun::rows_time` for the wall
//!   times, `BenchRun::rows_count` for the instructions, `BenchRun::row_judge` for each row against its budget. Under
//!   `--check` it writes the budgets that change, `budgets_text_set`.
//! - `structure_run` holds every file to the layout: `layout::layout_check`, `test_mirror_check`,
//!   `disallowed_allow_check`, `llvm_names_check`, `manifest_check`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

// A dependency only so `Cargo.lock` pins the runner `bench` builds into the target directory.
use gungraun_runner as _;
use harness::sim::{Platform, wall_time_clause_runs};
use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::Visit;

mod archives;
mod change;
mod ci;
mod commands;
mod commits;
mod counts;
mod documents;
mod failed_tests;
mod fuzz_smoke;
mod hook;
mod layout;
mod lines;
mod parent;
mod passes;
#[cfg(test)]
#[path = "../../tests/process.rs"]
#[allow(dead_code, reason = "these tests start their processes through scripts and cargo's configuration")]
mod process;
mod queue;
mod same;
mod scaling;
mod style;
mod trace;
mod tree_writes;

use change::{Change, NOTHING_LINE};
use counts::{Counts, bench_id, counts_measure};

const REQUIREMENTS_PATH: &str = "tests/requirements.toml";
const BUDGETS_PATH: &str = "benches/budgets.toml";
const PROJECT_SPEC_PATH: &str = "docs/PROJECT_SPEC.md";
const TODO_PATH: &str = "docs/TODO.md";
const PHASES: &[&str] =
    &["P0", "P1a", "P1b", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10", "P11", "P12", "P13"];

// ------------------------------------------------------------------------------------------------------------ commands

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    commands::command_line_run(&arguments).unwrap_or_else(failures_report)
}

fn failures_report(failures: Failures) -> ExitCode {
    let text: String = failures.lines.iter().map(|line| format!("{line}\n")).collect();
    // A closed stdout leaves only the exit code to report with.
    let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes());
    ExitCode::FAILURE
}

/// Fails the first argument a command has no use for.
fn arguments_end(command: &str, rest: &[String]) -> Result<(), Failures> {
    let Some(argument) = rest.first() else { return Ok(()) };
    Err(Failures::one("xtask", command, format!("unknown argument {argument}, {}", commands::command_usage(command))))
}

fn stdout_write(step: &str, text: &str) -> Result<(), Failures> {
    std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes())
        .map_err(|error| Failures::one(step, "stdout", error))
}

// ------------------------------------------------------------------------------------------------------------ failures

#[derive(Default)]
struct Failures {
    lines: Vec<String>,
}

impl Failures {
    fn push<Location, Message>(&mut self, step: &str, location: Location, message: Message)
    where
        Location: Display,
        Message: Display,
    {
        self.lines.push(format!("ci: FAIL {step} {location} {message}"));
    }

    fn one<Location, Message>(step: &str, location: Location, message: Message) -> Self
    where
        Location: Display,
        Message: Display,
    {
        let mut failures = Self::default();
        failures.push(step, location, message);
        failures
    }

    fn into_result(self) -> Result<(), Self> {
        if self.lines.is_empty() { Ok(()) } else { Err(self) }
    }
}

// ------------------------------------------------------------------------------------------- files every command reads

fn file_read(path: &str) -> Result<String, Failures> {
    fs::read_to_string(path).map_err(|error| Failures::one("read", path, error))
}

fn toml_parse(path: &str, text: &str) -> Result<toml::Table, Failures> {
    text.parse::<toml::Table>().map_err(|error| Failures::one("toml", path, error.to_string().replace('\n', " ")))
}

/// A `[table]` or `[[array]]` header line of bare dotted keys, so no line of a multi-line array is one.
fn table_header_is(line: &str) -> bool {
    let line = line.split_once(" #").map_or(line, |(header, _comment)| header).trim();
    let array_keys = line.strip_prefix("[[").and_then(|rest| rest.strip_suffix("]]"));
    let table_keys = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']'));
    let Some(keys) = array_keys.or(table_keys) else { return false };
    !keys.is_empty() && keys.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
}

/// A test `tests/requirements.toml` lists: `tests/<name>.rs::<function>` or `tests/<dir>/<part>.rs::<function>`. It has
/// what a run saw of it pass, `passes::requirements_mark`, and its failure then fails a run whatever its phase.
struct ListedTest {
    id: String,
    path: String,
    function: String,
    phase: String,
    slow_mark: Option<SlowMark>,
    passed: PassMark,
}

/// What of a listed test a run saw pass. A row with a mark holds the test from then on, whatever its phase.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
enum PassMark {
    #[default]
    Nothing,
    /// All but the clause of wall time, which only a release on the idle reference machine measures.
    AllButWallTime,
    Whole,
}

impl PassMark {
    const WRITTEN: [Self; 2] = [Self::AllButWallTime, Self::Whole];

    /// The value of `passed` in a row, as TOML writes it.
    fn value(self) -> &'static str {
        match self {
            Self::Nothing => "false",
            Self::AllButWallTime => "\"all but wall time\"",
            Self::Whole => "true",
        }
    }

    fn is_held(self) -> bool {
        self > Self::Nothing
    }
}

/// How a row marks a test that runs for minutes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SlowMark {
    /// It is open: `cargo xtask ci fast` may stop it at `ci::OPEN_LIMIT` while its phase has not passed.
    WhileOpen,
    /// It passes: `cargo xtask ci` runs it to its end beside the steps after it.
    Passing,
}

impl SlowMark {
    const ALL: [Self; 2] = [Self::WhileOpen, Self::Passing];

    fn key(self) -> &'static str {
        match self {
            Self::WhileOpen => "slow_while_open",
            Self::Passing => "slow_passing",
        }
    }
}

fn requirements_listed_tests() -> Result<Vec<ListedTest>, Failures> {
    listed_tests_parse(&file_read(REQUIREMENTS_PATH)?)
}

/// The tests a `requirements.toml` lists, once each, by id; one tagged with two phases is an error, since its gate
/// is one.
fn listed_tests_parse(text: &str) -> Result<Vec<ListedTest>, Failures> {
    let table = toml_parse(REQUIREMENTS_PATH, text)?;
    let mut failures = Failures::default();
    let mut tests = Vec::new();
    for (requirement, row) in &table {
        let Some(entries) = row.get("tests").and_then(toml::Value::as_array) else {
            failures.push("requirements", requirement, "has no tests array");
            continue;
        };
        for entry in entries {
            match listed_test_parse(requirement, entry) {
                Ok(test) => tests.push(test),
                Err(problem) => failures.lines.extend(problem.lines),
            }
        }
    }
    tests.sort_by(|left, right| left.id.cmp(&right.id));
    for pair in tests.windows(2) {
        let [first, second] = pair else { continue };
        if first.id == second.id && first.phase != second.phase {
            failures.push("requirements", &first.id, format!("is tagged {} and {}", first.phase, second.phase));
        }
        if first.id == second.id && first.slow_mark != second.slow_mark {
            failures.push("requirements", &first.id, "is not marked slow alike in all of its entries");
        }
    }
    failures.into_result()?;
    tests.dedup_by(|removed, kept| {
        let is_same = removed.id == kept.id;
        if is_same {
            kept.passed = kept.passed.max(removed.passed);
        }
        is_same
    });
    Ok(tests)
}

fn listed_test_parse(requirement: &str, entry: &toml::Value) -> Result<ListedTest, Failures> {
    let field = |key: &str| {
        let text = entry.get(key).and_then(toml::Value::as_str);
        text.ok_or_else(|| Failures::one("requirements", requirement, "a test entry lacks its test or phase"))
    };
    let id = field("test")?;
    let phase = field("phase")?;
    let Some((path, function)) = id.split_once("::") else {
        return Err(Failures::one("requirements", id, "is not <path>::<function>"));
    };
    let slow_mark = slow_mark_parse(id, entry)?;
    let passed = match entry.get("passed") {
        None => PassMark::Nothing,
        Some(value) => {
            let mark = PassMark::WRITTEN.into_iter().find(|mark| mark.value() == value.to_string());
            let message = "has a passed that is neither true nor \"all but wall time\"";
            mark.ok_or_else(|| Failures::one("requirements", id, message))?
        }
    };
    if passed.is_held() && slow_mark == Some(SlowMark::WhileOpen) {
        return Err(Failures::one("requirements", id, "is marked slow_while_open and passed"));
    }
    Ok(ListedTest {
        id: id.to_owned(),
        path: path.to_owned(),
        function: function.to_owned(),
        phase: phase.to_owned(),
        slow_mark,
        passed,
    })
}

fn slow_mark_parse(id: &str, entry: &toml::Value) -> Result<Option<SlowMark>, Failures> {
    let mut found = None;
    for mark in SlowMark::ALL {
        let Some(value) = entry.get(mark.key()) else { continue };
        if value.as_bool() != Some(true) {
            return Err(Failures::one("requirements", id, format!("has a {} that is not true", mark.key())));
        }
        if found.is_some() {
            return Err(Failures::one("requirements", id, "is marked slow_while_open and slow_passing"));
        }
        found = Some(mark);
    }
    Ok(found)
}

fn todo_phase_read() -> Result<String, Failures> {
    file_read(TODO_PATH)?
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix("phase:").map(|phase| phase.trim().to_owned()))
        .ok_or_else(|| Failures::one("bench", TODO_PATH, "has no phase in its header"))
}

fn phase_index(phase: &str) -> Option<usize> {
    PHASES.iter().position(|known| *known == phase)
}

// ---------------------------------------------------------------------------------------------------------------- hash

const FROZEN_PATHS: &[&str] = &[REQUIREMENTS_PATH, BUDGETS_PATH, passes::GOLDEN_PASSING_PATH];

/// `hash` prints each listed test's hash, `hash --check [--parent <sha|none>]` compares them with the frozen ones in
/// `benches/budgets.toml` and those across the change, `hash --write` stores them there.
fn hash_run(arguments: &[String]) -> Result<(), Failures> {
    let tests = requirements_listed_tests()?;
    let Some((flag, rest)) = arguments.split_first() else { return hashes_print(&tests) };
    match flag.as_str() {
        "--check" => {
            let arguments = Change::from_arguments("hash", rest, Path::new("."))?;
            arguments_end("hash", &arguments.rest)?;
            hash_check(tests, &arguments.change)
        }
        "--write" => hash_write(&tests),
        _ => arguments_end("hash", arguments),
    }
}

fn hashes_print(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut sources = TestSources::default();
    for test in tests {
        stdout_write("hash", &format!("\"{}\" = \"{}\"\n", test.id, sources.hash(test)?))?;
    }
    Ok(())
}

fn hash_check(tests: Vec<ListedTest>, change: &Change) -> Result<(), Failures> {
    let budgets = toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)?;
    let now = FrozenGate { tests, budgets, golden_passing: String::new() };
    let mut sources = TestSources::default();
    let mut failures = frozen_check(&now, |test| sources.hash(test));
    let judged = change.check(Path::new("."), FROZEN_PATHS, |before, after, decides| {
        frozen_change_check(&FrozenGate::parse(before)?, &FrozenGate::parse(after)?, decides).into_result()
    });
    match judged {
        Ok(true) => trace::line_print(NOTHING_LINE),
        Ok(false) => {}
        Err(judged) => failures.lines.extend(judged.lines),
    }
    failures.into_result()
}

/// A `requirements.toml`'s tests with the `budgets.toml` freezing them, and the text of a `passing.txt`.
struct FrozenGate {
    tests: Vec<ListedTest>,
    budgets: toml::Table,
    golden_passing: String,
}

impl FrozenGate {
    /// The gate two files' texts hold, `FROZEN_PATHS`' order.
    fn parse(texts: &[String]) -> Result<Self, Failures> {
        Ok(Self {
            tests: listed_tests_parse(&texts[0])?,
            budgets: toml_parse(BUDGETS_PATH, &texts[1])?,
            golden_passing: texts[2].clone(),
        })
    }
}

/// The frozen gate tests of the working tree against their sources: each listed test has its current hash under its
/// phase, and no hash stands for a test its phase does not list.
fn frozen_check(now: &FrozenGate, mut hash_of: impl FnMut(&ListedTest) -> Result<String, Failures>) -> Failures {
    let mut failures = Failures::default();
    for test in &now.tests {
        let current = match hash_of(test) {
            Ok(current) => current,
            Err(test_failures) => {
                failures.lines.extend(test_failures.lines);
                continue;
            }
        };
        match budgets_gate_hash(&now.budgets, &test.phase, &test.id) {
            None => {
                let message = format!("has no hash under [gate.{}.tests] in {BUDGETS_PATH}", test.phase);
                failures.push("frozen", &test.id, message);
            }
            Some(stored) if stored != current => {
                failures.push("frozen", &test.id, "changed: a gate test changes only with a dated decision");
            }
            Some(_) => {}
        }
    }
    unlisted_hashes_push(now, &mut failures);
    failures
}

/// Fails each hash that stands under a phase whose tests do not hold its test.
fn unlisted_hashes_push(now: &FrozenGate, failures: &mut Failures) {
    let phase_of: BTreeMap<&str, &str> = now.tests.iter().map(|test| (test.id.as_str(), test.phase.as_str())).collect();
    let Some(gates) = now.budgets.get("gate").and_then(toml::Value::as_table) else { return };
    for (phase, gate) in gates {
        let Some(hashes) = gate.get("tests").and_then(toml::Value::as_table) else { continue };
        for id in hashes.keys() {
            if phase_of.get(id.as_str()) != Some(&phase.as_str()) {
                let message = format!(
                    "is hashed under [gate.{phase}.tests], and {REQUIREMENTS_PATH} lists no {phase} test of it"
                );
                failures.push("frozen", id, message);
            }
        }
    }
}

/// A test of `parent` that `now` drops, retags, rehashes or no longer marks passed carries a dated decision naming it,
/// and so does a golden case it no longer lists, or lists with another text.
fn frozen_change_check(parent: &FrozenGate, now: &FrozenGate, decides: impl Fn(&str) -> bool) -> Failures {
    let mut failures = Failures::default();
    let listed: BTreeMap<&str, &ListedTest> = now.tests.iter().map(|test| (test.id.as_str(), test)).collect();
    for before in &parent.tests {
        let after = listed.get(before.id.as_str()).copied();
        if let Some(change) = frozen_test_change(parent, now, before, after)
            && !decides(&before.function)
        {
            failures.push("frozen", &before.id, format!("{change} without a dated Decisions entry naming it"));
        }
    }
    let passing = passes::golden_hashes(&now.golden_passing);
    for (case, hash) in passes::golden_hashes(&parent.golden_passing) {
        let change = match passing.get(case) {
            None => "dropped from",
            Some(hash_now) if *hash_now != hash => "rehashed in",
            Some(_) => continue,
        };
        if !decides(case) {
            let path = passes::GOLDEN_PASSING_PATH;
            failures.push("frozen", case, format!("{change} {path} without a dated Decisions entry naming it"));
        }
    }
    failures
}

/// What happened to a frozen test of `parent` that is `after` in `now`; `None` when it stands as it was.
fn frozen_test_change(
    parent: &FrozenGate,
    now: &FrozenGate,
    before: &ListedTest,
    after: Option<&ListedTest>,
) -> Option<String> {
    let Some(after) = after else { return Some("dropped".to_owned()) };
    if after.phase != before.phase {
        return Some(format!("retagged {} to {}", before.phase, after.phase));
    }
    if after.passed < before.passed {
        return Some("no longer marked as before with what passed".to_owned());
    }
    let hash_before = budgets_gate_hash(&parent.budgets, &before.phase, &before.id)?;
    let hash_after = budgets_gate_hash(&now.budgets, &after.phase, &after.id);
    (hash_after != Some(hash_before)).then(|| "rehashed".to_owned())
}

/// A test file's text and its syntax.
struct TestSource {
    text: String,
    file: syn::File,
}

/// The sources of the listed tests by path, each read and parsed once: the tests are a hundred times the files.
#[derive(Default)]
struct TestSources {
    by_path: BTreeMap<String, TestSource>,
}

impl TestSources {
    fn hash(&mut self, test: &ListedTest) -> Result<String, Failures> {
        if !self.by_path.contains_key(&test.path) {
            let text = file_read(&test.path)?;
            let file = syn::parse_file(&text).map_err(|error| Failures::one("frozen", &test.id, error))?;
            self.by_path.insert(test.path.clone(), TestSource { text, file });
        }
        test_hash(test, &self.by_path[&test.path])
    }
}

fn test_hash(test: &ListedTest, source: &TestSource) -> Result<String, Failures> {
    let function = source.file.items.iter().find_map(|item| match item {
        syn::Item::Fn(function) if function.sig.ident == test.function => Some(function),
        _ => None,
    });
    let Some(function) = function else {
        return Err(Failures::one("frozen", &test.id, "the listed test function does not exist"));
    };
    item_tokens_hash(&source.text, &source.file, function).map_err(|error| Failures::one("frozen", &test.id, error))
}

/// The xxh3-128 of a function item's tokens: its source text re-lexed, so comments and whitespace drop out and doc
/// comments stay as attributes. The spans index the text `syn` parsed, past a byte order mark and a shebang line.
fn item_tokens_hash(text: &str, file: &syn::File, item: &syn::ItemFn) -> Result<String, String> {
    let source = trace::text_parsed(text, file)
        .and_then(|parsed| parsed.get(item.span().byte_range()))
        .ok_or_else(|| "its span does not index the parsed text".to_owned())?;
    let tokens = source.parse::<proc_macro2::TokenStream>().map_err(|error| error.to_string())?;
    Ok(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(tokens.to_string().as_bytes())))
}

fn budgets_gate_hash(budgets: &toml::Table, phase: &str, id: &str) -> Option<String> {
    budgets.get("gate")?.get(phase)?.get("tests")?.get(id)?.as_str().map(str::to_owned)
}

fn hash_write(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut text = if Path::new(BUDGETS_PATH).exists() { file_read(BUDGETS_PATH)? } else { String::new() };
    let mut sources = TestSources::default();
    for test in tests {
        text = budgets_text_hash_set(&text, &test.phase, &test.id, &sources.hash(test)?);
    }
    fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("frozen", BUDGETS_PATH, error))
}

/// Sets `"<id>" = "<hash>"` under `[gate.<phase>.tests]`, a new section at the end when there is none.
fn budgets_text_hash_set(text: &str, phase: &str, id: &str, hash: &str) -> String {
    let header = format!("[gate.{phase}.tests]");
    let key = format!("\"{id}\"");
    let value = format!("\"{hash}\"");
    section_value_set(text, &header, &key, &value).unwrap_or_else(|| {
        let line_end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        let blank = if text.is_empty() || text.ends_with("\n\n") { "" } else { "\n" };
        format!("{text}{line_end}{blank}{header}\n{key} = {value}\n")
    })
}

/// Sets `<key> = <value>` in the section under `header`, a new line at its start when it has none, and leaves every
/// other byte of the text: a line's comment, its spacing, its ending. `None` without the section.
fn section_value_set(text: &str, header: &str, key: &str, value: &str) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let header_index = lines.iter().position(|line| line.trim() == header)?;
    let section_end = section_end(&lines, header_index);
    let holds_key = |line: &String| line.split_once('=').is_some_and(|(name, _)| name.trim() == key);
    match lines[header_index + 1..section_end].iter_mut().find(|line| holds_key(line)) {
        Some(line) => {
            let range = value_range(line);
            line.replace_range(range, value);
        }
        None => lines.insert(header_index + 1, format!("{key} = {value}")),
    }
    Some(lines.join("\n"))
}

/// The index past the last line of the section whose header is at `header_index`.
fn section_end(lines: &[String], header_index: usize) -> usize {
    lines[header_index + 1..]
        .iter()
        .position(|line| table_header_is(line))
        .map_or(lines.len(), |offset| header_index + 1 + offset)
}

/// Where the value of a `<key> = <value>` line stands: to its closing quote, or, without quotes, to the first space or
/// comment.
fn value_range(line: &str) -> Range<usize> {
    let after_equals = line.find('=').map_or(line.len(), |index| index + 1);
    let value = line[after_equals..].trim_start();
    let start = line.len() - value.len();
    let length = match value.strip_prefix('"') {
        Some(quoted) => quoted.find('"').map(|closing| closing + 2),
        None => value.find(|character: char| character.is_whitespace() || character == '#'),
    };
    start..start + length.unwrap_or(value.len())
}

// --------------------------------------------------------------------------------------------------------------- bench

/// The tables of `benches/budgets.toml` whose rows name a bench: the stages and the benches beside them.
const BENCH_TABLES: &[&str] = &["stage", "bench"];
/// The package whose `benches/` hold every bench, the directory of gungraun's summaries.
const BENCH_PACKAGE: &str = "nya-tests";
const RUNNER: &str = "gungraun-runner";
/// A count more than this many percent above its budget fails; one more than this many percent below lowers the
/// budget to the count plus as many percent, COMPILER_SPEC, Benchmarks and budgets.
const BUDGET_MARGIN_PERCENT: u128 = 10;
/// The row key of the wall-time clause: the parse of one corpus at one thread over the same at 8, COMPILER_SPEC,
/// Interned ids and arenas; 0 until the reference machine's first run.
const SPEEDUP_KEY: &str = "speedup_8";

struct BenchOptions {
    check: bool,
    /// `--budgets <path>`: the budgets compared with, which are then never written.
    budgets_path: Option<String>,
}

fn bench_options(arguments: &[String]) -> Result<BenchOptions, Failures> {
    let mut options = BenchOptions { check: false, budgets_path: None };
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--check" => options.check = true,
            "--budgets" => match arguments.next() {
                Some(path) => options.budgets_path = Some(path.clone()),
                None => return Err(Failures::one("xtask", "bench", "--budgets needs a path")),
            },
            _ => arguments_end("bench", std::slice::from_ref(argument))?,
        }
    }
    Ok(options)
}

/// `bench` measures every `[stage]` and `[bench]` row's input and prints `bench <row> instructions <count> wall_ns
/// <ns>`; `--check` fails a count more than 10% over its row's `instructions`, or over its `instructions_per_byte` for
/// each byte the input's bench says it reads, with `ci: FAIL bench <row> <count> over
/// <budget>`, and, against `benches/budgets.toml` itself, writes an unmeasured row's first count and lowers a budget
/// more than 10% above its count to the count plus 10%. Both take a count an earlier run kept when neither the bench's
/// executable nor anything else its count depends on changed, and print how many they took. A row's `speedup_8` is
/// gated by `cargo xtask ci full` on the reference machine alone, and never against `--budgets`, whose callers run
/// beside other tests; elsewhere it prints `ci: skip`. A row whose input reaches `harness::not_supported` prints
/// `ci: open bench` until that phase has passed, as a listed gate test does, but fails once it has a budget.
fn bench_run(arguments: &[String]) -> Result<(), Failures> {
    let options = bench_options(arguments)?;
    let budgets_path = options.budgets_path.as_deref().unwrap_or(BUDGETS_PATH);
    let budgets_text = file_read(budgets_path)?;
    let budgets = toml_parse(budgets_path, &budgets_text)?;
    let current_index = phase_index(&todo_phase_read()?);
    let runner = runner_build()?;
    benches_build(&budgets);

    let mut run = BenchRun {
        check: options.check,
        budgets_are_the_projects: options.budgets_path.is_none(),
        current_index,
        platform: Platform::real(),
        report: String::new(),
        budgets_next: Vec::new(),
        failures: Failures::default(),
    };
    let rows = run.rows_time(&budgets);
    let counts = run.rows_count(&rows, &runner);
    for row in &rows {
        if let Some(counted) = counts.by_id.get(&bench_id(&row.bench)) {
            run.row_judge(row, counted);
        }
    }

    stdout_write("bench", &run.report)?;
    if !run.budgets_next.is_empty() {
        let text = run.budgets_next.iter().fold(budgets_text, |text, write| budgets_text_set(&text, write));
        fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("bench", BUDGETS_PATH, error))?;
    }
    run.failures.into_result()
}

/// Builds `gungraun-runner` at the version `Cargo.lock` pins into the target directory and returns its absolute path.
fn runner_build() -> Result<PathBuf, Failures> {
    cargo_stdout(&["build", "--locked", "--package", RUNNER, "--bin", RUNNER])
        .map_err(|reason| Failures::one("bench", RUNNER, reason))?;
    std::path::absolute(target_directory().join("debug").join(RUNNER))
        .map_err(|error| Failures::one("bench", RUNNER, error))
}

/// A row's `bench`, `<file>::<input>`: `benches/<file>.rs` times the input under `-wall`, and `benches/<file>_ir.rs`
/// counts it as the bench id `<input>` of its library benchmark `input` in the group `<file>`.
struct RowBench {
    file: String,
    input: String,
}

impl RowBench {
    fn parse(bench: &str) -> Option<Self> {
        let (file, input) = bench.split_once("::")?;
        let valid = |name: &str| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        (valid(file) && valid(input)).then(|| Self { file: file.to_owned(), input: input.to_owned() })
    }

    fn wall_path(&self) -> String {
        format!("benches/{}.rs", self.file)
    }

    fn gate_bench(&self) -> String {
        format!("{}_ir", self.file)
    }

    fn gate_path(&self) -> String {
        format!("benches/{}.rs", self.gate_bench())
    }
}

/// Builds the wall and gate benches of every row in one cargo call, so that their links run side by side. What fails
/// here fails again, by name, in the call that needs it.
fn benches_build(budgets: &toml::Table) {
    let rows = BENCH_TABLES.iter().filter_map(|table| budgets.get(*table)?.as_table()).flatten();
    let benches = rows.filter_map(|(_, entry)| RowBench::parse(entry.get("bench")?.as_str()?));
    let names: BTreeSet<String> = benches.flat_map(|bench| [bench.gate_bench(), bench.file]).collect();
    let selected = names.iter().flat_map(|name| ["--bench", name.as_str()]);
    let _ = cargo_stdout(&["bench", "--locked", "--no-run"].into_iter().chain(selected).collect::<Vec<_>>());
}

/// Runs cargo to its end and returns its stdout, or a one-line reason naming the command and its first error.
fn cargo_stdout(arguments: &[&str]) -> Result<String, String> {
    let run = cargo_run(arguments)?;
    run.failure.map_or(Ok(run.stdout), Err)
}

/// What a cargo that started wrote to standard output, and why it failed.
struct CargoRun {
    stdout: String,
    failure: Option<String>,
}

fn cargo_run(arguments: &[&str]) -> Result<CargoRun, String> {
    let command = format!("cargo {}", arguments.join(" "));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output =
        Command::new(cargo).args(arguments).output().map_err(|error| format!("{command} does not start: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        return Ok(CargoRun { stdout, failure: None });
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let error = lines.iter().find(|line| line.contains("panicked at") || line.starts_with("error"));
    let reason = error.or(lines.last()).copied().unwrap_or("no output");
    Ok(CargoRun { stdout, failure: Some(format!("{command} failed: {reason}")) })
}

fn target_directory() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from)
}

/// A row of `benches/budgets.toml` whose input ran natively.
struct TimedRow<'a> {
    table: &'a str,
    name: &'a str,
    entry: &'a toml::Value,
    bench: RowBench,
    run: TimedRun,
}

/// A run of `cargo xtask bench`: how it judges, and what it has found.
struct BenchRun<'a> {
    check: bool,
    /// Whether the budgets are `benches/budgets.toml` itself, which `--check` writes back, and not `--budgets`'.
    budgets_are_the_projects: bool,
    current_index: Option<usize>,
    platform: Platform,
    report: String,
    budgets_next: Vec<BudgetWrite<'a>>,
    failures: Failures,
}

impl<'a> BenchRun<'a> {
    /// Times every row, each bench file run once, and gives those that ran.
    fn rows_time(&mut self, budgets: &'a toml::Table) -> Vec<TimedRow<'a>> {
        let mut runs_by_file = BTreeMap::new();
        let mut timed = Vec::new();
        for table in BENCH_TABLES {
            for (name, entry) in budgets.get(*table).and_then(toml::Value::as_table).into_iter().flatten() {
                let Some(bench) = entry.get("bench").and_then(toml::Value::as_str).and_then(RowBench::parse) else {
                    self.failures.push("bench", name, "names no <file>::<input> bench");
                    continue;
                };
                let runs = runs_by_file.entry(bench.file.clone()).or_insert_with(|| wall_runs(&bench.file));
                if let Some(run) = self.row_run(name, entry, &bench, runs) {
                    timed.push(TimedRow { table, name, entry, bench, run });
                }
            }
        }
        timed
    }

    /// The row's run among what its bench file printed; `None` for an input that did not run, which is open or a
    /// failure.
    fn row_run(
        &mut self,
        row: &str,
        entry: &toml::Value,
        bench: &RowBench,
        runs: &Result<BTreeMap<String, WallRun>, String>,
    ) -> Option<TimedRun> {
        let runs = match runs {
            Ok(runs) => runs,
            Err(reason) => {
                self.failures.push("bench", bench.wall_path(), format!("{row}: {reason}"));
                return None;
            }
        };
        match runs.get(&bench.input) {
            Some(WallRun::Timed(run)) => return Some(*run),
            Some(WallRun::NotSupported(phase)) => self.row_not_supported(row, entry, phase),
            None => {
                let message = format!("its input {} is not timed by {}", bench.input, bench.wall_path());
                self.failures.push("bench", row, message);
            }
        }
        None
    }

    /// A row whose input reaches a form of `phase`: open while that phase has not passed and the row has never been
    /// counted. One with a budget was counted before, so without a count its gate is gone.
    fn row_not_supported(&mut self, row: &str, entry: &toml::Value, phase: &str) {
        if budget_is_set(entry) {
            return self.failures.push("bench", row, format!("gave no count, not supported yet: {phase}"));
        }
        let is_open =
            phase_index(phase).is_some_and(|index| self.current_index.is_some_and(|current| index >= current));
        if is_open {
            self.report.push_str(&format!("ci: open bench {row} not supported yet: {phase}\n"));
        } else {
            self.failures.push("bench", row, format!("not supported yet: {phase}, a phase that has passed"));
        }
    }

    fn rows_count(&mut self, rows: &[TimedRow], runner: &Path) -> Counts {
        let benches: Vec<&RowBench> = rows.iter().map(|row| &row.bench).collect();
        let counts = counts_measure(&benches, runner).unwrap_or_else(|reason| {
            self.failures.push("bench", "gungraun", reason);
            Counts::default()
        });
        self.report.push_str(&format!(
            "ci: bench {} of {} counts reused, their benches unchanged\n",
            counts.reused,
            counts.by_id.len()
        ));
        counts
    }

    /// Reports the row's count and, under `--check`, holds it and its speedup to their budgets.
    fn row_judge(&mut self, row: &TimedRow<'a>, counted: &Result<u64, String>) {
        let name = row.name;
        let count = match counted {
            Ok(count) => *count,
            Err(reason) => {
                return self.failures.push("bench", row.bench.gate_path(), format!("{name}: {reason}"));
            }
        };
        self.report.push_str(&format!("bench {name} instructions {count} wall_ns {}\n", row.run.nanoseconds));
        if !self.check {
            return;
        }
        if let Some(speedup) = row.entry.get(SPEEDUP_KEY) {
            self.row_speedup_judge(row, speedup);
        }
        let Some(budget) = row_budget(name, row.entry, &mut self.failures) else { return };
        let next = match budget.key {
            INSTRUCTIONS_PER_BYTE_KEY => rate_next(name, count, row.run.bytes, budget.value, &mut self.failures),
            _ => budget_next(name, count, budget.value, &mut self.failures),
        };
        let Some(next) = next else { return };
        if self.budgets_are_the_projects {
            self.report.push_str(&format!("ci: bench {name} budget {} set to {next}\n", budget.value));
            let value = next.to_string();
            self.budgets_next.push(BudgetWrite { table: row.table, row: name, key: budget.key, value });
        }
    }

    fn row_speedup_judge(&mut self, row: &TimedRow<'a>, budget: &toml::Value) {
        let name = row.name;
        let clause = format!("bench {name} {SPEEDUP_KEY}");
        let runs = if self.budgets_are_the_projects {
            wall_time_clause_runs(&clause, &self.platform)
        } else {
            self.report.push_str(&format!("ci: skip {clause} against --budgets\n"));
            false
        };
        let measure = || {
            let stdout = cargo_stdout(&["bench", "--locked", "--bench", &row.bench.file, "--", "-speedup"])?;
            speedup_parse(&stdout, &row.bench)
        };
        let next = speedup_check(name, budget, runs, measure, &mut self.report, &mut self.failures);
        if let Some(next) = next {
            let value = format!("{next:.2}");
            self.budgets_next.push(BudgetWrite { table: row.table, row: name, key: SPEEDUP_KEY, value });
        }
    }
}

/// What `-wall` of a row's `benches/<file>.rs` printed for one input.
enum WallRun {
    Timed(TimedRun),
    /// The input reached `harness::not_supported` of this phase.
    NotSupported(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct TimedRun {
    /// The fastest run's.
    nanoseconds: u64,
    /// The bytes the input reads, printed for a row that holds `instructions_per_byte`.
    bytes: Option<u64>,
}

/// Runs every input of `benches/<file>.rs` natively once to warm up and a few times timed, through `-wall`: what it
/// printed for each input, by name.
fn wall_runs(file: &str) -> Result<BTreeMap<String, WallRun>, String> {
    let stdout = cargo_stdout(&["bench", "--locked", "--bench", file, "--", "-wall"])?;
    let mut runs = BTreeMap::new();
    for line in stdout.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["wall", input, nanoseconds, bytes @ ..] if bytes.len() <= 1 => {
                let number = |text: &str| text.parse().map_err(|_| format!("benches/{file}.rs prints {line:?}"));
                let run = TimedRun {
                    nanoseconds: number(nanoseconds)?,
                    bytes: bytes.first().map(|bytes| number(bytes)).transpose()?,
                };
                runs.entry((*input).to_owned()).or_insert(WallRun::Timed(run));
            }
            ["open", input, phase] => {
                runs.entry((*input).to_owned()).or_insert(WallRun::NotSupported((*phase).to_owned()));
            }
            _ => {}
        }
    }
    Ok(runs)
}

const INSTRUCTIONS_KEY: &str = "instructions";
/// The key of a row whose input grows with `std/`: its budget is this many instructions for each byte the input reads,
/// COMPILER_SPEC, Benchmarks and budgets.
const INSTRUCTIONS_PER_BYTE_KEY: &str = "instructions_per_byte";

/// A row's bound on its count: `INSTRUCTIONS_KEY` for a total, `INSTRUCTIONS_PER_BYTE_KEY` for a rate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RowBudget {
    key: &'static str,
    value: i64,
}

/// Whether the row has a budget to hold a count to: 0 stands for none until its first count.
fn budget_is_set(entry: &toml::Value) -> bool {
    let is_set = |key: &&str| entry.get(*key).and_then(toml::Value::as_integer).is_some_and(|budget| budget != 0);
    [INSTRUCTIONS_KEY, INSTRUCTIONS_PER_BYTE_KEY].iter().any(is_set)
}

/// A row's one budget; a row without one as an integer is never gated, so it fails, and so does one with both.
fn row_budget(row: &str, entry: &toml::Value, failures: &mut Failures) -> Option<RowBudget> {
    let budget_of = |key: &'static str| {
        let value = entry.get(key)?.as_integer()?;
        Some(RowBudget { key, value })
    };
    let total = budget_of(INSTRUCTIONS_KEY);
    let rate = budget_of(INSTRUCTIONS_PER_BYTE_KEY);
    if total.is_some() && rate.is_some() {
        failures.push("bench", row, "has two instructions budgets, a total and one per byte");
        return None;
    }
    let budget = total.or(rate);
    if budget.is_none() {
        failures.push("bench", row, "has no instructions budget");
    }
    budget
}

/// `budget_next` for a budget of `rate` instructions per byte over the `bytes` the input read: the rate a count leaves,
/// rounded up. An input that says nothing of its bytes, or read none, has no budget to stand under, so it fails.
fn rate_next(row: &str, count: u64, bytes: Option<u64>, rate: i64, failures: &mut Failures) -> Option<u64> {
    let Some(bytes) = bytes.filter(|&bytes| bytes > 0) else {
        failures.push("bench", row, "has a budget per byte and a bench that prints no bytes read");
        return None;
    };
    let Some(budget) = i64::try_from(bytes).ok().and_then(|bytes| bytes.checked_mul(rate)) else {
        failures.push("bench", row, format!("has the budget {rate} per byte, past any count over {bytes} bytes"));
        return None;
    };
    let next = budget_next(row, count, budget, failures)?;
    Some(next.div_ceil(bytes))
}

/// The budget a count leaves: `None` when it stands, `Some` for the first count of an unmeasured row or the ratchet's
/// lower one; a count more than the margin above its budget is a failure, and so is a count of 0, which measured nothing
/// and as a budget would lift the row's gate.
fn budget_next(row: &str, count: u64, budget: i64, failures: &mut Failures) -> Option<u64> {
    let Ok(budget) = u64::try_from(budget) else {
        failures.push("bench", row, format!("has the negative budget {budget}"));
        return None;
    };
    if count == 0 {
        failures.push("bench", row, "counted 0 instructions");
        return None;
    }
    if budget == 0 {
        return Some(count);
    }
    // In hundredths, wide enough that no count overflows.
    let count_scaled = u128::from(count) * 100;
    let highest_scaled = u128::from(budget) * (100 + BUDGET_MARGIN_PERCENT);
    let lowest_scaled = u128::from(budget) * (100 - BUDGET_MARGIN_PERCENT);
    if count_scaled > highest_scaled {
        failures.push("bench", row, format!("{count} over {budget}"));
        return None;
    }
    if count_scaled >= lowest_scaled {
        return None;
    }
    u64::try_from(u128::from(count) * (100 + BUDGET_MARGIN_PERCENT) / 100).ok()
}

/// A row's `speedup_8` under `--check`: gated where `runs` says the wall-time clauses run, writing its line to `report`
/// and returning the floor to write back.
fn speedup_check(
    row: &str,
    budget: &toml::Value,
    runs: bool,
    measure: impl FnOnce() -> Result<f64, String>,
    report: &mut String,
    failures: &mut Failures,
) -> Option<f64> {
    let floor = budget.as_float().or_else(|| budget.as_integer().map(|floor| floor as f64));
    let Some(floor) = floor.filter(|floor| *floor >= 0.0) else {
        failures.push("bench", row, format!("has the {SPEEDUP_KEY} {budget}, no ratio"));
        return None;
    };
    if !runs {
        return None;
    }
    let ratio = match measure() {
        Ok(ratio) => ratio,
        Err(reason) => {
            failures.push("bench", row, reason);
            return None;
        }
    };
    report.push_str(&format!("bench {row} {SPEEDUP_KEY} {ratio:.2}\n"));
    let next = speedup_next(row, ratio, floor, failures)?;
    report.push_str(&format!("ci: bench {row} {SPEEDUP_KEY} {floor} set to {next:.2}\n"));
    Some(next)
}

/// The ratio of a row's input, from the line `speedup <input> <ns at 1> <ns at 8>` `benches/<file>.rs -speedup` prints.
fn speedup_parse(stdout: &str, bench: &RowBench) -> Result<f64, String> {
    let ratio = stdout.lines().find_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["speedup", input, one, eight] if *input == bench.input => Some(speedup_ratio(one, eight)),
            _ => None,
        }
    });
    ratio.flatten().ok_or_else(|| format!("{} -speedup times no {}", bench.wall_path(), bench.input))
}

/// The nanoseconds at one thread over those at eight, `None` when either is no positive number.
fn speedup_ratio(one: &str, eight: &str) -> Option<f64> {
    let nanoseconds = |text: &str| text.parse::<u64>().ok().filter(|nanoseconds| *nanoseconds > 0);
    Some(nanoseconds(one)? as f64 / nanoseconds(eight)? as f64)
}

/// The floor a measured ratio leaves: `None` when it stands, `Some` for the first run's ratio less the margin, and for
/// a later one's when that is higher; a ratio under the floor is a failure, the margin being in the floor already.
fn speedup_next(row: &str, ratio: f64, floor: f64, failures: &mut Failures) -> Option<f64> {
    if ratio < floor {
        failures.push("bench", row, format!("{SPEEDUP_KEY} {ratio:.2} under {floor}"));
        return None;
    }
    // Two decimals, rounded down, as the file holds them.
    let next = (ratio * (100 - BUDGET_MARGIN_PERCENT) as f64).floor() / 100.0;
    (next > floor).then_some(next)
}

/// A budget `bench --check` writes back: `<key> = <value>` in `[<table>.<row>]`.
struct BudgetWrite<'a> {
    table: &'a str,
    row: &'a str,
    key: &'static str,
    value: String,
}

/// Applies `write`; a text without its row stays as it is.
fn budgets_text_set(text: &str, write: &BudgetWrite) -> String {
    section_value_set(text, &format!("[{}.{}]", write.table, write.row), write.key, &write.value)
        .unwrap_or_else(|| text.to_owned())
}

// ----------------------------------------------------------------------------------------------------------- structure

/// The files that may lift the disallowed lists, each by one file-level `#![allow]`, beside every `build.rs`: the
/// harness's two and the gate benches, whose `main!` gungraun expands, COMPILER_SPEC, Deterministic simulation with
/// seeds and faults.
const DISALLOWED_EXEMPT: &[&str] = &[
    "crates/harness/src/sim.rs",
    "crates/harness/src/jobs.rs",
    "benches/compile_frontend_ir.rs",
    "benches/hot_reload_ir.rs",
];

const DISALLOWED_LINT_PREFIX: &str = "disallowed_";
const SKIPPED_DIRECTORIES: &[&str] = &["target", "out"];
const DEPENDENCY_TABLES: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];

/// `structure` fails a source of `crates/` without its `tests/<crate>/<part>.rs`, an `allow` of a disallowed list
/// outside the exempt files, a source or `Cargo.toml` naming an LLVM crate outside `crates/nya_native`, and a
/// dependency of any `Cargo.toml` without an exact `=` version.
fn structure_run(arguments: &[String]) -> Result<(), Failures> {
    arguments_end("structure", arguments)?;
    let mut files = Vec::new();
    files_collect(Path::new("."), &mut files).map_err(|error| Failures::one("structure", ".", error))?;
    let mut failures = layout::layout_check(Path::new("."))?;
    let mut paths = Vec::new();
    for file in &files {
        paths.push(file.strip_prefix(".").unwrap_or(file).to_string_lossy().replace('\\', "/"));
    }
    if paths.iter().any(|path| path == BUDGETS_PATH) {
        mutant_files_check(&toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)?, &paths, &mut failures);
    }
    for path in paths {
        if path.ends_with(".rs") {
            test_mirror_check(&path, &mut failures);
            disallowed_allow_check(&path, &mut failures);
            llvm_names_check(&path, &mut failures);
        } else if path == "Cargo.toml" || path.ends_with("/Cargo.toml") {
            manifest_check(&path, &mut failures);
        }
    }
    failures.into_result()
}

/// Each pattern under `files` in a `[mutants.<crate>]` row matches a file, or the mutation step passes over sources that
/// moved without a word.
fn mutant_files_check(budgets: &toml::Table, paths: &[String], failures: &mut Failures) {
    let Some(rows) = budgets.get("mutants").and_then(toml::Value::as_table) else { return };
    for (name, row) in rows {
        let patterns = row.get("files").and_then(toml::Value::as_array).map(Vec::as_slice).unwrap_or_default();
        if patterns.is_empty() {
            failures.push("structure", BUDGETS_PATH, format!("[mutants.{name}] names no files"));
        }
        for pattern in patterns.iter().filter_map(toml::Value::as_str) {
            if !paths.iter().any(|path| lines::glob_matches(pattern, path)) {
                failures.push("structure", pattern, format!("in [mutants.{name}] of {BUDGETS_PATH} matches no file"));
            }
        }
    }
}

/// Every file under `directory` but hidden ones and build output, in path order.
fn files_collect(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') || SKIPPED_DIRECTORIES.contains(&name.as_str()) {
            continue;
        }
        if path.is_dir() {
            files_collect(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// A crate whose tests live in another crate's directory, since only that crate calls it, PROJECT_SPEC, File system
/// structure.
struct TestDirectoryOwner {
    crate_name: &'static str,
    owner: &'static str,
}

const TEST_DIRECTORY_OWNERS: &[TestDirectoryOwner] =
    &[TestDirectoryOwner { crate_name: "nya_native", owner: "backend" }];

fn test_mirror_check(path: &str, failures: &mut Failures) {
    if let Some(mirror) = test_mirror(path)
        && !Path::new(&mirror).exists()
    {
        failures.push("structure", path, format!("has no {mirror}"));
    }
}

/// The test file a source of `crates/<crate>/src/` needs, `tests/<crate>/<part>.rs`; none for a crate root or a file
/// under `bin/`.
fn test_mirror(path: &str) -> Option<String> {
    let (crate_name, part) = path.strip_prefix("crates/")?.split_once("/src/")?;
    if matches!(part, "lib.rs" | "main.rs") || part.starts_with("bin/") {
        return None;
    }
    let moved = TEST_DIRECTORY_OWNERS.iter().find(|moved| moved.crate_name == crate_name);
    let directory = moved.map_or(crate_name, |moved| moved.owner);
    Some(format!("tests/{directory}/{part}"))
}

fn disallowed_allow_check(path: &str, failures: &mut Failures) {
    if disallowed_exempt(path) {
        return;
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return failures.push("structure", path, error),
    };
    let lines = match disallowed_allow_lines(&text) {
        Ok(lines) => lines,
        Err(reason) => return failures.push("structure", path, reason),
    };
    for line in lines {
        failures.push(
            "structure",
            format!("{path}:{line}"),
            "lifts a disallowed list outside the exempt files of COMPILER_SPEC, Deterministic simulation",
        );
    }
}

fn disallowed_exempt(path: &str) -> bool {
    DISALLOWED_EXEMPT.contains(&path) || path.ends_with("/build.rs") || path == "build.rs"
}

fn disallowed_allow_lines(text: &str) -> Result<Vec<usize>, String> {
    let file = syn::parse_file(text).map_err(|error| format!("does not parse: {error}"))?;
    let mut allows = DisallowedAllows::default();
    allows.visit_file(&file);
    Ok(allows.lines)
}

/// The lines of the `allow` and `expect` attributes naming a disallowed list.
#[derive(Default)]
struct DisallowedAllows {
    lines: Vec<usize>,
}

impl Visit<'_> for DisallowedAllows {
    fn visit_attribute(&mut self, attribute: &syn::Attribute) {
        if let syn::Meta::List(list) = &attribute.meta {
            let lifts = list.path.is_ident("allow") || list.path.is_ident("expect");
            if lifts && list.tokens.to_string().contains(DISALLOWED_LINT_PREFIX) {
                self.lines.push(attribute.span().start().line);
            }
        }
        syn::visit::visit_attribute(self, attribute);
    }
}

/// The one crate that may name LLVM's crates, so an LLVM upgrade edits it alone, COMPILER_SPEC, Source layout.
const LLVM_CRATE_DIRECTORY: &str = "crates/nya_native/";
const LLVM_CRATES: &[&str] = &["inkwell", "llvm_sys"];

fn llvm_crate(name: &str) -> bool {
    LLVM_CRATES.contains(&name.replace('-', "_").as_str())
}

fn llvm_names_check(path: &str, failures: &mut Failures) {
    if path.starts_with(LLVM_CRATE_DIRECTORY) {
        return;
    }
    let tokens = fs::read_to_string(path)
        .map_err(|error| error.to_string())
        .and_then(|text| text.parse::<TokenStream>().map_err(|error| format!("does not lex: {error}")));
    let mut lines = Vec::new();
    match tokens {
        Ok(tokens) => llvm_lines_collect(tokens, &mut lines),
        Err(reason) => return failures.push("structure", path, reason),
    }
    lines.dedup();
    for line in lines {
        failures.push("structure", format!("{path}:{line}"), "names an LLVM crate outside crates/nya_native");
    }
}

/// The lines of `tokens` naming an LLVM crate, macro bodies included, comments and string literals not.
fn llvm_lines_collect(tokens: TokenStream, lines: &mut Vec<usize>) {
    for token in tokens {
        match token {
            TokenTree::Ident(name) if llvm_crate(&name.to_string()) => lines.push(name.span().start().line),
            TokenTree::Group(group) => llvm_lines_collect(group.stream(), lines),
            _ => {}
        }
    }
}

fn manifest_check(path: &str, failures: &mut Failures) {
    let manifest = match file_read(path).and_then(|text| toml_parse(path, &text)) {
        Ok(manifest) => manifest,
        Err(manifest_failures) => return failures.lines.extend(manifest_failures.lines),
    };
    manifest_dependencies_check(path, &manifest, failures);
}

fn manifest_dependencies_check(path: &str, manifest: &toml::Table, failures: &mut Failures) {
    let workspace = manifest.get("workspace").and_then(toml::Value::as_table);
    // The tables that may hold dependencies: the manifest's own, the workspace's and each platform's.
    let mut owners = vec![manifest];
    owners.extend(workspace);
    if let Some(platforms) = manifest.get("target").and_then(toml::Value::as_table) {
        owners.extend(platforms.values().filter_map(toml::Value::as_table));
    }
    for owner in owners {
        let is_workspace = workspace.is_some_and(|workspace| std::ptr::eq(owner, workspace));
        for key in DEPENDENCY_TABLES {
            let Some(dependencies) = owner.get(*key).and_then(toml::Value::as_table) else { continue };
            dependency_table_check(path, dependencies, failures);
            if path.starts_with(LLVM_CRATE_DIRECTORY) {
                continue;
            }
            for name in llvm_dependencies(dependencies) {
                // The workspace's table only pins a version, but a name it gives an LLVM crate would hide that crate
                // from the check of each `workspace = true` entry and source.
                if !is_workspace || !llvm_crate(name) {
                    failures.push("structure", path, format!("depends on {name}, an LLVM crate of crates/nya_native"));
                }
            }
        }
    }
}

/// The dependencies of `table` on an LLVM crate, by its name or under another through `package`.
fn llvm_dependencies(table: &toml::Table) -> impl Iterator<Item = &str> {
    table
        .iter()
        .filter(|(name, dependency)| {
            llvm_crate(name) || dependency.get("package").and_then(toml::Value::as_str).is_some_and(llvm_crate)
        })
        .map(|(name, _)| name.as_str())
}

fn dependency_table_check(path: &str, table: &toml::Table, failures: &mut Failures) {
    for (name, dependency) in table {
        if !dependency_is_pinned(dependency) {
            failures.push("structure", path, format!("pins {name} without an exact =<major>.<minor>.<patch> version"));
        }
    }
}

/// Whether a dependency names an exact version, or leaves it to the workspace or to a path.
fn dependency_is_pinned(dependency: &toml::Value) -> bool {
    match dependency {
        toml::Value::String(version) => version_is_exact(version),
        toml::Value::Table(fields) => match fields.get("version").and_then(toml::Value::as_str) {
            Some(version) => version_is_exact(version),
            None => {
                let is_inherited = fields.get("workspace").and_then(toml::Value::as_bool) == Some(true);
                is_inherited || fields.contains_key("path")
            }
        },
        _ => false,
    }
}

/// `=<major>.<minor>.<patch>`, a pre-release or build suffix allowed.
fn version_is_exact(version: &str) -> bool {
    let Some(version) = version.strip_prefix('=') else { return false };
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use harness::sim::{Faults, Seed, SimulatedConsole, SimulatedEnvironment};

    use super::*;

    #[test]
    fn item_tokens_hash_is_the_same_behind_a_byte_order_mark_or_shebang() {
        let body = "#[test]\nfn a() { assert_eq!(\"\u{e9}\u{e9}\", \"\u{e9}\u{e9}\"); }\n";
        let hash = |text: String| {
            let file = syn::parse_file(&text).expect("the test source parses");
            let syn::Item::Fn(function) = &file.items[0] else { panic!("the first item is the function") };
            item_tokens_hash(&text, &file, function)
        };
        let plain = hash(body.to_owned());
        assert!(plain.is_ok());
        assert_eq!(hash(format!("\u{feff}{body}")), plain);
        assert_eq!(hash(format!("#!/usr/bin/env run\n{body}")), plain);
        assert_eq!(hash(format!("\u{feff}#!/usr/bin/env run\n{body}")), plain);
    }

    fn gate(rows: &[(&str, &str, &str)]) -> FrozenGate {
        let listed: String = rows
            .iter()
            .enumerate()
            .map(|(index, (id, phase, _))| {
                format!("[R-{index:03}]\ntests = [{{ test = \"{id}\", phase = \"{phase}\" }}]\n")
            })
            .collect();
        let Ok(tests) = listed_tests_parse(&listed) else { panic!("the rows parse") };
        let text =
            rows.iter().fold(String::new(), |text, (id, phase, hash)| budgets_text_hash_set(&text, phase, id, hash));
        FrozenGate { tests, budgets: text.parse().expect("the hashes parse"), golden_passing: String::new() }
    }

    /// The failures of `now`, its sources hashing as its budgets say, against `parent`, without their common prefix.
    fn frozen_lines(now: &FrozenGate, parent: &FrozenGate, decided: &str) -> Vec<String> {
        let hash_of = |test: &ListedTest| {
            budgets_gate_hash(&now.budgets, &test.phase, &test.id)
                .ok_or_else(|| Failures::one("frozen", &test.id, "is not hashed"))
        };
        let mut failures = frozen_check(now, hash_of);
        failures.lines.extend(frozen_change_check(parent, now, |function| function == decided).lines);
        failures.lines.iter().map(|line| line.trim_start_matches("ci: FAIL frozen ").to_owned()).collect()
    }

    #[test]
    fn frozen_check_needs_a_decision_for_a_rehash_a_retag_and_a_drop() {
        let parent = gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2")]);
        assert!(frozen_lines(&parent, &parent, "").is_empty());
        let without = "without a dated Decisions entry naming it";
        for (now, change) in [
            (gate(&[("tests/a.rs::one", "P0", "9"), ("tests/a.rs::two", "P0", "2")]), "rehashed"),
            (gate(&[("tests/a.rs::one", "P1a", "9"), ("tests/a.rs::two", "P0", "2")]), "retagged P0 to P1a"),
            (gate(&[("tests/a.rs::two", "P0", "2")]), "dropped"),
        ] {
            assert_eq!(frozen_lines(&now, &parent, ""), [format!("tests/a.rs::one {change} {without}")]);
            assert!(frozen_lines(&now, &parent, "one").is_empty(), "{change} with its decision");
            assert_eq!(frozen_lines(&now, &parent, "two").len(), 1, "{change} with another test's decision");
        }
        let grown =
            gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2"), ("tests/b.rs::x", "P2", "3")]);
        assert!(frozen_lines(&grown, &parent, "").is_empty(), "a later phase adds tests freely");
    }

    /// Marks come from runs, so two branches hold different ones: more of them than the parent's are no change, one less
    /// is.
    #[test]
    fn frozen_check_needs_a_decision_for_a_lost_mark_of_a_pass() {
        let marked = |names: &[&str]| {
            let mut gate = gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P2", "2")]);
            for test in gate.tests.iter_mut().filter(|test| names.contains(&test.function.as_str())) {
                test.passed = PassMark::Whole;
            }
            gate
        };
        let lost =
            "tests/a.rs::one no longer marked as before with what passed without a dated Decisions entry naming it";
        for kept in [&["one"][..], &["one", "two"]] {
            assert!(frozen_lines(&marked(kept), &marked(&["one"]), "").is_empty(), "{kept:?}");
        }
        assert_eq!(frozen_lines(&marked(&["two"]), &marked(&["one"]), ""), [lost]);
        assert!(frozen_lines(&marked(&["two"]), &marked(&["one"]), "one").is_empty());
        let mut partly = marked(&["one"]);
        partly.tests[0].passed = PassMark::AllButWallTime;
        assert_eq!(frozen_lines(&partly, &marked(&["one"]), ""), [lost]);
        assert!(frozen_lines(&marked(&["one"]), &partly, "").is_empty());
        let renamed = gate(&[("tests/a.rs::uno", "P0", "1"), ("tests/a.rs::two", "P2", "2")]);
        let dropped = "tests/a.rs::one dropped without a dated Decisions entry naming it";
        assert_eq!(frozen_lines(&renamed, &marked(&["one"]), ""), [dropped]);
    }

    #[test]
    fn frozen_check_needs_a_decision_for_a_golden_case_dropped_or_changed() {
        let listing = |text: &str| FrozenGate { golden_passing: text.to_owned(), ..gate(&[]) };
        let parent = listing("# Cases.\ns01_one aa\ns02_two bb\n");
        assert!(frozen_lines(&listing("s01_one aa\ns02_two bb\ns03_three cc\n"), &parent, "").is_empty());
        let dropped = "s02_two dropped from tests/golden/passing.txt without a dated Decisions entry naming it";
        assert_eq!(frozen_lines(&listing("s01_one aa\n"), &parent, ""), [dropped]);
        assert!(frozen_lines(&listing("s01_one aa\n"), &parent, "s02_two").is_empty());
        let changed = listing("s01_one aa\ns02_two dd\n");
        assert_eq!(frozen_lines(&changed, &parent, ""), [dropped.replace("dropped from", "rehashed in")]);
        assert!(frozen_lines(&changed, &parent, "s02_two").is_empty());
    }

    #[test]
    fn frozen_check_fails_a_hash_its_phase_does_not_list() {
        let mut now = gate(&[("tests/a.rs::one", "P0", "1"), ("tests/a.rs::two", "P0", "2")]);
        let parent = gate(&[("tests/a.rs::one", "P0", "1")]);
        now.tests.retain(|test| test.function != "two");
        assert_eq!(
            frozen_lines(&now, &parent, ""),
            ["tests/a.rs::two is hashed under [gate.P0.tests], and tests/requirements.toml lists no P0 test of it"]
        );
    }

    #[test]
    fn listed_tests_parse_fails_a_test_of_two_phases() {
        let entry = |phase: &str| format!("tests = [{{ test = \"tests/a.rs::one\", phase = \"{phase}\" }}]\n");
        let text = format!("[R-001]\n{}[R-002]\n{}", entry("P0"), entry("P2"));
        let failures = listed_tests_parse(&text).err().expect("two phases are one too many");
        assert_eq!(failures.lines, ["ci: FAIL requirements tests/a.rs::one is tagged P0 and P2"]);
        assert_eq!(listed_tests_parse(&text.replace("P2", "P0")).ok().map(|tests| tests.len()), Some(1));
    }

    #[test]
    fn listed_tests_parse_reads_one_slow_mark_alike_in_every_entry_of_a_test() {
        let entry = |mark: &str| format!("tests = [{{ test = \"tests/a.rs::one\", phase = \"P3\"{mark} }}]\n");
        let parse = |first: &str, second: &str| {
            let text = format!("[R-001]\n{}[R-002]\n{}", entry(first), entry(second));
            let tests = listed_tests_parse(&text).map_err(|failures| failures.lines)?;
            Ok(tests.iter().map(|test| test.slow_mark).collect::<Vec<_>>())
        };
        let failed = |message: &str| Err(vec![format!("ci: FAIL requirements tests/a.rs::one {message}")]);
        let open = ", slow_while_open = true";
        let passing = ", slow_passing = true";
        assert_eq!(parse("", ""), Ok(vec![None]));
        assert_eq!(parse(open, open), Ok(vec![Some(SlowMark::WhileOpen)]));
        assert_eq!(parse(passing, passing), Ok(vec![Some(SlowMark::Passing)]));
        assert_eq!(parse("", open), failed("is not marked slow alike in all of its entries"));
        assert_eq!(parse(passing, open), failed("is not marked slow alike in all of its entries"));
        assert_eq!(parse("", ", slow_while_open = false"), failed("has a slow_while_open that is not true"));
        assert_eq!(parse("", &format!("{open}{passing}")), failed("is marked slow_while_open and slow_passing"));
    }

    #[test]
    fn listed_tests_parse_takes_a_pass_marked_in_any_entry_of_a_test() {
        let entry = |mark: &str| format!("tests = [{{ test = \"tests/a.rs::one\", phase = \"P3\"{mark} }}]\n");
        let parse = |first: &str, second: &str| {
            let text = format!("[R-001]\n{}[R-002]\n{}", entry(first), entry(second));
            let tests = listed_tests_parse(&text).map_err(|failures| failures.lines)?;
            Ok(tests.iter().map(|test| test.passed).collect::<Vec<_>>())
        };
        let failed = |message: &str| Err(vec![format!("ci: FAIL requirements tests/a.rs::one {message}")]);
        let passed = ", passed = true";
        let partly = ", passed = \"all but wall time\"";
        assert_eq!(parse("", ""), Ok(vec![PassMark::Nothing]));
        assert_eq!(parse(passed, ""), Ok(vec![PassMark::Whole]));
        assert_eq!(parse("", partly), Ok(vec![PassMark::AllButWallTime]));
        assert_eq!(parse(partly, passed), Ok(vec![PassMark::Whole]));
        for wrong in [", passed = false", ", passed = \"mostly\""] {
            assert_eq!(parse("", wrong), failed("has a passed that is neither true nor \"all but wall time\""));
        }
        let both = [", slow_while_open = true", passed].concat();
        assert_eq!(parse("", &both), failed("is marked slow_while_open and passed"));
    }

    #[test]
    fn mutant_files_check_fails_a_pattern_without_a_file() {
        let rows =
            "[mutants.a]\nfiles = [\"a/check.rs\", \"a/check/*.rs\", \"a/resolve.rs\"]\n[mutants.b]\nsurvivors = 0.0\n";
        let paths = ["a/check.rs", "a/check/uses.rs"].map(str::to_owned);
        let judged = |rows: &str| {
            let mut failures = Failures::default();
            mutant_files_check(&rows.parse().expect("the rows parse"), &paths, &mut failures);
            failures.lines
        };
        let expected = [
            "ci: FAIL structure a/resolve.rs in [mutants.a] of benches/budgets.toml matches no file",
            "ci: FAIL structure benches/budgets.toml [mutants.b] names no files",
        ];
        assert_eq!(judged(rows), expected);
        assert!(judged("[mutants.a]\nfiles = [\"a/check/*.rs\"]\n").is_empty());
    }

    #[test]
    fn budget_next_fails_only_past_the_margin() {
        let mut failures = Failures::default();
        assert_eq!(budget_next("lex", 1_100, 1_000, &mut failures), None);
        assert!(failures.lines.is_empty());
        assert_eq!(budget_next("lex", 1_101, 1_000, &mut failures), None);
        assert_eq!(failures.lines, ["ci: FAIL bench lex 1101 over 1000"]);
    }

    #[test]
    fn budget_next_writes_the_first_count_and_ratchets_down() {
        let mut failures = Failures::default();
        assert_eq!(budget_next("lex", 777, 0, &mut failures), Some(777));
        assert_eq!(budget_next("lex", 900, 1_000, &mut failures), None);
        assert_eq!(budget_next("lex", 899, 1_000, &mut failures), Some(988));
        assert_eq!(budget_next("lex", 1, -1, &mut failures), None);
        assert_eq!(failures.lines, ["ci: FAIL bench lex has the negative budget -1"]);
    }

    /// A gate that counted nothing, its callgrind arguments steered, measured nothing: 0 is the unmeasured value.
    #[test]
    fn budget_next_fails_a_count_of_zero() {
        let mut failures = Failures::default();
        assert_eq!(budget_next("lex", 0, 1_000, &mut failures), None);
        assert_eq!(budget_next("parse", 0, 0, &mut failures), None);
        let line = |row: &str| format!("ci: FAIL bench {row} counted 0 instructions");
        assert_eq!(failures.lines, [line("lex"), line("parse")]);
    }

    /// The margin is a total's, over the rate times the bytes: 653 over 40,809 bytes bounds the count at 29,313,104.
    #[test]
    fn rate_next_fails_only_past_the_margin_over_the_bytes_read() {
        let mut failures = Failures::default();
        assert_eq!(rate_next("query", 26_047_801, Some(40_809), 653, &mut failures), None);
        assert_eq!(rate_next("query", 29_313_104, Some(40_809), 653, &mut failures), None);
        assert!(failures.lines.is_empty(), "{:?}", failures.lines);
        assert_eq!(rate_next("query", 29_313_105, Some(40_809), 653, &mut failures), None);
        // The same count over fewer bytes is a regression.
        assert_eq!(rate_next("query", 26_047_801, Some(28_212), 653, &mut failures), None);
        let over = ["ci: FAIL bench query 29313105 over 26648277", "ci: FAIL bench query 26047801 over 18422436"];
        assert_eq!(failures.lines, over);
    }

    #[test]
    fn rate_next_fails_an_input_that_read_no_bytes() {
        let mut failures = Failures::default();
        assert_eq!(rate_next("query", 1, None, 653, &mut failures), None);
        assert_eq!(rate_next("query", 1, Some(0), 653, &mut failures), None);
        assert_eq!(rate_next("query", 1, Some(0), 0, &mut failures), None);
        let line = "ci: FAIL bench query has a budget per byte and a bench that prints no bytes read";
        assert_eq!(failures.lines, [line; 3]);
        assert_eq!(rate_next("query", 0, Some(10), 653, &mut failures), None);
        assert_eq!(rate_next("query", 1, Some(10), -1, &mut failures), None);
        assert_eq!(rate_next("query", 1, Some(10), i64::MAX, &mut failures), None);
        let bounds = [
            "ci: FAIL bench query counted 0 instructions".to_owned(),
            "ci: FAIL bench query has the negative budget -10".to_owned(),
            format!("ci: FAIL bench query has the budget {} per byte, past any count over 10 bytes", i64::MAX),
        ];
        assert_eq!(failures.lines[3..], bounds);
    }

    #[test]
    fn rate_next_writes_the_first_rate_and_ratchets_down() {
        let mut failures = Failures::default();
        assert_eq!(rate_next("query", 777, Some(10), 0, &mut failures), Some(78));
        assert_eq!(rate_next("query", 900, Some(10), 100, &mut failures), None);
        assert_eq!(rate_next("query", 899, Some(10), 100, &mut failures), Some(99));
        assert!(failures.lines.is_empty(), "{:?}", failures.lines);
    }

    fn write<'a>(row: &'a str, key: &'static str, value: &str) -> BudgetWrite<'a> {
        BudgetWrite { table: "stage", row, key, value: value.to_owned() }
    }

    #[test]
    fn speedup_next_writes_the_first_ratio_less_the_margin_and_ratchets_up() {
        let mut failures = Failures::default();
        assert_eq!(speedup_next("parse", 4.0, 0.0, &mut failures), Some(3.6));
        assert_eq!(speedup_next("parse", 4.0, 3.6, &mut failures), None);
        assert_eq!(speedup_next("parse", 3.6, 3.6, &mut failures), None, "the floor itself holds");
        assert_eq!(speedup_next("parse", 5.0, 3.6, &mut failures), Some(4.5));
        assert!(failures.lines.is_empty());
        assert_eq!(speedup_next("parse", 3.59, 3.6, &mut failures), None);
        assert_eq!(failures.lines, ["ci: FAIL bench parse speedup_8 3.59 under 3.6"]);
    }

    #[test]
    fn speedup_check_measures_only_where_the_wall_time_clauses_run() {
        let platform = |variables: &[(&str, &str)]| {
            let variables = variables.iter().map(|&(name, value)| (name.to_owned(), value.to_owned())).collect();
            let console = Arc::new(SimulatedConsole::new());
            let environment = Arc::new(SimulatedEnvironment::new(Vec::new(), variables, 1));
            let simulated = Platform::simulated(Seed(0), Faults::NONE);
            (Platform { console: console.clone(), environment, ..simulated }, console)
        };
        let (reference, full) = (("NYA_REFERENCE", "1"), ("NYA_CI", "full"));
        for (variables, measured) in
            [(&[][..], false), (&[full], false), (&[reference, ("NYA_CI", "fast")], false), (&[full, reference], true)]
        {
            let (platform, console) = platform(variables);
            let runs = wall_time_clause_runs("bench parse speedup_8", &platform);
            let (mut report, mut failures) = (String::new(), Failures::default());
            let measure = || if measured { Ok(4.0) } else { Err("measured off the reference machine".to_owned()) };
            let next = speedup_check("parse", &0.into(), runs, measure, &mut report, &mut failures);
            assert!(failures.lines.is_empty(), "{variables:?}: {:?}", failures.lines);
            assert_eq!(next, measured.then_some(3.6), "{variables:?}");
            let skip: &[u8] = if measured { b"" } else { b"ci: skip bench parse speedup_8 wall time\n" };
            assert_eq!(console.output(), skip, "{variables:?}");
            let line =
                if measured { "bench parse speedup_8 4.00\nci: bench parse speedup_8 0 set to 3.60\n" } else { "" };
            assert_eq!(report, line, "{variables:?}");
        }
    }

    #[test]
    fn speedup_check_fails_a_lower_ratio_a_failed_bench_and_a_budget_that_is_no_ratio() {
        let failed = |budget: toml::Value, measured: Result<f64, String>| {
            let mut failures = Failures::default();
            let next = speedup_check("parse", &budget, true, || measured, &mut String::new(), &mut failures);
            assert_eq!(next, None);
            failures.lines
        };
        assert_eq!(failed(3.6.into(), Ok(2.0)), ["ci: FAIL bench parse speedup_8 2.00 under 3.6"]);
        assert_eq!(failed(0.into(), Err("no run".to_owned())), ["ci: FAIL bench parse no run"]);
        assert_eq!(failed((-1).into(), Ok(4.0)), ["ci: FAIL bench parse has the speedup_8 -1, no ratio"]);
        assert_eq!(failed("4".into(), Ok(4.0)), ["ci: FAIL bench parse has the speedup_8 \"4\", no ratio"]);
    }

    #[test]
    fn speedup_parse_reads_the_row_s_input() {
        let bench = RowBench::parse("compile_frontend::parse").expect("a file and an input");
        assert_eq!(speedup_parse("wall parse 3\nspeedup lex 9 1\nspeedup parse 800 200\n", &bench), Ok(4.0));
        for broken in ["", "speedup lex 9 1\n", "speedup parse 800\n", "speedup parse 800 0\n", "speedup parse x 2\n"] {
            assert_eq!(
                speedup_parse(broken, &bench),
                Err("benches/compile_frontend.rs -speedup times no parse".to_owned()),
                "{broken:?}"
            );
        }
    }

    /// A row whose input reaches a form of a later phase is open only while it has never been counted.
    #[test]
    fn a_row_with_a_budget_that_gives_no_count_fails() {
        let rows: toml::Table = "[total]\ninstructions = 5\n[rate]\ninstructions_per_byte = 6\n\
                                 [uncounted]\ninstructions = 0\n"
            .parse()
            .expect("the rows parse");
        let bench = RowBench::parse("compile_frontend::query").expect("a file and an input");
        let runs = Ok(BTreeMap::from([("query".to_owned(), WallRun::NotSupported("P3".to_owned()))]));
        let mut run = BenchRun {
            check: true,
            budgets_are_the_projects: true,
            current_index: phase_index("P0"),
            platform: Platform::simulated(Seed(0), Faults::NONE),
            report: String::new(),
            budgets_next: Vec::new(),
            failures: Failures::default(),
        };
        for (row, entry) in &rows {
            assert_eq!(run.row_run(row, entry, &bench, &runs), None, "{row}");
        }
        assert_eq!(run.report, "ci: open bench uncounted not supported yet: P3\n");
        assert_eq!(
            run.failures.lines,
            [
                "ci: FAIL bench rate gave no count, not supported yet: P3",
                "ci: FAIL bench total gave no count, not supported yet: P3"
            ]
        );
    }

    #[test]
    fn row_budget_fails_a_row_without_an_integer_budget() {
        let rows: toml::Table = "[lex]\ninstructions = 5\n[parse]\nbench = \"x\"\n[load]\ninstructions = \"5\"\n\
                                 [query]\ninstructions_per_byte = 6\n\
                                 [names]\ninstructions = 5\ninstructions_per_byte = 6\n"
            .parse()
            .expect("the rows parse");
        let mut failures = Failures::default();
        let total = RowBudget { key: "instructions", value: 5 };
        let rate = RowBudget { key: "instructions_per_byte", value: 6 };
        assert_eq!(row_budget("lex", &rows["lex"], &mut failures), Some(total));
        assert_eq!(row_budget("query", &rows["query"], &mut failures), Some(rate));
        assert_eq!(row_budget("names", &rows["names"], &mut failures), None);
        assert_eq!(row_budget("parse", &rows["parse"], &mut failures), None);
        assert_eq!(row_budget("load", &rows["load"], &mut failures), None);
        assert_eq!(
            failures.lines,
            [
                "ci: FAIL bench names has two instructions budgets, a total and one per byte",
                "ci: FAIL bench parse has no instructions budget",
                "ci: FAIL bench load has no instructions budget"
            ]
        );
    }

    #[test]
    fn row_bench_names_its_wall_and_gate_files() {
        let bench = RowBench::parse("hot_reload::session").expect("a file and an input");
        assert_eq!((bench.file.as_str(), bench.input.as_str()), ("hot_reload", "session"));
        assert_eq!(
            (bench.wall_path(), bench.gate_path()),
            ("benches/hot_reload.rs".into(), "benches/hot_reload_ir.rs".into())
        );
        for invalid in ["lex", "::lex", "compile_frontend::", "a::b::c", "../x::lex"] {
            assert!(RowBench::parse(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn budgets_text_set_changes_only_its_row() {
        let text =
            "[stage.lex]\nbench = \"compile_frontend::lex\"\ninstructions = 0\n\n[stage.harness]\ninstructions = 5\n";
        let written = budgets_text_set(text, &write("lex", "instructions", "42"));
        assert_eq!(
            written,
            "[stage.lex]\nbench = \"compile_frontend::lex\"\ninstructions = 42\n\n[stage.harness]\ninstructions = 5\n"
        );
        let inserted = budgets_text_set("[stage.parse]\nbench = \"x\"\n", &write("parse", "instructions", "7"));
        assert_eq!(inserted, "[stage.parse]\ninstructions = 7\nbench = \"x\"\n");
        let row = "[stage.parse]\ninstructions = 5\nspeedup_8 = 0\nfuzz = \"parse\"\n";
        let raised = budgets_text_set(row, &write("parse", SPEEDUP_KEY, "3.60"));
        assert_eq!(raised, row.replace("speedup_8 = 0", "speedup_8 = 3.60"));
    }

    #[test]
    fn budgets_text_set_reads_past_multi_line_arrays() {
        let text =
            "[stage.lex]\ntests = [\n    [\"a\", \"b\"],\n    [\"c\"]\n]\ninstructions = 3\n\n[[stage.lex.extra]]\n";
        let written = budgets_text_set(text, &write("lex", "instructions", "9"));
        assert_eq!(written, text.replace("instructions = 3", "instructions = 9"));
        let hashed = budgets_text_hash_set("[gate.P0.tests]\nlist = [\n    [\"x\"]\n]\n", "P0", "t", "h");
        assert_eq!(hashed, "[gate.P0.tests]\n\"t\" = \"h\"\nlist = [\n    [\"x\"]\n]\n");
        let hashed = budgets_text_hash_set("[gate.P0.tests]\n\"t\" = \"h\" # kept\n", "P0", "t", "i");
        assert_eq!(hashed, "[gate.P0.tests]\n\"t\" = \"i\" # kept\n");
    }

    #[test]
    fn budgets_text_set_changes_only_the_value() {
        let text = "[gate.P0.tests]\n\n  \"s\"=  \"old\"  # gitleaks:allow, a \"word\"\t\r\n# \"t\" = \"old\"\n\
                    \"t\"\t=\t\"old\"# near\n[stage.lex]\n instructions  =  12#x # y  \n\n\n[tools]\nlast = \"one\"  ";
        let hashed = budgets_text_hash_set(text, "P0", "s", "new");
        assert_eq!(hashed, text.replacen("\"old\"", "\"new\"", 1));
        let hashed = budgets_text_hash_set(text, "P0", "t", "new");
        assert_eq!(hashed, text.replace("\t\"old\"#", "\t\"new\"#"));
        assert_eq!(budgets_text_set(text, &write("lex", "instructions", "7")), text.replace("12", "7"));
        assert_eq!(budgets_text_set(text, &write("parse", "instructions", "7")), text);
        assert_eq!(
            budgets_text_hash_set(text, "P1a", "u", "h"),
            format!("{text}\n\n[gate.P1a.tests]\n\"u\" = \"h\"\n")
        );
    }

    /// Every hash of the project's own file written again as it stands leaves the file as it stands, and one changed
    /// and changed back too.
    #[test]
    fn budgets_text_hash_set_gives_the_projects_own_file_back() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(BUDGETS_PATH);
        let text = fs::read_to_string(path).expect("the budgets read");
        let budgets: toml::Table = text.parse().expect("the budgets parse");
        let mut hashes = Vec::new();
        for (phase, gate) in budgets["gate"].as_table().expect("the gates are a table") {
            let tests = gate.get("tests").and_then(toml::Value::as_table).into_iter().flatten();
            hashes.extend(tests.filter_map(|(id, hash)| Some((phase, id, hash.as_str()?))));
        }
        assert!(hashes.len() > 1000, "{}", hashes.len());
        let same = |set: &dyn Fn(&str) -> String| {
            hashes
                .iter()
                .fold(text.clone(), |text, (phase, id, hash)| budgets_text_hash_set(&text, phase, id, &set(hash)))
        };
        assert!(same(&str::to_owned) == text);
        let changed = same(&|_| "0".to_owned());
        assert!(changed != text && changed.matches("gitleaks:allow").count() == text.matches("gitleaks:allow").count());
        let back = hashes.iter().fold(changed, |text, (phase, id, hash)| budgets_text_hash_set(&text, phase, id, hash));
        assert!(back == text);
    }

    #[test]
    fn table_header_is_takes_only_bare_key_headers() {
        for header in ["[stage.lex]", "  [gate.P0.tests]  ", "[[stage.lex.extra]]", "[tools] # pinned"] {
            assert!(table_header_is(header), "{header}");
        }
        for line in ["    [\"a\", \"b\"],", "[\"c\"]", "[]", "[1, 2]", "instructions = 3", "[stage lex]"] {
            assert!(!table_header_is(line), "{line}");
        }
    }

    #[test]
    fn test_mirror_names_the_tests_part_of_each_source() {
        assert_eq!(test_mirror("crates/harness/src/sim.rs").as_deref(), Some("tests/harness/sim.rs"));
        assert_eq!(test_mirror("crates/frontend/src/syntax.rs").as_deref(), Some("tests/frontend/syntax.rs"));
        assert_eq!(test_mirror("crates/nya_native/src/facade.rs").as_deref(), Some("tests/backend/facade.rs"));
        for skipped in [
            "crates/cli/src/lib.rs",
            "crates/nya/src/main.rs",
            "crates/cli/src/bin/nya-sim.rs",
            "crates/harness/build.rs",
            "benches/inputs.rs",
            "xtask/src/main.rs",
        ] {
            assert_eq!(test_mirror(skipped), None, "{skipped}");
        }
    }

    #[test]
    fn test_mirror_check_fails_a_missing_mirror() {
        let mut failures = Failures::default();
        test_mirror_check("crates/absent/src/part.rs", &mut failures);
        assert_eq!(failures.lines, ["ci: FAIL structure crates/absent/src/part.rs has no tests/absent/part.rs"]);
    }

    #[test]
    fn disallowed_exempt_takes_the_listed_files_and_build_scripts_only() {
        for exempt in [
            "crates/harness/src/sim.rs",
            "crates/harness/src/jobs.rs",
            "benches/compile_frontend_ir.rs",
            "benches/hot_reload_ir.rs",
            "crates/nya_native/build.rs",
            "build.rs",
        ] {
            assert!(disallowed_exempt(exempt), "{exempt}");
        }
        for checked in [
            "crates/harness/src/log.rs",
            "crates/harness/src/trace.rs",
            "crates/cli/src/lib.rs",
            "benches/inputs.rs",
            "rebuild.rs",
        ] {
            assert!(!disallowed_exempt(checked), "{checked}");
        }
    }

    #[test]
    fn disallowed_allow_lines_finds_a_lifted_list() {
        let lines = disallowed_allow_lines("//! A crate.\n\n#![allow(clippy::disallowed_types)]\n\nfn kept() {}\n");
        assert_eq!(lines, Ok(vec![3]));
        assert_eq!(disallowed_allow_lines("#![allow(dead_code)]\nfn kept() {}\n"), Ok(Vec::new()));
        assert!(disallowed_allow_lines("fn broken(").is_err());
    }

    #[test]
    fn llvm_lines_collect_finds_names_in_code_and_macros_only() {
        let text =
            "// inkwell\nuse inkwell::context;\nconst A: &str = \"llvm_sys\";\nfn f() {\n    call!(llvm_sys::x);\n}\n";
        let mut lines = Vec::new();
        llvm_lines_collect(text.parse().expect("the source lexes"), &mut lines);
        assert_eq!(lines, [2, 5]);
    }

    #[test]
    fn manifest_dependencies_check_leaves_llvm_to_nya_native_and_the_workspace_pin() {
        let depends = "[dependencies]\nllvm-sys = \"=1.0.0\"\n";
        let target = "[target.x86_64-unknown-linux-gnu.dev-dependencies]\ninkwell = \"=1.0.0\"\n";
        for (path, text, count) in [
            ("Cargo.toml", "[workspace.dependencies]\ninkwell = \"=1.0.0\"\n", 0),
            ("Cargo.toml", "[workspace.dependencies]\nengine = { package = \"inkwell\", version = \"=1.0.0\" }\n", 1),
            ("Cargo.toml", depends, 1),
            ("crates/nya_native/Cargo.toml", depends, 0),
            ("crates/backend/Cargo.toml", depends, 1),
            ("crates/backend/Cargo.toml", target, 1),
        ] {
            let mut failures = Failures::default();
            manifest_dependencies_check(path, &text.parse().expect("the manifest parses"), &mut failures);
            assert_eq!(failures.lines.len(), count, "{path}: {text}: {:?}", failures.lines);
        }
    }

    #[test]
    fn llvm_dependencies_sees_through_a_rename() {
        let table: toml::Table = "llvm-sys = \"=1.0.0\"\nsyn = \"=1.0.0\"\nengine = { package = \"inkwell\" }\n"
            .parse()
            .expect("the table parses");
        assert_eq!(llvm_dependencies(&table).collect::<Vec<_>>(), ["engine", "llvm-sys"]);
    }

    #[test]
    fn version_is_exact_takes_only_full_equal_pins() {
        for exact in ["=1.2.3", "=0.13.0+sdk-1.4.341.0", "=1.0.0-alpha.1"] {
            assert!(version_is_exact(exact), "{exact}");
        }
        for loose in ["1.2.3", "^1.2.3", "~1.2", "=1.2", "=1.2.x", ">=1.0.0", "=", "*"] {
            assert!(!version_is_exact(loose), "{loose}");
        }
    }

    #[test]
    fn dependency_table_check_fails_loose_and_git_pins() {
        let manifest: toml::Table = "[dependencies]\n\
             exact = \"=1.0.0\"\n\
             table = { version = \"=2.0.1\", features = [\"x\"] }\n\
             member = { path = \"crates/member\" }\n\
             inherited = { workspace = true }\n\
             caret = \"1.0\"\n\
             loose = { version = \"0.4\" }\n\
             git = { git = \"https://example.org/x\" }\n"
            .parse()
            .expect("the manifest parses");
        let mut failures = Failures::default();
        dependency_table_check(
            "Cargo.toml",
            manifest["dependencies"].as_table().expect("a dependencies table"),
            &mut failures,
        );
        let named: Vec<&str> = failures.lines.iter().filter_map(|line| line.split_whitespace().nth(5)).collect();
        assert_eq!(named, ["caret", "git", "loose"]);
    }

    #[test]
    fn disallowed_allows_finds_file_and_item_attributes() {
        let file = syn::parse_file(
            "#![allow(clippy::disallowed_methods)]\n\
             #[allow(dead_code)]\n\
             fn kept() {}\n\
             #[expect(clippy::disallowed_types, reason = \"x\")]\n\
             fn lifted() {}\n",
        )
        .expect("the file parses");
        let mut allows = DisallowedAllows::default();
        allows.visit_file(&file);
        assert_eq!(allows.lines, [1, 4]);
    }
}
