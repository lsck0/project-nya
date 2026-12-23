//! The project's commands, `cargo xtask <command>`, the gate `ci` and what it calls among them, outside the line
//! budget. Every failure is one line, `ci: FAIL <step> <path or test> <message>`, and a command with failures exits 1.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

// A dependency only so `Cargo.lock` pins the runner `bench` builds into the target directory.
use gungraun_runner as _;
use harness::sim::{Platform, wall_time_clause_runs};
use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::Visit;

mod change;
mod ci;
mod counts;
mod fuzz_smoke;
mod lines;
mod parent;
mod queue;
mod trace;

use change::{Change, NOTHING_LINE};
use counts::{Counts, bench_id, counts_measure};

const REQUIREMENTS_PATH: &str = "tests/requirements.toml";
const BUDGETS_PATH: &str = "benches/budgets.toml";
const PROJECT_SPEC_PATH: &str = "docs/PROJECT_SPEC.md";

type CommandRun = fn(&[String]) -> Result<ExitCode, Failures>;

const COMMANDS: &[(&str, CommandRun)] = &[
    ("bench", |arguments| succeeded(bench_run(arguments))),
    ("budgets", |arguments| succeeded(change::budgets_run(arguments))),
    ("ci", ci::ci_run),
    ("commands", |arguments| succeeded(commands_run(arguments))),
    ("fuzz", fuzz_smoke::fuzz_run),
    ("fuzz-smoke", |arguments| succeeded(fuzz_smoke::fuzz_smoke_run(arguments))),
    ("hash", |arguments| succeeded(hash_run(arguments))),
    ("lines", |arguments| succeeded(lines::lines_run(arguments))),
    ("parent", parent::parent_run),
    ("structure", |arguments| succeeded(structure_run(arguments))),
    ("trace", |arguments| succeeded(trace::trace_run(arguments))),
];

