//! The project's commands, `cargo xtask <command>`, the gate `ci` and what it calls among them, outside the line
//! budget.
//!
//! `main` hands the command line to `commands::command_line_run`, whose table names every command. Every failure is one
//! line, `ci: FAIL <step> <path or test> <message>`, and a command with failures exits 1.
//!
//! Each command has a module of its own. This file holds what they share: `Failures`, the files and the listed tests that
//! several of them read, and how they run cargo.

use std::fmt::Display;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

// A dependency only so `Cargo.lock` pins the runner `bench` builds into the target directory.
use gungraun_runner as _;

mod archives;
mod bench;
mod change;
mod ci;
mod commands;
mod commits;
mod counts;
mod documents;
mod failed_tests;
mod fuzz_smoke;
mod hash;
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
mod structure;
mod style;
mod traceability;
mod tree_writes;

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

/// Build output, which `files_collect` passes over.
const SKIPPED_DIRECTORIES: &[&str] = &["target", "out"];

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

/// A test `tests/requirements.toml` lists: `tests/<name>.rs::<function>` or `tests/<dir>/<part>.rs::<function>`. It has
/// what a run saw of it pass, `passes::requirements_mark`, and its failure then fails a run whatever its phase.
struct ListedTest {
    id: String,
    path: String,
    function: String,
    phase: String,
    hash: Option<String>,
    slow_mark: Option<SlowMark>,
    passed: PassMark,
}

/// What of a listed test a run saw pass. A row with a mark holds the test from then on, whatever its phase. The clause of
/// wall time is measured by a release on the idle reference machine alone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
enum PassMark {
    #[default]
    Nothing,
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
/// is one. A test whose rows do not all have the same hash has none here, so that `hash --write` can still read it.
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
            if kept.hash != removed.hash {
                kept.hash = None;
            }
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
    let hash = entry.get("hash").and_then(toml::Value::as_str).map(str::to_owned);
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
        hash,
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

fn phase_index(phase: &str) -> Option<usize> {
    PHASES.iter().position(|known| *known == phase)
}

// --------------------------------------------------------------------------------------------- sections of a TOML text

/// A `[table]` or `[[array]]` header line of bare dotted keys, so no line of a multi-line array is one.
fn table_header_is(line: &str) -> bool {
    let line = line.split_once(" #").map_or(line, |(header, _comment)| header).trim();
    let array_keys = line.strip_prefix("[[").and_then(|rest| rest.strip_suffix("]]"));
    let table_keys = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']'));
    let Some(keys) = array_keys.or(table_keys) else { return false };
    !keys.is_empty() && keys.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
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

// --------------------------------------------------------------------------------------------------------------- cargo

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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn table_header_is_takes_only_bare_key_headers() {
        for header in ["[stage.lex]", "  [scaling.salsa]  ", "[[stage.lex.extra]]", "[tools] # pinned"] {
            assert!(table_header_is(header), "{header}");
        }
        for line in ["    [\"a\", \"b\"],", "[\"c\"]", "[]", "[1, 2]", "instructions = 3", "[stage lex]"] {
            assert!(!table_header_is(line), "{line}");
        }
    }
}
