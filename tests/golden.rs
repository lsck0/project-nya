//! The golden language document, `tests/golden/language.md`: every case of `TODO.md`'s current phase and earlier
//! runs and compares exactly, the cases of later phases are counted, PROJECT_SPEC, Decisions, 2026-12-22, the golden
//! document. Beside that every case runs whatever its phase, and those `tests/golden/passing.txt` names have to pass.

#[path = "process.rs"]
#[allow(dead_code, reason = "this target starts its processes itself, not through `cli::run`")]
mod process;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::checkout::std_write;
use harness::jobs::{ThreadExecutor, map};
use harness::sim::{
    Console, Faults, FileSystem, Platform, ProcessCommand, Processes, RealConsole, RealFileSystem, RealProcesses, Seed,
    SimulatedConsole, SimulatedEnvironment,
};
use regex::Regex;
use serde_json::Value;
use xxhash_rust::xxh3::xxh3_64;

const DOCUMENT_PATH: &str = "tests/golden/language.md";
/// The cases that pass, `<id> <hash of its text>` a line, which the gate writes from what `CASE_PASSES` marks.
const PASSING_PATH: &str = "tests/golden/passing.txt";
/// What the gate reads before the id of a case that passes and is not listed.
const CASE_PASSES: &str = "ci: golden passes ";
/// What the gate reads to know that every case ran, before how many they are.
const CASES_RAN: &str = "ci: golden ran ";
/// What the compiler says of a command or a form of a later phase, in its own words. It often ends with the exit code
/// that a case of a refused command expects, and proves nothing of the case.
const NOT_SUPPORTED: &str = "not supported yet: P";
const TODO_PATH: &str = "docs/TODO.md";
const LIBRARY_DIRECTORY: &str = "lib";
const PHASES: [&str; 15] =
    ["P0", "P1a", "P1b", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10", "P11", "P12", "P13"];
/// The phase of a case of a `std` library the Phases table gives no row: after every phase, so always waiting.
const STD_PHASE: &str = "std";
/// The fences of a file the case writes under the project, or, with `remote=`, that the simulated remote serves.
const SOURCE_LANGUAGES: [&str; 4] = ["nya", "nc", "c", "text"];
/// The fence of a symlink, its one line the target.
const LINK_FENCE: &str = "link";
/// The fence of the user's git configuration, its lines the file.
const GIT_CONFIG_FENCE: &str = "gitconfig";
/// The runners of R-287 a `host:` field may remove.
const RUNNERS: [&str; 5] = ["qemu-user", "qemu-system", "wine", "adb", "browser"];
/// Where a vendored repository's checkout stands: `vendor/<host>/<owner>/<repo>/`.
const VENDOR_DIRECTORY: &str = "vendor/";
const SEVERITIES: [&str; 3] = ["error", "warning", "note"];
const FENCE: &str = "```";
const METADATA_PREFIX: &str = "<!-- case: ";
const METADATA_SUFFIX: &str = " -->";
const MAIN_PATH: &str = "main.nl";
/// Where the simulated platform holds the case's files and `lib/`, `NYA_LIB` naming the latter.
const PROJECT_DIRECTORY: &str = "/project";
const SIMULATED_STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const SIMULATED_LIBRARY_PATH: &str = "/toolchain";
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
    /// The block's lines, each ending in `\n`, as an editor saves them.
    text: String,
    /// `<host>/<path>@<tag or commit>` for a file the simulated remote serves, its path inside that repository.
    remote: Option<String>,
}

/// A `link path=<file>` block: a symlink at `path` pointing at `target`.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Link {
    path: String,
    target: String,
}

/// What a case sets up beyond its files: the optional metadata fields and the link and git configuration blocks.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Setup {
    /// `submodule: <path> <commit>`: the project is a git repository recording `path` as a submodule at `commit`.
    submodules: Vec<(String, String)>,
    /// `offline`: the command runs without the network.
    offline: bool,
    /// `host: -<runner> ...`: the runners of R-287 the host lacks.
    runners_removed: Vec<String>,
    links: Vec<Link>,
    /// A `gitconfig` block: the user's git configuration.
    git_config: Option<String>,
}