fn succeeded(result: Result<(), Failures>) -> Result<ExitCode, Failures> {
    result.map(|()| ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------------------------------------- failures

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

// ------------------------------------------------------------------------------------------------------ requirements

/// A test `tests/requirements.toml` lists: `tests/<name>.rs::<function>` or `tests/<dir>/<part>.rs::<function>`.
struct ListedTest {
    id: String,
    path: String,
    function: String,
    phase: String,
}

fn file_read(path: &str) -> Result<String, Failures> {
    fs::read_to_string(path).map_err(|error| Failures::one("read", path, error))
}

fn toml_parse(path: &str, text: &str) -> Result<toml::Table, Failures> {
    text.parse::<toml::Table>().map_err(|error| Failures::one("toml", path, error.to_string().replace('\n', " ")))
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
    for (requirement, entry) in &table {
        let Some(entries) = entry.get("tests").and_then(toml::Value::as_array) else {
            failures.push("requirements", requirement, "has no tests array");
            continue;
        };
        for listed in entries {
            let id = listed.get("test").and_then(toml::Value::as_str);
            let phase = listed.get("phase").and_then(toml::Value::as_str);
            let (Some(id), Some(phase)) = (id, phase) else {
                failures.push("requirements", requirement, "a test entry lacks its test or phase");
                continue;
            };
            let Some((path, function)) = id.split_once("::") else {
                failures.push("requirements", id, "is not <path>::<function>");
                continue;
            };
            tests.push(ListedTest {
                id: id.to_owned(),
                path: path.to_owned(),
                function: function.to_owned(),
                phase: phase.to_owned(),
            });
        }
    }
    tests.sort_by(|left, right| left.id.cmp(&right.id));
    for pair in tests.windows(2).filter(|pair| pair[0].id == pair[1].id && pair[0].phase != pair[1].phase) {
        failures.push("requirements", &pair[0].id, format!("is tagged {} and {}", pair[0].phase, pair[1].phase));
    }
    failures.into_result()?;
    tests.dedup_by(|left, right| left.id == right.id);
    Ok(tests)
}

// -------------------------------------------------------------------------------------------------------------- hash

/// The xxh3-128 of a function item's tokens: its source text re-lexed, so comments and whitespace drop out and doc
/// comments stay as attributes. The spans index the text `syn` parsed, past a byte order mark and a shebang line.
fn item_tokens_hash(text: &str, file: &syn::File, item: &syn::ItemFn) -> Result<String, String> {
    let source = trace::text_parsed(text, file)
        .and_then(|parsed| parsed.get(item.span().byte_range()))
        .ok_or_else(|| "its span does not index the parsed text".to_owned())?;
    let tokens = source.parse::<proc_macro2::TokenStream>().map_err(|error| error.to_string())?;
    Ok(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(tokens.to_string().as_bytes())))
}

/// The sources of the listed tests, each read and parsed once: the tests are a hundred times the files.
#[derive(Default)]
struct TestSources(BTreeMap<String, (String, syn::File)>);

impl TestSources {
    fn hash(&mut self, test: &ListedTest) -> Result<String, Failures> {
        if !self.0.contains_key(&test.path) {
            let text = file_read(&test.path)?;
            let file = syn::parse_file(&text).map_err(|error| Failures::one("frozen", &test.id, error))?;
            self.0.insert(test.path.clone(), (text, file));
        }
        let (text, file) = &self.0[&test.path];
        test_hash(test, text, file)
    }
}

fn test_hash(test: &ListedTest, text: &str, file: &syn::File) -> Result<String, Failures> {
    file.items
        .iter()
        .find_map(|item| match item {
            syn::Item::Fn(function) if function.sig.ident == test.function => Some(function),
            _ => None,
        })
        .ok_or_else(|| Failures::one("frozen", &test.id, "the listed test function does not exist"))
        .and_then(|function| {
            item_tokens_hash(text, file, function).map_err(|error| Failures::one("frozen", &test.id, error))
        })
}

fn budgets_gate_hash(budgets: &toml::Table, phase: &str, id: &str) -> Option<String> {
    budgets.get("gate")?.get(phase)?.get("tests")?.get(id)?.as_str().map(str::to_owned)
}

/// A `requirements.toml`'s tests with the `budgets.toml` freezing them.
struct FrozenGate {
    tests: Vec<ListedTest>,
    budgets: toml::Table,
}

impl FrozenGate {
    /// The gate two files' texts hold, `FROZEN_PATHS`' order.
    fn parse(texts: &[String]) -> Result<Self, Failures> {
        Ok(Self { tests: listed_tests_parse(&texts[0])?, budgets: toml_parse(BUDGETS_PATH, &texts[1])? })
    }
}

/// The files that freeze a gate test.
const FROZEN_PATHS: &[&str] = &[REQUIREMENTS_PATH, BUDGETS_PATH];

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
            None => failures.push(
                "frozen",
                &test.id,
                format!("has no hash under [gate.{}.tests] in {BUDGETS_PATH}", test.phase),
            ),
            Some(stored) if stored != current => {
                failures.push("frozen", &test.id, "changed: a gate test changes only with a dated decision");
            }
            Some(_) => {}
        }
    }
    let listed: BTreeMap<&str, &ListedTest> = now.tests.iter().map(|test| (test.id.as_str(), test)).collect();
    for (phase, gate) in now.budgets.get("gate").and_then(toml::Value::as_table).into_iter().flatten() {
        for id in gate.get("tests").and_then(toml::Value::as_table).into_iter().flat_map(toml::Table::keys) {
            if listed.get(id.as_str()).is_none_or(|test| test.phase != *phase) {
                let message = format!(
                    "is hashed under [gate.{phase}.tests], and {REQUIREMENTS_PATH} lists no {phase} test of it"
                );
                failures.push("frozen", id, message);
            }
        }
    }
    failures
}

