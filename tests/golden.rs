//! The golden language document, `tests/golden/language.md`: every case of `TODO.md`'s current phase and earlier
//! runs and compares exactly, the cases of later phases are counted, PROJECT_SPEC, Decisions, 2026-12-22, the golden
//! document. A run case spawns `NYA_BIN`, so this target is the full tier.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{
    Console, Faults, FileSystem, Platform, ProcessCommand, Processes, RealConsole, RealFileSystem, RealProcesses, Seed,
    SimulatedConsole, SimulatedEnvironment,
};
use serde_json::Value;

const DOCUMENT_PATH: &str = "tests/golden/language.md";
const TODO_PATH: &str = "TODO.md";
const STD_DIRECTORY: &str = "std";
const PHASES: [&str; 15] =
    ["P0", "P1a", "P1b", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10", "P11", "P12", "P13"];
const SOURCE_LANGUAGES: [&str; 3] = ["nya", "nc", "c"];
const SEVERITIES: [&str; 3] = ["error", "warning", "note"];
const FENCE: &str = "```";
const METADATA_PREFIX: &str = "<!-- case: ";
const METADATA_SUFFIX: &str = " -->";
const MAIN_PATH: &str = "main.nl";
/// Where the simulated platform holds the case's files and std, `NYA_STD` naming the latter.
const PROJECT_DIRECTORY: &str = "/project";
const SIMULATED_STD_PATH: &str = "/toolchain/std";
const SEED: Seed = Seed(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Run,
    Check,
    Error,
    Build,
    Command,
}

impl Kind {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "run" => Some(Self::Run),
            "check" => Some(Self::Check),
            "error" => Some(Self::Error),
            "build" => Some(Self::Build),
            "command" => Some(Self::Command),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct SourceFile {
    path: String,
    text: String,
}

/// A `- <severity> [<code>] [<file>:<line>:<column>] [<message>]` line; a part left out is not compared.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct DiagnosticLine {
    severity: String,
    code: Option<String>,
    location: Option<String>,
    message: Option<String>,
}

impl DiagnosticLine {
    /// The line in the document's form, with only the parts `shape` names.
    fn render(&self, shape: &DiagnosticLine) -> String {
        let mut words = vec![self.severity.clone()];
        let parts = [(&shape.code, &self.code), (&shape.location, &self.location), (&shape.message, &self.message)];
        for (wanted, value) in parts {
            if wanted.is_some() {
                words.push(value.clone().unwrap_or_else(|| "<none>".to_owned()));
            }
        }
        words.join(" ")
    }

    fn render_whole(&self) -> String {
        self.render(&DiagnosticLine {
            severity: String::new(),
            code: self.code.clone(),
            location: self.location.clone(),
            message: self.message.clone(),
        })
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Expected {
    /// The words after `nya`.
    command: Option<Vec<String>>,
    exit: u8,
    stdout: Option<String>,
    stderr: Option<String>,
    artifacts: Option<Vec<String>>,
    diagnostics: Option<Vec<DiagnosticLine>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Case {
    id: String,
    requires: Vec<String>,
    phase: usize,
    kind: Kind,
    files: Vec<SourceFile>,
    expected: Expected,
    /// The metadata line's number, from 1.
    line: usize,
}

#[derive(PartialEq, Eq, Debug)]
struct ParseError {
    line: usize,
    message: String,
}

fn parse_error<T>(line: usize, message: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError { line, message: message.into() })
}

fn phase_index(name: &str) -> Option<usize> {
    PHASES.iter().position(|phase| *phase == name)
}

/// The document's cases in order; any line outside a case but a metadata line or a fence is prose.
fn document_parse(text: &str) -> Result<Vec<Case>, ParseError> {
    let lines: Vec<&str> = text.lines().collect();
    let mut cases: Vec<Case> = Vec::new();
    let mut ids = BTreeSet::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.starts_with(FENCE) {
            return parse_error(index + 1, "a block outside a case");
        }
        if !line.starts_with("<!-- case") {
            index += 1;
            continue;
        }
        let (case, next) = case_parse(&lines, index)?;
        if !ids.insert(case.id.clone()) {
            return parse_error(index + 1, format!("the case id {} is used twice", case.id));
        }
        cases.push(case);
        index = next;
    }
    Ok(cases)
}

/// `<!-- case: <id> | requires: R-001, R-002 | phase: P1a | kind: run -->`.
fn metadata_parse(line: &str, number: usize) -> Result<(String, Vec<String>, usize, Kind), ParseError> {
    let Some(inner) = line.strip_prefix(METADATA_PREFIX).and_then(|rest| rest.strip_suffix(METADATA_SUFFIX)) else {
        return parse_error(
            number,
            "a metadata line is `<!-- case: <id> | requires: ... | phase: ... | kind: ... -->`",
        );
    };
    let fields: Vec<&str> = inner.split(" | ").collect();
    let [id, requires, phase, kind] = fields[..] else {
        return parse_error(number, "a metadata line has four fields");
    };
    let id_valid = !id.is_empty()
        && id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && id.as_bytes()[0].is_ascii_lowercase();
    if !id_valid {
        return parse_error(number, format!("the case id `{id}` is not snake_case"));
    }
    let Some(requires) = requires.strip_prefix("requires: ") else {
        return parse_error(number, "the second field is `requires: R-NNN, ...`");
    };
    let requires: Vec<String> = requires.split(", ").map(str::to_owned).collect();
    for requirement in &requires {
        let digits = requirement.strip_prefix("R-").unwrap_or("");
        if digits.len() != 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return parse_error(number, format!("`{requirement}` is no requirement id R-NNN"));
        }
    }
    let Some(phase) = phase.strip_prefix("phase: ").and_then(phase_index) else {
        return parse_error(number, format!("`{phase}` names no phase of the Plan"));
    };
    let Some(kind) = kind.strip_prefix("kind: ").and_then(Kind::parse) else {
        return parse_error(number, format!("`{kind}` is no kind of run, check, error, build and command"));
    };
    Ok((id.to_owned(), requires, phase, kind))
}

/// One case from its metadata line at `start`: its source blocks, then its expected block; returns the line after it.
fn case_parse(lines: &[&str], start: usize) -> Result<(Case, usize), ParseError> {
    let (id, requires, phase, kind) = metadata_parse(lines[start], start + 1)?;
    let mut files: Vec<SourceFile> = Vec::new();
    let mut index = start + 1;
    loop {
        while index < lines.len() && lines[index].trim().is_empty() {
            index += 1;
        }
        let Some(fence) = lines.get(index).and_then(|line| line.strip_prefix(FENCE)) else {
            return parse_error(index.min(lines.len()) + 1, format!("the case {id} ends without an expected block"));
        };
        let opening = index + 1;
        let close = lines[index + 1..].iter().position(|line| *line == FENCE).map(|offset| index + 1 + offset);
        let Some(close) = close else {
            return parse_error(opening, "a block is never closed");
        };
        let body = &lines[index + 1..close];
        index = close + 1;
        if fence == "expected" {
            if files.is_empty() {
                return parse_error(opening, format!("the case {id} has no source block before its expected block"));
            }
            let expected = expected_parse(body, opening + 1, kind)?;
            let case = Case { id, requires, phase, kind, files, expected, line: start + 1 };
            return Ok((case, index));
        }
        let (language, path) = fence.split_once(" path=").unwrap_or((fence, ""));
        if !SOURCE_LANGUAGES.contains(&language) {
            return parse_error(opening, format!("`{fence}` is no source block of nya, nc or c"));
        }
        let path_valid = !path.is_empty()
            && !path.starts_with('/')
            && !path.contains(' ')
            && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
        if !path_valid {
            return parse_error(opening, format!("`{path}` is no relative path under the project"));
        }
        if files.iter().any(|file| file.path == path) {
            return parse_error(opening, format!("the case {id} holds {path} twice"));
        }
        let mut text = body.join("\n");
        text.push('\n');
        files.push(SourceFile { path: path.to_owned(), text });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Stdout,
    Stderr,
    Artifacts,
    Diagnostics,
}

/// The expected block's lines, the first at `first_line`.
fn expected_parse(body: &[&str], first_line: usize, kind: Kind) -> Result<Expected, ParseError> {
    let mut expected = Expected::default();
    let mut exit = None;
    let mut section = Section::None;
    let mut seen = BTreeSet::new();
    for (offset, line) in body.iter().enumerate() {
        let number = first_line + offset;
        if let Some(text) = line.strip_prefix('|') {
            let Some(text) = text.strip_prefix(' ').or_else(|| text.is_empty().then_some("")) else {
                return parse_error(number, "an output line is `| <text>`, or `|` for an empty one");
            };
            match section {
                Section::Stdout => push_line(&mut expected.stdout, text),
                Section::Stderr => push_line(&mut expected.stderr, text),
                Section::Artifacts => expected.artifacts.get_or_insert_with(Vec::new).push(text.to_owned()),
                _ => return parse_error(number, "a `| ` line outside stdout, stderr and artifacts"),
            }
            continue;
        }
        if let Some(text) = line.strip_prefix("- ") {
            if section != Section::Diagnostics {
                return parse_error(number, "a `- ` line outside diagnostics");
            }
            let diagnostic = diagnostic_line_parse(text, number)?;
            expected.diagnostics.get_or_insert_with(Vec::new).push(diagnostic);
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return parse_error(number, format!("`{line}` is no line of an expected block"));
        };
        if !seen.insert(key.to_owned()) {
            return parse_error(number, format!("`{key}` is given twice"));
        }
        let value = value.trim_start();
        section = Section::None;
        match key {
            "command" => {
                let words = words_split(value).map_err(|message| ParseError { line: number, message })?;
                let Some(("nya", arguments)) = words.split_first().map(|(first, rest)| (first.as_str(), rest)) else {
                    return parse_error(number, "a command is `command: nya <arguments>`");
                };
                expected.command = Some(arguments.to_vec());
            }
            "exit" => match value.parse::<u8>() {
                Ok(code) => exit = Some(code),
                Err(_) => return parse_error(number, format!("`{value}` is no exit code 0 to 255")),
            },
            "stdout" | "stderr" | "artifacts" | "diagnostics" if !value.is_empty() => {
                return parse_error(number, format!("`{key}:` takes its lines below it"));
            }
            "stdout" => {
                section = Section::Stdout;
                expected.stdout = Some(String::new());
            }
            "stderr" => {
                section = Section::Stderr;
                expected.stderr = Some(String::new());
            }
            "artifacts" => {
                section = Section::Artifacts;
                expected.artifacts = Some(Vec::new());
            }
            "diagnostics" => {
                section = Section::Diagnostics;
                expected.diagnostics = Some(Vec::new());
            }
            _ => return parse_error(number, format!("`{key}` is no field of an expected block")),
        }
    }
    let Some(exit) = exit else {
        return parse_error(first_line.saturating_sub(1), "an expected block names its `exit:`");
    };
    expected.exit = exit;
    match (kind, &expected.command) {
        (Kind::Command, None) => return parse_error(first_line.saturating_sub(1), "a command case names its command"),
        (Kind::Run | Kind::Check | Kind::Error, Some(_)) => {
            return parse_error(first_line.saturating_sub(1), "only a command or build case names a command");
        }
        _ => {}
    }
    Ok(expected)
}

fn push_line(output: &mut Option<String>, text: &str) {
    let output = output.get_or_insert_with(String::new);
    output.push_str(text);
    output.push('\n');
}

/// Splits a command line into words at spaces, a `'...'` or `"..."` word keeping its spaces.
fn words_split(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote = None;
    for character in line.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => word.push(character),
            (None, '\'' | '"') => {
                quote = Some(character);
                in_word = true;
            }
            (None, ' ') => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (None, _) => {
                word.push(character);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return Err("a quote is never closed".to_owned());
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

fn is_code(word: &str) -> bool {
    let bytes = word.as_bytes();
    bytes.len() == 5 && bytes[0].is_ascii_uppercase() && bytes[1..].iter().all(u8::is_ascii_digit)
}

fn is_location(word: &str) -> bool {
    let mut parts = word.rsplitn(3, ':');
    let column = parts.next().unwrap_or("");
    let line = parts.next().unwrap_or("");
    let file = parts.next().unwrap_or("");
    let number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    !file.is_empty() && number(line) && number(column)
}

fn diagnostic_line_parse(text: &str, number: usize) -> Result<DiagnosticLine, ParseError> {
    let (severity, mut rest) = text.split_once(' ').unwrap_or((text, ""));
    if !SEVERITIES.contains(&severity) {
        return parse_error(number, format!("`{severity}` is no severity of error, warning and note"));
    }
    let mut diagnostic = DiagnosticLine { severity: severity.to_owned(), ..DiagnosticLine::default() };
    let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
    if is_code(word) {
        diagnostic.code = Some(word.to_owned());
        rest = after;
    }
    let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
    if is_location(word) {
        diagnostic.location = Some(word.to_owned());
        rest = after;
    }
    if !rest.is_empty() {
        diagnostic.message = Some(rest.to_owned());
    }
    Ok(diagnostic)
}

// ---------------------------------------------------------------------------------------------------------- running

/// What a case's command gave.
#[derive(Default, Debug)]
struct Observed {
    exit: Option<u8>,
    stdout: String,
    stderr: String,
    diagnostics: Vec<DiagnosticLine>,
    /// The listed artifacts that exist.
    artifacts: Vec<String>,
}

/// One `golden: FAIL <case> <field> expected <x> got <y>` line per field that differs.
fn compare(case: &Case, observed: &Observed) -> Vec<String> {
    let mut failures = Vec::new();
    let mut fail = |field: &str, expected: String, got: String| {
        failures.push(format!("golden: FAIL {} {field} expected {expected} got {got}", case.id));
    };
    let exit = observed.exit.map_or_else(|| "a signal".to_owned(), |code| code.to_string());
    if observed.exit != Some(case.expected.exit) {
        fail("exit", case.expected.exit.to_string(), exit);
    }
    if let Some(stdout) = &case.expected.stdout
        && *stdout != observed.stdout
    {
        fail("stdout", format!("{stdout:?}"), format!("{:?}", observed.stdout));
    }
    if let Some(stderr) = &case.expected.stderr
        && *stderr != observed.stderr
    {
        fail("stderr", format!("{stderr:?}"), format!("{:?}", observed.stderr));
    }
    if let Some(artifacts) = &case.expected.artifacts
        && *artifacts != observed.artifacts
    {
        fail("artifacts", format!("{artifacts:?}"), format!("{:?}", observed.artifacts));
    }
    if let Some(expected) = &case.expected.diagnostics {
        let wanted: Vec<String> = expected.iter().map(|line| line.render(line)).collect();
        let got: Vec<String> = observed
            .diagnostics
            .iter()
            .enumerate()
            .map(|(index, line)| expected.get(index).map_or_else(|| line.render_whole(), |shape| line.render(shape)))
            .collect();
        if wanted != got {
            fail("diagnostics", format!("{wanted:?}"), format!("{got:?}"));
        }
    }
    failures
}

/// The arguments with `-format json` added before any `--`, unless they name a format.
fn json_arguments(mut arguments: Vec<String>) -> Vec<String> {
    let end = arguments.iter().position(|word| word == "--").unwrap_or(arguments.len());
    if !arguments[..end].iter().any(|word| word == "-format" || word == "-/format") {
        arguments.splice(end..end, ["-format".to_owned(), "json".to_owned()]);
    }
    arguments
}

/// Reads `-format json` lines: `output` events into stdout and stderr, `diagnostic` events into the diagnostics, a
/// line that is no event into stdout as it stands.
fn events_read(output: &[u8], project: &str, observed: &mut Observed) {
    for line in String::from_utf8_lossy(output).lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            observed.stdout.push_str(line);
            observed.stdout.push('\n');
            continue;
        };
        match event["event"].as_str() {
            Some("output") => {
                let text = event["text"].as_str().unwrap_or("");
                match event["stream"].as_str() {
                    Some("stderr") => observed.stderr.push_str(text),
                    _ => observed.stdout.push_str(text),
                }
            }
            Some("diagnostic") => observed.diagnostics.push(diagnostic_from_event(&event, project)),
            _ => {}
        }
    }
}

fn diagnostic_from_event(event: &Value, project: &str) -> DiagnosticLine {
    let spans = event["spans"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let primary = spans.iter().find(|span| span["primary"] == true).or_else(|| spans.first());
    let location = primary.and_then(|span| {
        let file = span["file"].as_str()?;
        let file = file.strip_prefix(project).map_or(file, |relative| relative.trim_start_matches('/'));
        Some(format!("{file}:{}:{}", span["line"].as_u64()?, span["column"].as_u64()?))
    });
    DiagnosticLine {
        severity: event["severity"].as_str().unwrap_or("").to_owned(),
        code: event["code"].as_str().map(str::to_owned),
        location,
        message: event["message"].as_str().map(str::to_owned),
    }
}

/// The checkout's `std/`, every file under it with its path relative to it.
fn std_files_read() -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let files = RealFileSystem::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(STD_DIRECTORY);
    let mut pending = vec![root.clone()];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        let entries = files.read_dir(&directory).map_err(|error| format!("{}: {error}", directory.display()))?;
        for path in entries {
            match files.read(&path) {
                Ok(bytes) => {
                    let relative = path.strip_prefix(&root).map_err(|error| error.to_string())?.to_path_buf();
                    found.push((relative, bytes));
                }
                Err(_) => pending.push(path),
            }
        }
    }
    Ok(found)
}

/// Runs `arguments` through `cli::run` on a simulated platform holding the case's files under `/project` and std.
fn simulated_run(case: &Case, standard: &[(PathBuf, Vec<u8>)], arguments: &[String], json: bool) -> Observed {
    let console = Arc::new(SimulatedConsole::new());
    let environment =
        SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), SIMULATED_STD_PATH.to_owned())], 1);
    let platform = Platform {
        console: console.clone(),
        environment: Arc::new(environment),
        ..Platform::simulated(SEED, Faults::NONE)
    };
    let mut observed = Observed::default();
    let writes = standard
        .iter()
        .map(|(path, bytes)| (Path::new(SIMULATED_STD_PATH).join(path), bytes.as_slice()))
        .chain(case.files.iter().map(|file| (Path::new(PROJECT_DIRECTORY).join(&file.path), file.text.as_bytes())));
    for (path, bytes) in writes {
        if let Err(error) = platform.files.write(&path, bytes) {
            observed.stderr = format!("the simulated file system does not write {}: {error}", path.display());
            return observed;
        }
    }
    observed.exit = Some(cli::run(arguments, &platform));
    if json {
        events_read(&console.output(), PROJECT_DIRECTORY, &mut observed);
    } else {
        observed.stdout = String::from_utf8_lossy(&console.output()).into_owned();
    }
    observed.stderr.push_str(&String::from_utf8_lossy(&console.error()));
    for artifact in case.expected.artifacts.iter().flatten() {
        if platform.files.exists(&Path::new(PROJECT_DIRECTORY).join(artifact)) {
            observed.artifacts.push(artifact.clone());
        }
    }
    observed
}