/// A line of an expected `stdout:` or `stderr:` section: `| <text>` exactly, or `~ <regex>` matching the whole line.
#[derive(Clone, PartialEq, Eq, Debug)]
enum OutputLine {
    Text(String),
    Pattern(String),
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
    stdout: Option<Vec<OutputLine>>,
    stderr: Option<Vec<OutputLine>>,
    /// A closing `| ...` line: stderr starts with the listed lines, any further lines following.
    stderr_open: bool,
    artifacts: Option<Vec<String>>,
    diagnostics: Option<Vec<DiagnosticLine>>,
    /// The `stdin:` section, fed to the command as its standard input.
    stdin: Option<String>,
    /// The `files:` section: each file's path and the bytes it holds after the command.
    files: Option<Vec<(String, String)>>,
    /// `counts: passed=<n> failed=<n>`: the named keys of the `summary` event's `counts`, R-336.
    counts: Option<Vec<(String, u64)>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Case {
    id: String,
    requires: Vec<String>,
    phase: usize,
    kind: Kind,
    files: Vec<SourceFile>,
    setup: Setup,
    expected: Expected,
    /// The metadata line's number, from 1.
    line: usize,
    hash: String,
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

/// A case's phase: its index in the Plan, or for `std` the index past the last phase, so the case always waits.
fn case_phase_index(name: &str) -> Option<usize> {
    if name == STD_PHASE { Some(PHASES.len()) } else { phase_index(name) }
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

/// The id, requirements, phase and kind of a metadata line, and the setup its optional fields name.
struct Metadata {
    id: String,
    requires: Vec<String>,
    phase: usize,
    kind: Kind,
    setup: Setup,
}

fn is_commit(word: &str) -> bool {
    word.len() == 40 && word.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// `<!-- case: <id> | requires: R-001, R-002 | phase: P1a | kind: run -->`, then any of the optional fields
/// `| submodule: <path> <commit>`, `| offline` and `| host: -<runner> ...`.
fn metadata_parse(line: &str, number: usize) -> Result<Metadata, ParseError> {
    let Some(inner) = line.strip_prefix(METADATA_PREFIX).and_then(|rest| rest.strip_suffix(METADATA_SUFFIX)) else {
        return parse_error(
            number,
            "a metadata line is `<!-- case: <id> | requires: ... | phase: ... | kind: ... -->`",
        );
    };
    let fields: Vec<&str> = inner.split(" | ").collect();
    let [id, requires, phase, kind, ref optional @ ..] = fields[..] else {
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
    let Some(phase) = phase.strip_prefix("phase: ").and_then(case_phase_index) else {
        return parse_error(number, format!("`{phase}` names no phase of the Plan"));
    };
    let Some(kind) = kind.strip_prefix("kind: ").and_then(Kind::parse) else {
        return parse_error(number, format!("`{kind}` is no kind of run, check, error, build and command"));
    };
    let mut setup = Setup::default();
    for field in optional {
        if *field == "offline" && !setup.offline {
            setup.offline = true;
        } else if let Some(value) = field.strip_prefix("submodule: ") {
            let Some((path, commit)) = value.split_once(' ') else {
                return parse_error(number, "a submodule field is `submodule: <path> <commit>`");
            };
            if !path.starts_with(VENDOR_DIRECTORY) || !is_commit(commit) {
                return parse_error(number, format!("`{value}` is no vendor path and 40 hex digit commit"));
            }
            setup.submodules.push((path.to_owned(), commit.to_owned()));
        } else if let Some(value) = field.strip_prefix("host: ") {
            for word in value.split(' ') {
                match word.strip_prefix('-') {
                    Some(runner) if RUNNERS.contains(&runner) => setup.runners_removed.push(runner.to_owned()),
                    _ => return parse_error(number, format!("`{word}` removes no runner of {}", RUNNERS.join(", "))),
                }
            }
        } else {
            return parse_error(number, format!("`{field}` is no field of submodule, offline and host"));
        }
    }
    Ok(Metadata { id: id.to_owned(), requires, phase, kind, setup })
}

/// One case from its metadata line at `start`: its source blocks, then its expected block; returns the line after it.
fn case_parse(lines: &[&str], start: usize) -> Result<(Case, usize), ParseError> {
    let Metadata { id, requires, phase, kind, mut setup } = metadata_parse(lines[start], start + 1)?;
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
            let hash = case_hash(&lines[start..index]);
            let case = Case { id, requires, phase, kind, files, setup, expected, line: start + 1, hash };
            return Ok((case, index));
        }
        if fence == GIT_CONFIG_FENCE {
            if setup.git_config.is_some() {
                return parse_error(opening, format!("the case {id} holds two git configurations"));
            }
            setup.git_config = Some(block_text(body));
            continue;
        }
        let mut words = fence.split(' ');
        let language = words.next().unwrap_or("");
        let (mut path, mut remote) = (None, None);
        for word in words {
            match (word.split_once('='), &path, &remote) {
                (Some(("path", value)), None, _) => path = Some(value),
                (Some(("remote", value)), _, None) if language != LINK_FENCE => remote = Some(value),
                _ => return parse_error(opening, format!("`{word}` is no attribute of a `{language}` block")),
            }
        }
        if !SOURCE_LANGUAGES.contains(&language) && language != LINK_FENCE {
            return parse_error(opening, format!("`{fence}` is no source block of nya, nc, c or text, nor a link"));
        }
        let path = path.unwrap_or("");
        if !path_is_relative(path) {
            return parse_error(opening, format!("`{path}` is no relative path under the project"));
        }
        if let Some(remote) = remote
            && !remote_is_valid(remote)
        {
            return parse_error(opening, format!("`{remote}` is no `<host>/<path>@<tag or commit>`"));
        }
        let remote = remote.map(str::to_owned);
        let taken = files.iter().any(|file| file.path == path && file.remote == remote)
            || (remote.is_none() && setup.links.iter().any(|link| link.path == path));
        if taken {
            return parse_error(opening, format!("the case {id} holds {path} twice"));
        }
        if language == LINK_FENCE {
            let [target] = body else {
                return parse_error(opening, "a link block holds one line, its target");
            };
            setup.links.push(Link { path: path.to_owned(), target: (*target).to_owned() });
            continue;
        }
        files.push(SourceFile { path: path.to_owned(), text: block_text(body), remote });
    }
}

/// A block's lines, each ending in `\n`, as an editor saves a file.
fn block_text(body: &[&str]) -> String {
    body.iter().map(|line| format!("{line}\n")).collect()
}

fn path_is_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(' ')
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `<host>/<path>@<tag or 40 hex digit commit>`, the host holding a dot, R-286.
fn remote_is_valid(remote: &str) -> bool {
    let Some((repository, reference)) = remote.rsplit_once('@') else { return false };
    let mut parts = repository.split('/');
    let host = parts.next().unwrap_or("");
    let segments: Vec<&str> = parts.collect();
    host.contains('.') && segments.len() >= 2 && segments.iter().all(|part| !part.is_empty()) && !reference.is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Stdout,
    Stderr,
    Artifacts,
    Diagnostics,
    Stdin,
    Files,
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
            if section == Section::Stderr && expected.stderr_open {
                return parse_error(number, "`| ...` closes a stderr section, no line follows it");
            }
            let line = OutputLine::Text(text.to_owned());
            match section {
                Section::Stderr if text == "..." => expected.stderr_open = true,
                Section::Stdout | Section::Artifacts if text == "..." => {
                    return parse_error(number, "`| ...` closes only a stderr section");
                }
                Section::Stdout => expected.stdout.get_or_insert_with(Vec::new).push(line),
                Section::Stderr => expected.stderr.get_or_insert_with(Vec::new).push(line),
                Section::Artifacts => expected.artifacts.get_or_insert_with(Vec::new).push(text.to_owned()),
                Section::Stdin => push_line(&mut expected.stdin, text),
                Section::Files => match expected.files.get_or_insert_with(Vec::new).last_mut() {
                    Some((_, content)) => {
                        content.push_str(text);
                        content.push('\n');
                    }
                    None => return parse_error(number, "a files line before its `path:`"),
                },
                _ => return parse_error(number, "a `| ` line outside stdout, stderr, stdin, files and artifacts"),
            }
            continue;
        }
        if let Some(pattern) = line.strip_prefix("~ ") {
            if section == Section::Stderr && expected.stderr_open {
                return parse_error(number, "`| ...` closes a stderr section, no line follows it");
            }
            if let Err(error) = Regex::new(pattern) {
                return parse_error(number, format!("`{pattern}` is no regular expression: {error}"));
            }
            let line = OutputLine::Pattern(pattern.to_owned());
            match section {
                Section::Stdout => expected.stdout.get_or_insert_with(Vec::new).push(line),
                Section::Stderr => expected.stderr.get_or_insert_with(Vec::new).push(line),
                _ => return parse_error(number, "a `~ ` line outside stdout and stderr"),
            }
            continue;
        }
        if section == Section::Files
            && let Some(path) = line.strip_prefix("path: ")
        {
            let files = expected.files.get_or_insert_with(Vec::new);
            if !path_is_relative(path) || files.iter().any(|(listed, _)| listed == path) {
                return parse_error(number, format!("`{path}` is no relative path listed once"));
            }
            files.push((path.to_owned(), String::new()));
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
            "counts" => expected.counts = Some(counts_parse(value, number)?),
            "stdout" | "stderr" | "artifacts" | "diagnostics" | "stdin" | "files" if !value.is_empty() => {
                return parse_error(number, format!("`{key}:` takes its lines below it"));
            }
            "stdout" => {
                section = Section::Stdout;
                expected.stdout = Some(Vec::new());
            }
            "stderr" => {
                section = Section::Stderr;
                expected.stderr = Some(Vec::new());
            }
            "stdin" => {
                section = Section::Stdin;
                expected.stdin = Some(String::new());
            }
            "files" => {
                section = Section::Files;
                expected.files = Some(Vec::new());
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

/// `passed=<n> failed=<n>`, each key once.
fn counts_parse(value: &str, number: usize) -> Result<Vec<(String, u64)>, ParseError> {
    let mut counts: Vec<(String, u64)> = Vec::new();
    for word in value.split(' ') {
        let parsed = word.split_once('=').and_then(|(key, count)| Some((key, count.parse::<u64>().ok()?)));
        match parsed {
            Some((key, count)) if !key.is_empty() && !counts.iter().any(|(listed, _)| listed == key) => {
                counts.push((key.to_owned(), count));
            }
            _ => return parse_error(number, format!("`{word}` is no `<key>=<count>` named once")),
        }
    }
    Ok(counts)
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
    /// Each file the `files:` section lists, with its bytes after the command, `None` when it is absent.
    files: Vec<(String, Option<String>)>,
    /// The `summary` event's `counts`.
    counts: BTreeMap<String, u64>,
}

/// Whether `observed` is the lines `expected` lists, each ending in `\n`, a `~ ` line matching its whole line; when
/// `open`, a section closed by `| ...`, further lines may follow them.
fn output_matches(expected: &[OutputLine], observed: &str, open: bool) -> bool {
    let lines: Vec<&str> = observed.split_inclusive('\n').collect();
    (lines.len() == expected.len() || open && lines.len() > expected.len())
        && expected.iter().zip(&lines).all(|(wanted, line)| {
            let Some(line) = line.strip_suffix('\n') else { return false };
            match wanted {
                OutputLine::Text(text) => text == line,
                OutputLine::Pattern(pattern) => {
                    Regex::new(&format!("^(?:{pattern})$")).is_ok_and(|pattern| pattern.is_match(line))
                }
            }
        })
}

/// The expected lines as the document writes them, for a failure line.
fn output_render(expected: &[OutputLine]) -> String {
    let lines: Vec<String> = expected
        .iter()
        .map(|line| match line {
            OutputLine::Text(text) => format!("| {text}"),
            OutputLine::Pattern(pattern) => format!("~ {pattern}"),
        })
        .collect();
    format!("{lines:?}")
}

/// The hash of a case's lines without what no run of it reads, its requirements and its phase.
fn case_hash(lines: &[&str]) -> String {
    let mut text = String::new();
    for field in lines[0].split(" | ").filter(|field| !field.starts_with("requires: ") && !field.starts_with("phase: "))
    {
        text.push_str(field);
        text.push('\n');
    }
    text.push_str(&block_text(&lines[1..]));
    format!("{:016x}", xxh3_64(text.as_bytes()))
}

/// One `golden: FAIL <case> <field> expected <x> got <y>` line per field that differs, and one for what a later phase
/// brings.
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
        && !output_matches(stdout, &observed.stdout, false)
    {
        fail("stdout", output_render(stdout), format!("{:?}", observed.stdout));
    }
    if let Some(stderr) = &case.expected.stderr
        && !output_matches(stderr, &observed.stderr, case.expected.stderr_open)
    {
        fail("stderr", output_render(stderr), format!("{:?}", observed.stderr));
    }
    for (path, text) in case.expected.files.iter().flatten() {
        let got =
            observed.files.iter().find(|(observed_path, _)| observed_path == path).and_then(|(_, got)| got.as_ref());
        if got != Some(text) {
            fail(
                &format!("files {path}"),
                format!("{text:?}"),
                got.map_or_else(|| "absent".to_owned(), |got| format!("{got:?}")),
            );
        }
    }
    for (key, count) in case.expected.counts.iter().flatten() {
        let got = observed.counts.get(key);
        if got != Some(count) {
            fail(&format!("counts {key}"), count.to_string(), got.map_or_else(|| "absent".to_owned(), u64::to_string));
        }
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
    if case.runs_tests()
        && case.expected.diagnostics.is_none()
        && let Some(error) = observed.diagnostics.iter().find(|line| line.severity == "error")
    {
        let error = error.render_whole();
        failures.push(format!("golden: FAIL {} tests expected a run got {error:?}", case.id));
    }
    if let Some(text) = observed.not_supported() {
        failures.push(format!("golden: FAIL {} phase expected an answer got {text:?}", case.id));
    }
    failures
}

impl Observed {
    /// The first line in which the compiler said that a later phase brings what the case asks for.
    fn not_supported(&self) -> Option<&str> {
        let printed = self.stdout.lines().chain(self.stderr.lines());
        let messages = self.diagnostics.iter().filter_map(|line| line.message.as_deref());
        printed.chain(messages).find(|text| text.contains(NOT_SUPPORTED))
    }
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
            Some("summary") => {
                for (key, count) in event["counts"].as_object().into_iter().flatten() {
                    if let Some(count) = count.as_u64() {
                        observed.counts.insert(key.clone(), count);
                    }
                }
            }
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

/// Runs `arguments` through `cli::run` on a simulated platform holding the case's files under `/project` and std.
fn simulated_run(case: &Case, arguments: &[String], json: bool) -> Observed {
    let console = Arc::new(SimulatedConsole::with_input(case.expected.stdin.clone().unwrap_or_default().into_bytes()));
    let environment =
        SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), SIMULATED_LIBRARY_PATH.to_owned())], 1);
    let platform = Platform {
        console: console.clone(),
        environment: Arc::new(environment),
        ..Platform::simulated(SEED, Faults::NONE)
    };
    let mut observed = Observed::default();
    std_write(platform.files.as_ref(), Path::new(SIMULATED_STD_PATH));
    for file in case.local_files() {
        let path = Path::new(PROJECT_DIRECTORY).join(&file.path);
        if let Err(error) = platform.files.write(&path, file.text.as_bytes()) {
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
    files_observe(case, platform.files.as_ref(), Path::new(PROJECT_DIRECTORY), &mut observed);
    observed
}

/// The bytes after the command of each file the `files:` section lists, under `directory`.
fn files_observe(case: &Case, files: &dyn FileSystem, directory: &Path, observed: &mut Observed) {
    for (path, _) in case.expected.files.iter().flatten() {
        let text = files.read(&directory.join(path)).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        observed.files.push((path.clone(), text));
    }
}

impl Case {
    /// Whether the case's command is `nya test`, which starts processes and exits 1 for a failed test and for a program
    /// that does not check alike.
    fn runs_tests(&self) -> bool {
        self.expected.command.as_ref().is_some_and(|words| words.first().is_some_and(|word| word == "test"))
    }

    /// The files the case writes under the project, every block but those the simulated remote serves.
    fn local_files(&self) -> impl Iterator<Item = &SourceFile> {
        self.files.iter().filter(|file| file.remote.is_none())
    }

    /// What the case sets up that the platforms the runner holds cannot give yet: each fails the case when its phase
    /// is reached, never a silent pass.
    fn setup_missing(&self) -> Vec<&'static str> {
        let vendored = self.local_files().any(|file| {
            let parts: Vec<&str> = file.path.split('/').collect();
            file.path.starts_with(VENDOR_DIRECTORY) && parts.len() >= 5 && parts[1].contains('.')
        });
        let wanted = [
            (self.files.iter().any(|file| file.remote.is_some()) || self.setup.offline, "a simulated git remote"),
            (!self.setup.submodules.is_empty() || vendored, "a git repository holding submodules"),
            (!self.setup.links.is_empty(), "symlinks"),
            (self.setup.git_config.is_some(), "a user git configuration"),
            (self.kind == Kind::Run && self.expected.stdin.is_some(), "standard input of a run"),
            (self.kind == Kind::Run && !self.setup.runners_removed.is_empty(), "a native host without a runner"),
        ];
        wanted.into_iter().filter_map(|(wanted, feature)| wanted.then_some(feature)).collect()
    }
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

/// `$NYA_BIN` over the case's own command, or `run [main.nl]`, under `-format json` in `<directory>/<case>`, holding the
/// case's files, std from the checkout.
fn native_run(case: &Case, nya: &Path, directory: &Path) -> Observed {
    let files = RealFileSystem::new();
    let directory = directory.join(&case.id);
    let mut observed = Observed::default();
    files_clear(&files, &directory);
    for file in case.local_files() {
        if let Err(error) = files.write(&directory.join(&file.path), file.text.as_bytes()) {
            observed.stderr = format!("{} does not write: {error}", directory.join(&file.path).display());
            return observed;
        }
    }
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join(LIBRARY_DIRECTORY);
    let command = ProcessCommand {
        program: nya.to_path_buf(),
        arguments: json_arguments(case.expected.command.clone().unwrap_or_else(|| command_with_target(case, "run"))),
        directory: Some(directory.clone()),
        environment: vec![("NYA_LIB".to_owned(), library.display().to_string())],
    };
    match (RealProcesses {}).run(&process::core_limited(&command)) {
        Ok(output) => {
            observed.exit = output.code.and_then(|code| u8::try_from(code).ok());
            events_read(&output.stdout, &directory.display().to_string(), &mut observed);
            observed.stderr.push_str(&String::from_utf8_lossy(&output.stderr));
        }
        Err(error) => observed.stderr = format!("{} does not start: {error}", nya.display()),
    }
    files_observe(case, &files, &directory, &mut observed);
    observed
}

/// `command` with `main.nl` when the case holds it, else with no path, the project directory.
fn command_with_target(case: &Case, command: &str) -> Vec<String> {
    let mut words = vec![command.to_owned()];
    if case.local_files().any(|file| file.path == MAIN_PATH) {
        words.push(MAIN_PATH.to_owned());
    }
    words
}

fn case_run(case: &Case, nya: Option<&Path>) -> Vec<String> {
    case_run_in(case, nya, &Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden"))
}

/// Runs the case and compares it, a native one below `directory`.
fn case_run_in(case: &Case, nya: Option<&Path>, directory: &Path) -> Vec<String> {
    let missing = case.setup_missing();
    if !missing.is_empty() {
        return missing
            .into_iter()
            .map(|feature| format!("golden: FAIL {} setup expected {feature} got none in the runner", case.id))
            .collect();
    }
    let observed = match case.kind {
        Kind::Run | Kind::Command if case.kind == Kind::Run || case.runs_tests() => match nya {
            Some(nya) => native_run(case, nya, directory),
            None => return vec![format!("golden: FAIL {} nya_bin expected a path got unset", case.id)],
        },
        Kind::Check | Kind::Error => simulated_run(case, &json_arguments(command_with_target(case, "check")), true),
        Kind::Build => {
            let arguments = case.expected.command.clone().unwrap_or_else(|| command_with_target(case, "build"));
            simulated_run(case, &json_arguments(arguments), true)
        }
        Kind::Run | Kind::Command => {
            let arguments = case.expected.command.clone().unwrap_or_default();
            if case.expected.diagnostics.is_some() || case.expected.counts.is_some() {
                simulated_run(case, &json_arguments(arguments), true)
            } else {
                simulated_run(case, &arguments, false)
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
    let real = Platform::real();
    let nya = real.environment.variable("NYA_BIN").map(PathBuf::from);
    let console = RealConsole::new();
    let (due, waiting): (Vec<&Case>, Vec<&Case>) = cases.iter().partition(|case| case.phase <= current);
    let mut passed = 0;
    let mut failures = Vec::new();
    for case in &due {
        let case_failures = case_run(case, nya.as_deref());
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

/// How a case of the document ended.
struct CaseResult {
    id: String,
    hash: String,
    failures: Vec<String>,
}

/// Every case runs, whatever its phase, each worker taking the next one.
fn cases_run() -> Vec<CaseResult> {
    let real = Platform::real();
    let nya = real
        .environment
        .variable("NYA_BIN")
        .expect("NYA_BIN is unset: `cargo xtask test golden` builds nya and sets it");
    let nya = PathBuf::from(nya);
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden-every");
    let cases = document_cases();
    let names: Vec<(String, String)> = cases.iter().map(|case| (case.id.clone(), case.hash.clone())).collect();
    let run = move |case: Case| case_run_in(&case, Some(&nya), &directory);
    let ended = map(&ThreadExecutor::new(real.environment.thread_count()), cases, Arc::new(run));
    let mut results = Vec::new();
    for ((id, hash), ended) in names.into_iter().zip(ended) {
        let failures = ended.unwrap_or_else(|panic| vec![format!("golden: FAIL {id} panicked: {}", panic.message)]);
        results.push(CaseResult { id, hash, failures });
    }
    results
}

/// The hash of each case a `passing.txt` lists, by id.
fn passing_parse(text: &str) -> BTreeMap<&str, &str> {
    let lines = text.lines().filter(|line| !line.is_empty() && !line.starts_with('#'));
    lines.map(|line| line.split_once(' ').unwrap_or((line, ""))).collect()
}

/// The results against the cases that passed once; `first_passes` are the lines that name those not listed.
#[derive(Default, PartialEq, Eq, Debug)]
struct PassesJudged {
    first_passes: Vec<String>,
    failures: Vec<String>,
}

/// A listed case fails where its run does, where its text is another than the one that passed, and where the document
/// holds it no longer.
fn passes_judge(mut passing: BTreeMap<&str, &str>, results: &[CaseResult]) -> PassesJudged {
    let mut judged = PassesJudged::default();
    for CaseResult { id, hash, failures } in results {
        let Some(passed_hash) = passing.remove(id.as_str()) else {
            if failures.is_empty() {
                judged.first_passes.push(format!("{CASE_PASSES}{id} {hash}\n"));
            }
            continue;
        };
        judged.failures.extend_from_slice(failures);
        if passed_hash != hash {
            let change = "a case that passed changes only with a dated decision, which writes its new hash";
            judged.failures.push(format!("golden: FAIL {id} hash expected {passed_hash} got {hash}, {change}"));
        }
    }
    judged.failures.extend(passing.keys().map(|id| format!("golden: FAIL {id} is no case of {DOCUMENT_PATH}")));
    judged
}

#[test]
fn golden_document_cases_that_passed_once_still_pass() {
    let results = cases_run();
    let judged = passes_judge(passing_parse(&manifest_text(PASSING_PATH)), &results);
    let console = RealConsole::new();
    console.output_write(judged.first_passes.concat().as_bytes());
    console.output_write(format!("{CASES_RAN}{} cases\n", results.len()).as_bytes());
    assert!(judged.failures.is_empty(), "cases of {PASSING_PATH} fail:\n{}", judged.failures.join("\n"));
}

#[test]
fn passes_judge_fails_a_listed_case_that_broke_changed_or_went() {
    let result = |id: &str, failure: &str| CaseResult {
        id: id.to_owned(),
        hash: "aa".to_owned(),
        failures: if failure.is_empty() { Vec::new() } else { vec![failure.to_owned()] },
    };
    let results = [result("holds", ""), result("broke", "it broke"), result("new", ""), result("open", "it is open")];
    let judged = passes_judge(passing_parse("# Cases.\n\nholds aa\nbroke aa\n"), &results);
    assert_eq!(judged.first_passes, ["ci: golden passes new aa\n"]);
    assert_eq!(judged.failures, ["it broke"]);
    let judged = passes_judge(passing_parse("holds bb\ngone aa\n"), &results[..1]);
    assert_eq!(judged.failures.len(), 2, "{judged:?}");
    assert!(judged.failures[0].starts_with("golden: FAIL holds hash expected bb got aa"), "{judged:?}");
    assert!(judged.failures[1].starts_with("golden: FAIL gone is no case"), "{judged:?}");
}

#[test]
fn case_hash_changes_with_what_a_run_reads_alone() {
    let hash = |text: &str| document_parse(text).expect("the sample parses").remove(1).hash;
    let tagged_anew = SAMPLE.replace("requires: R-010 | phase: P0", "requires: R-010, R-001 | phase: P9");
    assert_ne!(tagged_anew, SAMPLE);
    assert_eq!(hash(&tagged_anew), hash(SAMPLE));
    for (text, other) in [("kind: command", "kind: build"), ("exit: 1", "exit: 2"), (".{ 1 }", ".{ 2 }")] {
        assert_ne!(hash(&SAMPLE.replace(text, other)), hash(SAMPLE), "{text}");
    }
}

#[test]
fn compare_fails_what_a_later_phase_brings_though_every_field_agrees() {
    let mut case = document_parse(SAMPLE).expect("the sample parses").remove(1);
    case.expected.diagnostics = None;
    let refused = "nya crash: not supported yet: P10";
    let line = DiagnosticLine { message: Some(refused.to_owned()), ..DiagnosticLine::default() };
    let on_stderr = Observed { exit: Some(1), stderr: format!("{refused}\n"), ..Observed::default() };
    let in_diagnostic = Observed { exit: Some(1), diagnostics: vec![line], ..Observed::default() };
    for observed in [on_stderr, in_diagnostic] {
        let expected = format!("golden: FAIL version_runs phase expected an answer got {refused:?}");
        assert_eq!(compare(&case, &observed), [expected]);
    }
    // Nor does `nya test` answer whose program has an error: it exits with 1 as for a failed test.
    let error = DiagnosticLine { severity: "error".to_owned(), ..DiagnosticLine::default() };
    let unchecked = Observed { exit: Some(1), diagnostics: vec![error], ..Observed::default() };
    assert_eq!(compare(&case, &unchecked), Vec::<String>::new());
    case.expected.command = Some(vec!["test".to_owned(), "main.nl".to_owned()]);
    let failures = compare(&case, &unchecked);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("golden: FAIL version_runs tests expected a run got"), "{failures:?}");
}

#[test]
fn golden_document_parses_with_unique_ids_and_known_phases() {
    let cases = document_cases();
    assert!(!cases.is_empty(), "the document holds cases");
    for case in &cases {
        assert!(!case.requires.is_empty(), "{} names its requirements", case.id);
        assert!(case.phase <= PHASES.len(), "{} names a phase of the Plan or `std`", case.id);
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
        [SourceFile {
            path: "main.nl".to_owned(),
            text: "scope main;\n\nconst main := fn() {};\n".to_owned(),
            remote: None
        }]
    );
    let text = |line: &str| OutputLine::Text(line.to_owned());
    assert_eq!(hello.expected.stdout.as_deref(), Some(&[text("hello, world"), text("")][..]));
    assert_eq!(
        (hello.expected.stderr.as_deref(), hello.expected.diagnostics.as_deref()),
        (Some(&[][..]), Some(&[][..]))
    );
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
        (format!("{metadata}{source}```expected\nexit: 0\nstdout:\n| ...\n```\n"), 8, "only a stderr"),
        (format!("{metadata}{source}```expected\nexit: 101\nstderr:\n| ...\n| more\n```\n"), 9, "no line follows"),
        (format!("{metadata}{source}```expected\nexit: 0\ndiagnostics:\n- fatal main.nl:1:1\n```\n"), 8, "no severity"),
        (format!("{metadata}{source}```expected\nexit: 0\ncommand: nya check\n```\n"), 5, "only a command"),
        (format!("{metadata}{source}```expected\nexit: 0\ntime: 3\n```\n"), 7, "no field"),
        (source.to_owned(), 1, "outside a case"),
        ("<!-- case: a | requires: R-001 | phase: P0 | kind: run | fast -->\n".to_owned(), 1, "no field"),
        ("<!-- case: a | requires: R-001 | phase: P0 | kind: run | submodule: lib 0 -->\n".to_owned(), 1, "commit"),
        ("<!-- case: a | requires: R-001 | phase: P0 | kind: run | host: -gdb -->\n".to_owned(), 1, "no runner"),
        (format!("{metadata}```nya path=lib.nl remote=github.com/engine\n```\n"), 2, "tag or commit"),
        (format!("{metadata}```nya path=lib.nl color=red\n```\n"), 2, "no attribute"),
        (format!("{metadata}```link path=key.nc\na\nb\n```\n"), 2, "one line"),
        (format!("{metadata}```gitconfig\n```\n```gitconfig\n```\n"), 4, "two git configurations"),
        (format!("{metadata}{source}```expected\nexit: 0\nstdout:\n~ (\n```\n"), 8, "no regular expression"),
        (format!("{metadata}{source}```expected\nexit: 0\nartifacts:\n~ a\n```\n"), 8, "outside stdout"),
        (format!("{metadata}{source}```expected\nexit: 0\nfiles:\n| a\n```\n"), 8, "before its `path:`"),
        (format!("{metadata}{source}```expected\nexit: 0\ncounts: passed\n```\n"), 7, "<key>=<count>"),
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
fn parser_places_a_std_case_after_every_phase() {
    let text = "<!-- case: html_escapes | requires: R-172 | phase: std | kind: check -->\n\
```nya path=main.nl\nscope main;\n```\n```expected\nexit: 0\n```\n";
    let cases = document_parse(text).expect("a std case parses");
    assert_eq!(cases[0].phase, PHASES.len(), "a std case waits whatever the current phase");
    assert_eq!(current_phase("phase: std\n"), None, "TODO.md's phase is a phase of the Plan");
}

#[test]
fn compare_names_each_field_and_only_the_named_parts_of_a_diagnostic() {
    let mut case = document_parse(SAMPLE).expect("the sample parses").remove(1);
    case.expected.stdout = Some(vec![OutputLine::Text("hello".to_owned())]);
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
    assert_eq!(failures[1], "golden: FAIL version_runs stdout expected [\"| hello\"] got \"bye\\n\"");
    let observed = Observed { exit: Some(1), stdout: "hello\n".to_owned(), ..Observed::default() };
    let failures = compare(&case, &observed);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("golden: FAIL version_runs diagnostics expected"), "{failures:?}");
}

#[test]
fn stderr_closed_by_an_ellipsis_compares_its_leading_lines() {
    let text = "<!-- case: traps | requires: R-121 | phase: P1a | kind: run -->\n```nya path=main.nl\nscope main;\n```\n\
```expected\nexit: 101\nstderr:\n| trap: overflow at main.nl:4:15\n| ...\n```\n";
    let case = document_parse(text).expect("the case parses").remove(0);
    assert_eq!(case.expected.stderr, Some(vec![OutputLine::Text("trap: overflow at main.nl:4:15".to_owned())]));
    assert!(case.expected.stderr_open);
    let observed = |stderr: &str| Observed { exit: Some(101), stderr: stderr.to_owned(), ..Observed::default() };
    for stderr in ["trap: overflow at main.nl:4:15\n", "trap: overflow at main.nl:4:15\nmain.nl:4:15 main\n"] {
        assert_eq!(compare(&case, &observed(stderr)), Vec::<String>::new(), "{stderr:?}");
    }
    for stderr in ["", "trap: overflow at main.nl:4:14\n", "note\ntrap: overflow at main.nl:4:15\n"] {
        let failures = compare(&case, &observed(stderr));
        assert_eq!(failures.len(), 1, "{stderr:?}: {failures:?}");
        assert!(failures[0].starts_with("golden: FAIL traps stderr expected"), "{failures:?}");
    }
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

const SETUP_SAMPLE: &str = "<!-- case: setup_reads | requires: R-286 | phase: P5 | kind: command | \
submodule: vendor/github.com/someone/engine 0123456789abcdef0123456789abcdef01234567 | offline | host: -qemu-user -wine -->\n\
```nya path=main.nl\nscope main;\n```\n\
```text path=.gitmodules\n[submodule]\n```\n\
```nya path=main.nl remote=github.com/someone/engine@v1.0.0\nscope engine;\n```\n\
```link path=assets/key.nc\n../../secret.nc\n```\n\
```gitconfig\n[url \"git@github.com:\"]\n```\n\
```expected\ncommand: nya format -\nexit: 0\nstdin:\n| a\nfiles:\npath: main.nl\n| scope main;\n|\n\
path: lib.nl\ncounts: passed=2 failed=1\nstdout:\n~ nya commit [0-9a-f]{40}\n| done\n```\n";

#[test]
fn parser_reads_setup_fields_link_and_git_configuration_blocks_and_new_sections() {
    let case = document_parse(SETUP_SAMPLE).expect("the sample parses").remove(0);
    let commit = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(case.setup.submodules, [("vendor/github.com/someone/engine".to_owned(), commit.to_owned())]);
    assert!(case.setup.offline);
    assert_eq!(case.setup.runners_removed, ["qemu-user", "wine"]);
    assert_eq!(case.setup.links, [Link { path: "assets/key.nc".to_owned(), target: "../../secret.nc".to_owned() }]);
    assert_eq!(case.setup.git_config.as_deref(), Some("[url \"git@github.com:\"]\n"));
    let remotes: Vec<Option<&str>> = case.files.iter().map(|file| file.remote.as_deref()).collect();
    assert_eq!(remotes, [None, None, Some("github.com/someone/engine@v1.0.0")]);
    assert_eq!(case.local_files().count(), 2, "a remote's file is not the project's");
    assert_eq!(case.files[1].text, "[submodule]\n");
    assert_eq!(case.expected.stdin.as_deref(), Some("a\n"));
    let files = case.expected.files.as_deref().expect("files are listed");
    assert_eq!(files, [("main.nl".to_owned(), "scope main;\n\n".to_owned()), ("lib.nl".to_owned(), String::new())]);
    assert_eq!(case.expected.counts.as_deref(), Some(&[("passed".to_owned(), 2), ("failed".to_owned(), 1)][..]));
    let stdout = case.expected.stdout.as_deref().expect("stdout is listed");
    assert_eq!(
        stdout,
        [OutputLine::Pattern("nya commit [0-9a-f]{40}".to_owned()), OutputLine::Text("done".to_owned())]
    );
    assert_eq!(
        case.setup_missing(),
        ["a simulated git remote", "a git repository holding submodules", "symlinks", "a user git configuration"]
    );
    let failures = case_run(&case, None);
    assert_eq!(failures.len(), 4, "{failures:?}");
    assert_eq!(failures[2], "golden: FAIL setup_reads setup expected symlinks got none in the runner");
}

#[test]
fn compare_matches_patterns_whole_lines_files_and_named_counts() {
    let mut case = document_parse(SETUP_SAMPLE).expect("the sample parses").remove(0);
    case.expected.files = Some(vec![("main.nl".to_owned(), "scope main;\n".to_owned())]);
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let observed = Observed {
        exit: Some(0),
        stdout: format!("nya commit {commit}\ndone\n"),
        files: vec![("main.nl".to_owned(), Some("scope main;\n".to_owned()))],
        counts: BTreeMap::from([("passed".to_owned(), 2), ("failed".to_owned(), 1), ("skipped".to_owned(), 4)]),
        ..Observed::default()
    };
    assert_eq!(compare(&case, &observed), Vec::<String>::new(), "a key the case does not name is not compared");
    for stdout in [format!("nya commit {commit} dirty\ndone\n"), format!("nya commit {commit}\ndone"), String::new()] {
        let failures = compare(&case, &Observed { stdout, ..Observed::default() });
        assert!(failures.iter().any(|failure| failure.contains(" stdout expected ")), "{failures:?}");
    }
    let observed = Observed {
        exit: Some(0),
        stdout: format!("nya commit {commit}\ndone\n"),
        counts: BTreeMap::from([("passed".to_owned(), 3)]),
        ..Observed::default()
    };
    assert_eq!(
        compare(&case, &observed),
        [
            "golden: FAIL setup_reads files main.nl expected \"scope main;\\n\" got absent",
            "golden: FAIL setup_reads counts passed expected 2 got 3",
            "golden: FAIL setup_reads counts failed expected 1 got absent",
        ]
    );
}

#[test]
fn summary_counts_read_from_the_summary_event() {
    let output = "{\"nya\":1,\"event\":\"summary\",\"exit_code\":1,\"counts\":{\"passed\":2,\"failed\":1}}\n";
    let mut observed = Observed::default();
    events_read(output.as_bytes(), PROJECT_DIRECTORY, &mut observed);
    assert_eq!(observed.counts, BTreeMap::from([("passed".to_owned(), 2), ("failed".to_owned(), 1)]));
}