/// A test of `parent` that `now` drops, retags or rehashes carries a dated decision naming it.
fn frozen_change_check(parent: &FrozenGate, now: &FrozenGate, decides: impl Fn(&str) -> bool) -> Failures {
    let mut failures = Failures::default();
    let listed: BTreeMap<&str, &ListedTest> = now.tests.iter().map(|test| (test.id.as_str(), test)).collect();
    for before in &parent.tests {
        let change = match listed.get(before.id.as_str()) {
            None => "dropped".to_owned(),
            Some(test) if test.phase != before.phase => format!("retagged {} to {}", before.phase, test.phase),
            Some(test) => {
                let stored = budgets_gate_hash(&parent.budgets, &before.phase, &before.id);
                let now_stored = budgets_gate_hash(&now.budgets, &test.phase, &test.id);
                if stored.is_none() || stored == now_stored {
                    continue;
                }
                "rehashed".to_owned()
            }
        };
        if !decides(&before.function) {
            failures.push("frozen", &before.id, format!("{change} without a dated Decisions entry naming it"));
        }
    }
    failures
}

fn hash_check(tests: Vec<ListedTest>, change: &Change) -> Result<(), Failures> {
    let now = FrozenGate { tests, budgets: toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)? };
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

/// A `[table]` or `[[array]]` header line of bare dotted keys, so no line of a multi-line array is one.
fn table_header_is(line: &str) -> bool {
    let line = line.split_once(" #").map_or(line, |(header, _)| header).trim();
    let inner = line.strip_prefix("[[").and_then(|rest| rest.strip_suffix("]]"));
    let inner = inner.or_else(|| line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')));
    inner.is_some_and(|keys| {
        !keys.is_empty() && keys.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
    })
}

/// The index past the last line of the section whose header is at `header_index`.
fn section_end(lines: &[String], header_index: usize) -> usize {
    lines[header_index + 1..]
        .iter()
        .position(|line| table_header_is(line))
        .map_or(lines.len(), |offset| header_index + 1 + offset)
}

/// Sets `<key> = <value>` in the section under `header`, a new line at its start when it has none, and leaves every
/// other byte of the text: a line's comment, its spacing, its ending. `None` without the section.
fn section_value_set(text: &str, header: &str, key: &str, value: &str) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let header_index = lines.iter().position(|line| line.trim() == header)?;
    let section_end = section_end(&lines, header_index);
    let existing = lines[header_index + 1..section_end]
        .iter_mut()
        .find_map(|line| (line.split_once('=')?.0.trim() == key).then_some(line));
    if let Some(line) = existing {
        let after = line.find('=').map_or(line.len(), |index| index + 1);
        let start = after + line[after..].len() - line[after..].trim_start().len();
        let end = match line[start..].strip_prefix('"') {
            Some(quoted) => quoted.find('"').map(|index| start + index + 2),
            None => line[start..]
                .find(|character: char| character.is_whitespace() || character == '#')
                .map(|index| start + index),
        };
        line.replace_range(start..end.unwrap_or(line.len()), value);
    } else {
        lines.insert(header_index + 1, format!("{key} = {value}"));
    }
    Some(lines.join("\n"))
}

/// Sets `"<id>" = "<hash>"` under `[gate.<phase>.tests]`, a new section at the end when there is none.
fn budgets_text_hash_set(text: &str, phase: &str, id: &str, hash: &str) -> String {
    let header = format!("[gate.{phase}.tests]");
    let (key, value) = (format!("\"{id}\""), format!("\"{hash}\""));
    section_value_set(text, &header, &key, &value).unwrap_or_else(|| {
        let line_end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        let blank = if text.is_empty() || text.ends_with("\n\n") { "" } else { "\n" };
        format!("{text}{line_end}{blank}{header}\n{key} = {value}\n")
    })
}

fn hash_write(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut text = if Path::new(BUDGETS_PATH).exists() { file_read(BUDGETS_PATH)? } else { String::new() };
    let mut sources = TestSources::default();
    for test in tests {
        text = budgets_text_hash_set(&text, &test.phase, &test.id, &sources.hash(test)?);
    }
    fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("frozen", BUDGETS_PATH, error))
}

