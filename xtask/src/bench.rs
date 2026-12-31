//! `cargo xtask bench`: the rows of `benches/budgets.toml` measured and held to their budgets, COMPILER_SPEC, Benchmarks
//! and budgets. `bench_run` runs these steps:
//!
//! 1. `runner_build` and `benches_build` build gungraun's runner and the benches of every row.
//! 2. `BenchRun::rows_time` takes the wall times.
//! 3. `BenchRun::rows_count` counts the instructions, `counts::counts_measure`.
//! 4. `BenchRun::row_judge` holds each row to its budget.
//! 5. Under `--check`, `budgets_text_set` writes the budgets that change.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use harness::sim::{Platform, wall_time_clause_runs};

use crate::counts::{Counts, bench_id, counts_measure};
use crate::{
    BUDGETS_PATH, Failures, TODO_PATH, arguments_end, cargo_stdout, file_read, phase_index, section_value_set,
    stdout_write, target_directory, toml_parse,
};

/// The tables of `benches/budgets.toml` whose rows name a bench: the stages and the benches beside them.
const BENCH_TABLES: &[&str] = &["stage", "bench"];
/// The package whose `benches/` hold every bench, the directory of gungraun's summaries.
pub const BENCH_PACKAGE: &str = "nya-tests";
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
pub fn bench_run(arguments: &[String]) -> Result<(), Failures> {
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

fn todo_phase_read() -> Result<String, Failures> {
    file_read(TODO_PATH)?
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix("phase:").map(|phase| phase.trim().to_owned()))
        .ok_or_else(|| Failures::one("bench", TODO_PATH, "has no phase in its header"))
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
pub struct RowBench {
    pub file: String,
    pub input: String,
}

impl RowBench {
    pub fn parse(bench: &str) -> Option<Self> {
        let (file, input) = bench.split_once("::")?;
        let valid = |name: &str| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        (valid(file) && valid(input)).then(|| Self { file: file.to_owned(), input: input.to_owned() })
    }

    fn wall_path(&self) -> String {
        format!("benches/{}.rs", self.file)
    }

    pub fn gate_bench(&self) -> String {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use harness::sim::{Faults, Seed, SimulatedConsole, SimulatedEnvironment};

    use crate::hash::budgets_text_hash_set;

    use super::*;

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
}