/// Removes every file under `directory`, so a case's directory holds only its files.
fn files_clear(files: &RealFileSystem, directory: &Path) {
    let Ok(entries) = files.read_dir(directory) else { return };
    for path in entries {
        if files.remove_file(&path).is_err() {
            files_clear(files, &path);
        }
    }
}

/// `$NYA_BIN run [main.nl] -format json` in `target/tmp/golden/<case>`, holding the case's files, std from the checkout.
fn native_run(case: &Case, nya: &Path) -> Observed {
    let files = RealFileSystem::new();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden").join(&case.id);
    let mut observed = Observed::default();
    files_clear(&files, &directory);
    for file in &case.files {
        if let Err(error) = files.write(&directory.join(&file.path), file.text.as_bytes()) {
            observed.stderr = format!("{} does not write: {error}", directory.join(&file.path).display());
            return observed;
        }
    }
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join(STD_DIRECTORY);
    let command = ProcessCommand {
        program: nya.to_path_buf(),
        arguments: json_arguments(command_with_target(case, "run")),
        directory: Some(directory.clone()),
        environment: vec![("NYA_STD".to_owned(), standard.display().to_string())],
    };
    match RealProcesses::new().run(&command) {
        Ok(output) => {
            observed.exit = output.code.and_then(|code| u8::try_from(code).ok());
            events_read(&output.stdout, &directory.display().to_string(), &mut observed);
            observed.stderr.push_str(&String::from_utf8_lossy(&output.stderr));
        }
        Err(error) => observed.stderr = format!("{} does not start: {error}", nya.display()),
    }
    observed
}