/// `hash` prints each listed test's hash, `hash --check [--parent <sha|none>]` compares them with the frozen ones in
/// `benches/budgets.toml` and those across the change, `hash --write` stores them there.
fn hash_run(arguments: &[String]) -> Result<(), Failures> {
    let tests = requirements_listed_tests()?;
    match arguments.first().map(String::as_str) {
        None => {
            let mut sources = TestSources::default();
            for test in &tests {
                let hash = sources.hash(test)?;
                let id = &test.id;
                let mut stdout = std::io::stdout().lock();
                std::io::Write::write_all(&mut stdout, format!("\"{id}\" = \"{hash}\"\n").as_bytes())
                    .map_err(|error| Failures::one("hash", "stdout", error))?;
            }
            Ok(())
        }
        Some("--check") => {
            let (change, rest) = Change::take("hash", &arguments[1..], Path::new("."))?;
            match rest.first() {
                None => hash_check(tests, &change),
                Some(other) => Err(Failures::one("xtask", "hash", format!("unknown argument {other}"))),
            }
        }
        Some("--write") => hash_write(&tests),
        Some(other) => Err(Failures::one("xtask", "hash", format!("unknown argument {other}"))),
    }
}

// ------------------------------------------------------------------------------------------------------------- bench

const TODO_PATH: &str = "TODO.md";
const PHASES: &[&str] =
    &["P0", "P1a", "P1b", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10", "P11", "P12", "P13"];
/// The tables of `benches/budgets.toml` whose rows name a bench: the stages and the benches beside them.
const BENCH_TABLES: &[&str] = &["stage", "bench"];
/// The package whose `benches/` hold every bench, the directory of gungraun's summaries.
const BENCH_PACKAGE: &str = "nya-tests";
const RUNNER: &str = "gungraun-runner";
/// A count more than this many percent above its budget fails; one more than this many percent below lowers the
/// budget to the count plus as many percent, COMPILER_SPEC, Benchmarks and budgets.
const BUDGET_MARGIN_PERCENT: u128 = 10;

/// What `-wall` of a row's `benches/<file>.rs` printed for one input.
enum WallRun {
    /// The fastest run's nanoseconds.
    Timed(u64),
    /// The input reached `harness::not_supported` of this phase.
    NotSupported(String),
}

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
            other => return Err(Failures::one("xtask", "bench", format!("unknown argument {other}"))),
        }
    }
    Ok(options)
}

fn target_directory() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from)
}

/// Runs cargo to its end and returns its stdout, or a one-line reason naming the command and its first error.
fn cargo_run(arguments: &[&str]) -> Result<String, String> {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    let output = command
        .args(arguments)
        .output()
        .map_err(|error| format!("cargo {} does not start: {error}", arguments.join(" ")))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut lines = stderr.lines().map(str::trim).filter(|line| !line.is_empty());
    let reason = lines
        .clone()
        .find(|line| line.contains("panicked at") || line.starts_with("error"))
        .or_else(|| lines.next_back())
        .unwrap_or("no output");
    Err(format!("cargo {} failed: {reason}", arguments.join(" ")))
}

/// Builds `gungraun-runner` at the version `Cargo.lock` pins into the target directory and returns its absolute path.
fn runner_build() -> Result<PathBuf, Failures> {
    cargo_run(&["build", "--locked", "--package", RUNNER, "--bin", RUNNER])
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
    let _ = cargo_run(&["bench", "--locked", "--no-run"].into_iter().chain(selected).collect::<Vec<_>>());
}

/// Runs every input of `benches/<file>.rs` natively once to warm up and a few times timed, through `-wall`.
fn wall_runs(file: &str) -> Result<Vec<(String, WallRun)>, String> {
    let path = format!("benches/{file}.rs");
    let stdout = cargo_run(&["bench", "--locked", "--bench", file, "--", "-wall"])?;
    let mut runs = Vec::new();
    for line in stdout.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["wall", name, nanoseconds] => match nanoseconds.parse() {
                Ok(nanoseconds) => runs.push(((*name).to_owned(), WallRun::Timed(nanoseconds))),
                Err(_) => return Err(format!("{path} prints {line:?}")),
            },
            ["open", name, phase] => runs.push(((*name).to_owned(), WallRun::NotSupported((*phase).to_owned()))),
            _ => {}
        }
    }
    Ok(runs)
}

