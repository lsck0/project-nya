//! The tooling `./ci` calls, `cargo xtask <command>`, outside the line budget. Every failure is one line,
//! `ci: FAIL <step> <path or test> <message>`, and a command with failures exits 1.

use std::fmt::Display;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use syn::spanned::Spanned;

const REQUIREMENTS_PATH: &str = "tests/requirements.toml";
const BUDGETS_PATH: &str = "benches/budgets.toml";
const PROJECT_SPEC_PATH: &str = "docs/PROJECT_SPEC.md";

type CommandRun = fn(&[String]) -> Result<(), Failures>;

const COMMANDS: &[(&str, CommandRun)] = &[("commands", commands_print), ("hash", hash_run)];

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
    let table = toml_parse(REQUIREMENTS_PATH, &file_read(REQUIREMENTS_PATH)?)?;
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
    failures.into_result()?;
    tests.sort_by(|left, right| left.id.cmp(&right.id));
    tests.dedup_by(|left, right| left.id == right.id);
    Ok(tests)
}

// -------------------------------------------------------------------------------------------------------------- hash

/// The xxh3-128 of a function item's tokens: its source text re-lexed, so comments and whitespace drop out and doc
/// comments stay as attributes.
fn item_tokens_hash(text: &str, item: &syn::ItemFn) -> Result<String, String> {
    let tokens =
        text[item.span().byte_range()].parse::<proc_macro2::TokenStream>().map_err(|error| error.to_string())?;
    Ok(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(tokens.to_string().as_bytes())))
}

fn test_hash(test: &ListedTest) -> Result<String, Failures> {
    let text = file_read(&test.path)?;
    let file = syn::parse_file(&text).map_err(|error| Failures::one("frozen", &test.id, error))?;
    file.items
        .iter()
        .find_map(|item| match item {
            syn::Item::Fn(function) if function.sig.ident == test.function => Some(function),
            _ => None,
        })
        .ok_or_else(|| Failures::one("frozen", &test.id, "the listed test function does not exist"))
        .and_then(|function| {
            item_tokens_hash(&text, function).map_err(|error| Failures::one("frozen", &test.id, error))
        })
}

fn budgets_gate_hash(budgets: &toml::Table, phase: &str, id: &str) -> Option<String> {
    budgets.get("gate")?.get(phase)?.get("tests")?.get(id)?.as_str().map(str::to_owned)
}

fn git_output(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A dated Decisions entry the working tree adds over `HEAD` that names the test's function.
fn decision_names(function: &str) -> bool {
    let Some(diff) = git_output(&["diff", "HEAD", "--", PROJECT_SPEC_PATH]) else {
        return false;
    };
    diff.lines().any(|line| {
        let added = line.strip_prefix("+- ").unwrap_or_default();
        added.len() > "YYYY-MM-DD".len()
            && added.as_bytes()[..4].iter().all(u8::is_ascii_digit)
            && added.contains(function)
    })
}

fn hash_check(tests: &[ListedTest]) -> Result<(), Failures> {
    let budgets = toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)?;
    let budgets_head = git_output(&["show", &format!("HEAD:{BUDGETS_PATH}")])
        .and_then(|text| text.parse::<toml::Table>().ok())
        .unwrap_or_default();
    let mut failures = Failures::default();
    for test in tests {
        let current = match test_hash(test) {
            Ok(current) => current,
            Err(test_failures) => {
                failures.lines.extend(test_failures.lines);
                continue;
            }
        };
        let Some(stored) = budgets_gate_hash(&budgets, &test.phase, &test.id) else {
            failures.push(
                "frozen",
                &test.id,
                format!("has no hash under [gate.{}.tests] in {BUDGETS_PATH}", test.phase),
            );
            continue;
        };
        if current != stored {
            failures.push("frozen", &test.id, "changed: a gate test changes only with a dated decision");
            continue;
        }
        let stored_head = budgets_gate_hash(&budgets_head, &test.phase, &test.id);
        if stored_head.is_some_and(|head| head != stored) && !decision_names(&test.function) {
            failures.push("frozen", &test.id, "rehashed without a dated Decisions entry naming it");
        }
    }
    failures.into_result()
}

/// Sets `"<id>" = "<hash>"` under `[gate.<phase>.tests]`, keeping every other line of the file as written.
fn budgets_text_hash_set(text: &str, phase: &str, id: &str, hash: &str) -> String {
    let header = format!("[gate.{phase}.tests]");
    let key = format!("\"{id}\" =");
    let entry = format!("\"{id}\" = \"{hash}\"");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let Some(header_index) = lines.iter().position(|line| line.trim() == header) else {
        if lines.last().is_some_and(|line| !line.is_empty()) {
            lines.push(String::new());
        }
        lines.push(header);
        lines.push(entry);
        return lines.join("\n") + "\n";
    };
    let section_end = lines[header_index + 1..]
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .map_or(lines.len(), |offset| header_index + 1 + offset);
    match lines[header_index + 1..section_end].iter().position(|line| line.trim_start().starts_with(&key)) {
        Some(offset) => lines[header_index + 1 + offset] = entry,
        None => lines.insert(header_index + 1, entry),
    }
    lines.join("\n") + "\n"
}

fn hash_write(tests: &[ListedTest]) -> Result<(), Failures> {
    let mut text = if Path::new(BUDGETS_PATH).exists() { file_read(BUDGETS_PATH)? } else { String::new() };
    for test in tests {
        text = budgets_text_hash_set(&text, &test.phase, &test.id, &test_hash(test)?);
    }
    fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("frozen", BUDGETS_PATH, error))
}

/// `hash` prints each listed test's hash, `hash --check` compares them with the frozen ones in
/// `benches/budgets.toml`, `hash --write` stores them there.
fn hash_run(arguments: &[String]) -> Result<(), Failures> {
    let tests = requirements_listed_tests()?;
    match arguments.first().map(String::as_str) {
        None => {
            for test in &tests {
                let hash = test_hash(test)?;
                let id = &test.id;
                let mut stdout = std::io::stdout().lock();
                std::io::Write::write_all(&mut stdout, format!("\"{id}\" = \"{hash}\"\n").as_bytes())
                    .map_err(|error| Failures::one("hash", "stdout", error))?;
            }
            Ok(())
        }
        Some("--check") if tests.is_empty() => Ok(()),
        Some("--check") => hash_check(&tests),
        Some("--write") => hash_write(&tests),
        Some(other) => Err(Failures::one("xtask", "hash", format!("unknown argument {other}"))),
    }
}

// ---------------------------------------------------------------------------------------------------------- commands

fn commands_print(_arguments: &[String]) -> Result<(), Failures> {
    let names: String = COMMANDS.iter().map(|(name, _)| format!("{name}\n")).collect();
    std::io::Write::write_all(&mut std::io::stdout().lock(), names.as_bytes())
        .map_err(|error| Failures::one("xtask", "stdout", error))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((name, rest)) = arguments.split_first() else {
        return failures_report(Failures::one("xtask", "arguments", "usage: cargo xtask <command>, see commands"));
    };
    let Some((_, run)) = COMMANDS.iter().find(|(command, _)| command == name) else {
        return failures_report(Failures::one("xtask", name, "is no command, see cargo xtask commands"));
    };
    match run(rest) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failures) => failures_report(failures),
    }
}

fn failures_report(failures: Failures) -> ExitCode {
    let text: String = failures.lines.iter().map(|line| format!("{line}\n")).collect();
    // A closed stdout leaves only the exit code to report with.
    let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes());
    ExitCode::FAILURE
}