/// `command` with `main.nl` when the case holds it, else with no path, the project directory.
fn command_with_target(case: &Case, command: &str) -> Vec<String> {
    let mut words = vec![command.to_owned()];
    if case.files.iter().any(|file| file.path == MAIN_PATH) {
        words.push(MAIN_PATH.to_owned());
    }
    words
}

fn case_run(case: &Case, standard: &[(PathBuf, Vec<u8>)], nya: Option<&Path>) -> Vec<String> {
    let observed = match case.kind {
        Kind::Run => match nya {
            Some(nya) => native_run(case, nya),
            None => return vec![format!("golden: FAIL {} nya_bin expected a path got unset", case.id)],
        },
        Kind::Check | Kind::Error => {
            simulated_run(case, standard, &json_arguments(command_with_target(case, "check")), true)
        }
        Kind::Build => {
            let arguments = case.expected.command.clone().unwrap_or_else(|| command_with_target(case, "build"));
            simulated_run(case, standard, &json_arguments(arguments), true)
        }
        Kind::Command => {
            let arguments = case.expected.command.clone().unwrap_or_default();
            if case.expected.diagnostics.is_some() {
                simulated_run(case, standard, &json_arguments(arguments), true)
            } else {
                simulated_run(case, standard, &arguments, false)
            }
        }
    };
    compare(case, &observed)
}