fn phase_current() -> Result<String, Failures> {
    file_read(TODO_PATH)?
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix("phase:").map(|phase| phase.trim().to_owned()))
        .ok_or_else(|| Failures::one("bench", TODO_PATH, "has no phase in its header"))
}

fn phase_index(phase: &str) -> Option<usize> {
    PHASES.iter().position(|known| *known == phase)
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

/// A row's `instructions`; a row without one as an integer is never gated, so it fails.
fn row_budget(row: &str, entry: &toml::Value, failures: &mut Failures) -> Option<i64> {
    let budget = entry.get("instructions").and_then(toml::Value::as_integer);
    if budget.is_none() {
        failures.push("bench", row, "has no instructions budget");
    }
    budget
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
    let (count_wide, budget_wide) = (u128::from(count), u128::from(budget));
    if budget == 0 {
        Some(count)
    } else if count_wide * 100 > budget_wide * (100 + BUDGET_MARGIN_PERCENT) {
        failures.push("bench", row, format!("{count} over {budget}"));
        None
    } else if count_wide * 100 < budget_wide * (100 - BUDGET_MARGIN_PERCENT) {
        u64::try_from(count_wide * (100 + BUDGET_MARGIN_PERCENT) / 100).ok()
    } else {
        None
    }
}

/// The row key of the wall-time clause: the parse of one corpus at one thread over the same at 8, COMPILER_SPEC,
/// Interned ids and arenas; 0 until the reference machine's first run.
const SPEEDUP_KEY: &str = "speedup_8";

/// The ratio of a row's input, from the line `speedup <input> <ns at 1> <ns at 8>` `benches/<file>.rs -speedup` prints.
fn speedup_parse(stdout: &str, bench: &RowBench) -> Result<f64, String> {
    let line = stdout.lines().map(|line| line.split_whitespace().collect::<Vec<&str>>()).find_map(|words| match words
        .as_slice()
    {
        ["speedup", input, one, eight] if *input == bench.input => Some((one.parse::<u64>(), eight.parse::<u64>())),
        _ => None,
    });
    match line {
        Some((Ok(one), Ok(eight))) if one > 0 && eight > 0 => Ok(one as f64 / eight as f64),
        _ => Err(format!("{} -speedup times no {}", bench.wall_path(), bench.input)),
    }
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

/// `bench` measures every `[stage]` and `[bench]` row's input and prints `bench <row> instructions <count> wall_ns
/// <ns>`; `--check` fails a count more than 10% over its row's `instructions` with `ci: FAIL bench <row> <count> over
/// <budget>`, and, against `benches/budgets.toml` itself, writes an unmeasured row's first count and lowers a budget
/// more than 10% above its count to the count plus 10%. Both take a count an earlier run kept when neither the bench's
/// executable nor anything else its count depends on changed, and print how many they took. A row's `speedup_8` is
/// gated by `cargo xtask ci full` on the reference machine alone, and never against `--budgets`, whose callers run
/// beside other tests; elsewhere it prints `ci: skip`. A row whose input reaches `harness::not_supported` prints
/// `ci: open bench` until that phase has passed, as a listed gate test does.
fn bench_run(arguments: &[String]) -> Result<(), Failures> {
    let options = bench_options(arguments)?;
    let budgets_path = options.budgets_path.as_deref().unwrap_or(BUDGETS_PATH);
    let budgets_text = file_read(budgets_path)?;
    let budgets = toml_parse(budgets_path, &budgets_text)?;
    let current_index = phase_index(&phase_current()?);
    let runner = runner_build()?;
    benches_build(&budgets);
    let mut walls: BTreeMap<String, Result<Vec<(String, WallRun)>, String>> = BTreeMap::new();
    let mut failures = Failures::default();
    let mut report = String::new();
    let mut budgets_next: Vec<BudgetWrite> = Vec::new();
    let platform = Platform::real();
    let mut timed = Vec::new();
    for table in BENCH_TABLES {
        for (row, entry) in budgets.get(*table).and_then(toml::Value::as_table).into_iter().flatten() {
            let Some(bench) = entry.get("bench").and_then(toml::Value::as_str).and_then(RowBench::parse) else {
                failures.push("bench", row, "names no <file>::<input> bench");
                continue;
            };
            let runs = walls.entry(bench.file.clone()).or_insert_with(|| wall_runs(&bench.file));
            let runs = match runs {
                Ok(runs) => runs,
                Err(reason) => {
                    failures.push("bench", bench.wall_path(), format!("{row}: {reason}"));
                    continue;
                }
            };
            let wall = match runs.iter().find(|(name, _)| *name == bench.input).map(|(_, wall)| wall) {
                None => {
                    failures.push(
                        "bench",
                        row,
                        format!("its input {} is not timed by {}", bench.input, bench.wall_path()),
                    );
                    continue;
                }
                Some(WallRun::NotSupported(phase)) => {
                    match (phase_index(phase), current_index) {
                        (Some(phase_index), Some(current_index)) if phase_index >= current_index => {
                            report.push_str(&format!("ci: open bench {row} not supported yet: {phase}\n"));
                        }
                        _ => {
                            failures.push("bench", row, format!("not supported yet: {phase}, a phase that has passed"))
                        }
                    }
                    continue;
                }
                Some(WallRun::Timed(wall)) => *wall,
            };
            timed.push((table, row, entry, bench, wall));
        }
    }
    let benches: Vec<&RowBench> = timed.iter().map(|(_, _, _, bench, _)| bench).collect();
    let counts = counts_measure(&benches, &runner).unwrap_or_else(|reason| {
        failures.push("bench", "gungraun", reason);
        Counts::default()
    });
    report.push_str(&format!(
        "ci: bench {} of {} counts reused, their benches unchanged\n",
        counts.reused,
        counts.by_id.len()
    ));
    for (table, row, entry, bench, wall) in &timed {
        let count = match counts.by_id.get(&bench_id(bench)) {
            Some(Ok(count)) => *count,
            None => continue,
            Some(Err(reason)) => {
                failures.push("bench", bench.gate_path(), format!("{row}: {reason}"));
                continue;
            }
        };
        report.push_str(&format!("bench {row} instructions {count} wall_ns {wall}\n"));
        if !options.check {
            continue;
        }
        if let Some(speedup) = entry.get(SPEEDUP_KEY) {
            let clause = format!("bench {row} {SPEEDUP_KEY}");
            let runs = if options.budgets_path.is_some() {
                report.push_str(&format!("ci: skip {clause} against --budgets\n"));
                false
            } else {
                wall_time_clause_runs(&clause, &platform)
            };
            let measure = || {
                let arguments = ["bench", "--locked", "--bench", &bench.file, "--", "-speedup"];
                cargo_run(&arguments).and_then(|stdout| speedup_parse(&stdout, bench))
            };
            if let Some(next) = speedup_check(row, speedup, runs, measure, &mut report, &mut failures) {
                budgets_next.push(BudgetWrite { table, row, key: SPEEDUP_KEY, value: format!("{next:.2}") });
            }
        }
        let Some(budget) = row_budget(row, entry, &mut failures) else { continue };
        if let Some(next) = budget_next(row, count, budget, &mut failures)
            && options.budgets_path.is_none()
        {
            report.push_str(&format!("ci: bench {row} budget {budget} set to {next}\n"));
            budgets_next.push(BudgetWrite { table, row, key: "instructions", value: next.to_string() });
        }
    }
    std::io::Write::write_all(&mut std::io::stdout().lock(), report.as_bytes())
        .map_err(|error| Failures::one("bench", "stdout", error))?;
    if !budgets_next.is_empty() {
        let text = budgets_next.iter().fold(budgets_text, |text, write| budgets_text_set(&text, write));
        fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("bench", BUDGETS_PATH, error))?;
    }
    failures.into_result()
}

// --------------------------------------------------------------------------------------------------------- structure

/// The files that may lift the disallowed lists, each by one file-level `#![allow]`, beside every `build.rs`: the
/// harness's three and the gate benches, whose `main!` gungraun expands, COMPILER_SPEC, Deterministic simulation with
/// seeds and faults.
const DISALLOWED_EXEMPT: &[&str] = &[
    "crates/harness/src/sim.rs",
    "crates/harness/src/jobs.rs",
    "crates/harness/src/log.rs",
    "benches/compile_frontend_ir.rs",
    "benches/hot_reload_ir.rs",
];
const DISALLOWED_LINT_PREFIX: &str = "disallowed_";
const SKIPPED_DIRECTORIES: &[&str] = &["target", "out"];
const DEPENDENCY_TABLES: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];