/// `TODO.md`'s `phase:` line.
fn current_phase(todo: &str) -> Option<usize> {
    todo.lines().take_while(|line| !line.is_empty()).find_map(|line| line.strip_prefix("phase: ")).and_then(phase_index)
}

fn manifest_text(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    let bytes = RealFileSystem::new().read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn document_cases() -> Vec<Case> {
    document_parse(&manifest_text(DOCUMENT_PATH))
        .unwrap_or_else(|error| panic!("golden: {DOCUMENT_PATH}:{}: {}", error.line, error.message))
}

#[test]
fn golden_document_cases_of_the_phase_pass() {
    let cases = document_cases();
    let current = current_phase(&manifest_text(TODO_PATH)).expect("TODO.md's header names a phase of the Plan");
    let standard = std_files_read().expect("std/ reads");
    let real = Platform::real();
    let nya = real.environment.variable("NYA_BIN").map(PathBuf::from);
    let console = RealConsole::new();
    let (due, waiting): (Vec<&Case>, Vec<&Case>) = cases.iter().partition(|case| case.phase <= current);
    let mut passed = 0;
    let mut failures = Vec::new();
    for case in &due {
        let case_failures = case_run(case, &standard, nya.as_deref());
        if case_failures.is_empty() {
            passed += 1;
        }
        for failure in &case_failures {
            console.output_write(format!("{failure}\n").as_bytes());
        }
        failures.extend(case_failures);
    }
    let summary = format!("golden: {} run, {passed} passed, {} waiting for a later phase\n", due.len(), waiting.len());
    console.output_write(summary.as_bytes());
    assert!(
        failures.is_empty(),
        "{} of {} golden cases of {} and earlier fail",
        due.len() - passed,
        due.len(),
        PHASES[current]
    );
}

#[test]
fn golden_document_parses_with_unique_ids_and_known_phases() {
    let cases = document_cases();
    assert!(!cases.is_empty(), "the document holds cases");
    for case in &cases {
        assert!(!case.requires.is_empty(), "{} names its requirements", case.id);
        assert!(case.phase < PHASES.len(), "{} names a phase of the Plan", case.id);
    }
}

// ------------------------------------------------------------------------------------------------- parser tests

const SAMPLE: &str = "# A sample\n\nProse with `<!-- case:` inside.\n\n## Section\n\n### Hello\n\n\
<!-- case: hello_runs | requires: R-238, R-050 | phase: P1a | kind: run -->\n\
```nya path=main.nl\nscope main;\n\nconst main := fn() {};\n```\n\
```expected\nexit: 0\nstdout:\n| hello, world\n|\nstderr:\ndiagnostics:\n```\n\n\
### A command\n\n\
<!-- case: version_runs | requires: R-010 | phase: P0 | kind: command -->\n\
```nya path=main.nl\nscope main;\n```\n```nc path=assets/data.nc\n.{ 1 }\n```\n\
```expected\ncommand: nya eval \"area(6, 7)\" -in main.nl\nexit: 1\ndiagnostics:\n- error N0001 main.nl:4:12 a message\n- warning main.nl:1:1\n- error\n```\n";

#[test]
fn parser_reads_cases_files_and_expected_fields() {
    let cases = document_parse(SAMPLE).expect("the sample parses");
    assert_eq!(cases.len(), 2);
    let hello = &cases[0];
    assert_eq!((hello.id.as_str(), hello.phase, hello.kind, hello.line), ("hello_runs", 1, Kind::Run, 9));
    assert_eq!(hello.requires, ["R-238", "R-050"]);
    assert_eq!(
        hello.files,
        [SourceFile { path: "main.nl".to_owned(), text: "scope main;\n\nconst main := fn() {};\n".to_owned() }]
    );
    assert_eq!(hello.expected.stdout.as_deref(), Some("hello, world\n\n"));
    assert_eq!((hello.expected.stderr.as_deref(), hello.expected.diagnostics.as_deref()), (Some(""), Some(&[][..])));
    assert_eq!((hello.expected.command.as_ref(), hello.expected.artifacts.as_ref()), (None, None));
    let command = &cases[1];
    assert_eq!(command.files.len(), 2);
    assert_eq!(command.files[1].path, "assets/data.nc");
    assert_eq!(
        command.expected.command.as_deref(),
        Some(&["eval".to_owned(), "area(6, 7)".to_owned(), "-in".to_owned(), "main.nl".to_owned()][..])
    );
    assert_eq!((command.expected.exit, command.expected.stdout.as_ref()), (1, None));
    let diagnostics = command.expected.diagnostics.as_deref().expect("diagnostics are listed");
    let full = DiagnosticLine {
        severity: "error".to_owned(),
        code: Some("N0001".to_owned()),
        location: Some("main.nl:4:12".to_owned()),
        message: Some("a message".to_owned()),
    };
    assert_eq!(diagnostics[0], full);
    let located = DiagnosticLine {
        severity: "warning".to_owned(),
        location: Some("main.nl:1:1".to_owned()),
        ..DiagnosticLine::default()
    };
    assert_eq!(diagnostics[1], located);
    assert_eq!(diagnostics[2], DiagnosticLine { severity: "error".to_owned(), ..DiagnosticLine::default() });
}

#[test]
fn parser_names_the_line_of_each_malformed_case() {
    let metadata = "<!-- case: a | requires: R-001 | phase: P0 | kind: run -->\n";
    let source = "```nya path=main.nl\nscope main;\n```\n";
    let cases = [
        ("<!-- case: a | requires: R-001 | phase: P0 -->\n".to_owned(), 1, "four fields"),
        ("<!-- case: A | requires: R-001 | phase: P0 | kind: run -->\n".to_owned(), 1, "snake_case"),
        ("<!-- case: a | requires: R-1 | phase: P0 | kind: run -->\n".to_owned(), 1, "R-NNN"),
        ("<!-- case: a | requires: R-001 | phase: P99 | kind: run -->\n".to_owned(), 1, "no phase"),
        ("<!-- case: a | requires: R-001 | phase: P0 | kind: walk -->\n".to_owned(), 1, "no kind"),
        (format!("{metadata}```nya path=main.nl\nscope main;\n"), 2, "never closed"),
        (format!("{metadata}{source}"), 5, "without an expected block"),
        (format!("{metadata}```expected\nexit: 0\n```\n"), 2, "no source block"),
        (format!("{metadata}```rust path=main.nl\n```\n"), 2, "no source block of"),
        (format!("{metadata}```nya path=../main.nl\n```\n"), 2, "no relative path"),
        (format!("{metadata}{source}```expected\nstdout:\n```\n"), 5, "exit"),
        (format!("{metadata}{source}```expected\nexit: 300\n```\n"), 6, "no exit code"),
        (format!("{metadata}{source}```expected\nexit: 0\nexit: 0\n```\n"), 7, "twice"),
        (format!("{metadata}{source}```expected\nexit: 0\n| text\n```\n"), 7, "outside stdout"),
        (format!("{metadata}{source}```expected\nexit: 0\ndiagnostics:\n- fatal main.nl:1:1\n```\n"), 8, "no severity"),
        (format!("{metadata}{source}```expected\nexit: 0\ncommand: nya check\n```\n"), 5, "only a command"),
        (format!("{metadata}{source}```expected\nexit: 0\ntime: 3\n```\n"), 7, "no field"),
        (source.to_owned(), 1, "outside a case"),
        (
            format!("{metadata}{source}```expected\nexit: 0\n```\n{metadata}{source}```expected\nexit: 0\n```\n"),
            8,
            "twice",
        ),
    ];
    for (text, line, fragment) in cases {
        let error = document_parse(&text).expect_err(&text);
        assert_eq!(error.line, line, "{text}: {}", error.message);
        assert!(error.message.contains(fragment), "{text}: {}", error.message);
    }
}

#[test]
fn compare_names_each_field_and_only_the_named_parts_of_a_diagnostic() {
    let mut case = document_parse(SAMPLE).expect("the sample parses").remove(1);
    case.expected.stdout = Some("hello\n".to_owned());
    let diagnostic = |code: &str, location: &str, message: &str| DiagnosticLine {
        severity: "error".to_owned(),
        code: Some(code.to_owned()),
        location: Some(location.to_owned()),
        message: Some(message.to_owned()),
    };
    let observed = Observed {
        exit: Some(1),
        stdout: "hello\n".to_owned(),
        diagnostics: vec![
            diagnostic("N0001", "main.nl:4:12", "a message"),
            DiagnosticLine {
                severity: "warning".to_owned(),
                code: Some("N0300".to_owned()),
                location: Some("main.nl:1:1".to_owned()),
                message: Some("unused".to_owned()),
            },
            diagnostic("N0002", "main.nl:9:9", "anything"),
        ],
        ..Observed::default()
    };
    assert_eq!(compare(&case, &observed), Vec::<String>::new(), "unnamed parts are not compared");
    let observed = Observed { exit: Some(0), stdout: "bye\n".to_owned(), ..observed };
    let failures = compare(&case, &observed);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert_eq!(failures[0], "golden: FAIL version_runs exit expected 1 got 0");
    assert!(
        failures[1].starts_with("golden: FAIL version_runs stdout expected \"hello\\n\" got \"bye\\n\""),
        "{failures:?}"
    );
    let observed = Observed { exit: Some(1), stdout: "hello\n".to_owned(), ..Observed::default() };
    let failures = compare(&case, &observed);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("golden: FAIL version_runs diagnostics expected"), "{failures:?}");
}