/// Every file under `directory` but hidden ones and build output, in path order.
fn files_collect(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), Failures> {
    let entries = fs::read_dir(directory).map_err(|error| Failures::one("structure", directory.display(), error))?;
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

/// The crates whose tests live in another crate's directory, since only that crate calls them, PROJECT_SPEC, File
/// system structure.
const TEST_DIRECTORY_OWNERS: &[(&str, &str)] = &[("nya_native", "backend")];

/// The test file a source of `crates/<crate>/src/` needs, `tests/<crate>/<part>.rs`; none for a crate root or a file
/// under `bin/`.
fn test_mirror(path: &str) -> Option<String> {
    let (crate_name, part) = path.strip_prefix("crates/")?.split_once("/src/")?;
    if matches!(part, "lib.rs" | "main.rs") || part.starts_with("bin/") {
        return None;
    }
    let directory =
        TEST_DIRECTORY_OWNERS.iter().find(|(owned, _)| *owned == crate_name).map_or(crate_name, |(_, owner)| owner);
    Some(format!("tests/{directory}/{part}"))
}

fn test_mirror_check(path: &str, failures: &mut Failures) {
    if let Some(mirror) = test_mirror(path)
        && !Path::new(&mirror).exists()
    {
        failures.push("structure", path, format!("has no {mirror}"));
    }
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

fn disallowed_exempt(path: &str) -> bool {
    DISALLOWED_EXEMPT.contains(&path) || path.ends_with("/build.rs") || path == "build.rs"
}

/// The lines of `text` lifting a disallowed list.
fn disallowed_allow_lines(text: &str) -> Result<Vec<usize>, String> {
    let file = syn::parse_file(text).map_err(|error| format!("does not parse: {error}"))?;
    let mut allows = DisallowedAllows::default();
    allows.visit_file(&file);
    Ok(allows.lines)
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

/// `=<major>.<minor>.<patch>`, a pre-release or build suffix allowed.
fn version_is_exact(version: &str) -> bool {
    let Some(version) = version.strip_prefix('=') else { return false };
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The one crate that may name LLVM's crates, so an LLVM upgrade edits it alone, COMPILER_SPEC, Source layout.
const LLVM_CRATE_DIRECTORY: &str = "crates/nya_native/";
const LLVM_CRATES: &[&str] = &["inkwell", "llvm_sys"];

fn llvm_crate(name: &str) -> bool {
    LLVM_CRATES.contains(&name.replace('-', "_").as_str())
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
        let exact = match dependency {
            toml::Value::String(version) => version_is_exact(version),
            toml::Value::Table(fields) => match fields.get("version").and_then(toml::Value::as_str) {
                Some(version) => version_is_exact(version),
                None => {
                    fields.get("workspace").and_then(toml::Value::as_bool) == Some(true) || fields.contains_key("path")
                }
            },
            _ => false,
        };
        if !exact {
            failures.push("structure", path, format!("pins {name} without an exact =<major>.<minor>.<patch> version"));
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
    let targets = manifest.get("target").and_then(toml::Value::as_table).into_iter().flat_map(toml::Table::values);
    let owners = [Some(manifest), workspace].into_iter().flatten().chain(targets.filter_map(toml::Value::as_table));
    for owner in owners {
        let pins = workspace.is_some_and(|workspace| std::ptr::eq(owner, workspace));
        for table in DEPENDENCY_TABLES.iter().filter_map(|key| owner.get(*key).and_then(toml::Value::as_table)) {
            dependency_table_check(path, table, failures);
            if !path.starts_with(LLVM_CRATE_DIRECTORY) {
                // The workspace's table only pins a version, but a name it gives an LLVM crate would hide that crate
                // from the check of each `workspace = true` entry and source.
                for name in llvm_dependencies(table).filter(|name| !pins || !llvm_crate(name)) {
                    failures.push("structure", path, format!("depends on {name}, an LLVM crate of crates/nya_native"));
                }
            }
        }
    }
}

/// `structure` fails a source of `crates/` without its `tests/<crate>/<part>.rs`, an `allow` of a disallowed list
/// outside the exempt files, a source or `Cargo.toml` naming an LLVM crate outside `crates/nya_native`, and a
/// dependency of any `Cargo.toml` without an exact `=` version.
fn structure_run(arguments: &[String]) -> Result<(), Failures> {
    if let Some(argument) = arguments.first() {
        return Err(Failures::one("xtask", "structure", format!("unknown argument {argument}")));
    }
    let mut files = Vec::new();
    files_collect(Path::new("."), &mut files)?;
    let mut failures = Failures::default();
    for file in &files {
        let path = file.strip_prefix(".").unwrap_or(file).to_string_lossy().replace('\\', "/");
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

// -------------------------------------------------------------------------------------------------------------- main

/// `commands` prints the name of every command, one a line.
fn commands_run(arguments: &[String]) -> Result<(), Failures> {
    if let Some(argument) = arguments.first() {
        return Err(Failures::one("xtask", "commands", format!("unknown argument {argument}")));
    }
    COMMANDS.iter().for_each(|(name, _)| trace::line_print(name));
    Ok(())
}

fn usage() -> String {
    let names: Vec<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
    format!("usage: cargo xtask {}", names.join("|"))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((name, rest)) = arguments.split_first() else {
        return failures_report(Failures::one("xtask", "arguments", usage()));
    };
    let Some((_, run)) = COMMANDS.iter().find(|(command, _)| command == name) else {
        return failures_report(Failures::one("xtask", name, format!("is no command, {}", usage())));
    };
    run(rest).unwrap_or_else(failures_report)
}

fn failures_report(failures: Failures) -> ExitCode {
    let text: String = failures.lines.iter().map(|line| format!("{line}\n")).collect();
    // A closed stdout leaves only the exit code to report with.
    let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes());
    ExitCode::FAILURE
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
        FrozenGate { tests, budgets: text.parse().expect("the hashes parse") }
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

    #[test]
    fn row_budget_fails_a_row_without_an_integer_budget() {
        let rows: toml::Table = "[lex]\ninstructions = 5\n[parse]\nbench = \"x\"\n[load]\ninstructions = \"5\"\n"
            .parse()
            .expect("the rows parse");
        let mut failures = Failures::default();
        assert_eq!(row_budget("lex", &rows["lex"], &mut failures), Some(5));
        assert_eq!(row_budget("parse", &rows["parse"], &mut failures), None);
        assert_eq!(row_budget("load", &rows["load"], &mut failures), None);
        assert_eq!(
            failures.lines,
            ["ci: FAIL bench parse has no instructions budget", "ci: FAIL bench load has no instructions budget"]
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
            "crates/harness/src/log.rs",
            "benches/compile_frontend_ir.rs",
            "benches/hot_reload_ir.rs",
            "crates/nya_native/build.rs",
            "build.rs",
        ] {
            assert!(disallowed_exempt(exempt), "{exempt}");
        }
        for checked in ["crates/harness/src/trace.rs", "crates/cli/src/lib.rs", "benches/inputs.rs", "rebuild.rs"] {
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