#[test]
fn json_arguments_go_before_program_arguments_and_keep_a_named_format() {
    let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        json_arguments(words(&["run", "main.nl", "--", "x"])),
        words(&["run", "main.nl", "-format", "json", "--", "x"])
    );
    assert_eq!(json_arguments(words(&["eval", "1", "-format", "human"])), words(&["eval", "1", "-format", "human"]));
    assert_eq!(
        words_split("nya test main.nl -only 'a() -> void'"),
        Ok(words(&["nya", "test", "main.nl", "-only", "a() -> void"]))
    );
    assert!(words_split("nya eval \"1").is_err());
    assert_eq!(current_phase("phase: P1b\nweek: 5\n\n## Now\n"), Some(2));
}

#[test]
fn events_give_output_streams_and_diagnostics_relative_to_the_project() {
    let output = concat!(
        "{\"nya\":1,\"event\":\"output\",\"stream\":\"stdout\",\"text\":\"hi\\n\"}\n",
        "{\"nya\":1,\"event\":\"output\",\"stream\":\"stderr\",\"text\":\"oops\\n\"}\n",
        "{\"nya\":1,\"event\":\"diagnostic\",\"severity\":\"error\",\"code\":\"N0001\",\"message\":\"m\",",
        "\"spans\":[{\"file\":\"/project/main.nl\",\"line\":1,\"column\":2,\"primary\":true}]}\n",
        "{\"nya\":1,\"event\":\"summary\",\"exit_code\":1}\n",
    );
    let mut observed = Observed::default();
    events_read(output.as_bytes(), PROJECT_DIRECTORY, &mut observed);
    assert_eq!((observed.stdout.as_str(), observed.stderr.as_str()), ("hi\n", "oops\n"));
    assert_eq!(observed.diagnostics[0].location.as_deref(), Some("main.nl:1:2"));
    assert_eq!(observed.diagnostics[0].code.as_deref(), Some("N0001"));
}
