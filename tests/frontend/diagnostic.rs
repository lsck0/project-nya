//! The diagnostic renderer's three forms over a line index, R-140, R-336, and checker diagnostics through `nya check`
//! in each form, a secondary span in another file and a fix under its help among them, R-140.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::{
    Applicability, Code, Diagnostic, FileId, LineIndex, Position, SourceView, Span, render_human, render_json,
    render_short,
};
use harness::sim::{Console, Platform, Seed, SimulatedConsole};

use super::check::{platform_with_std, primary_span};

const SOURCE: &[u8] = b"//! doc\nconst x := 1;\n";
const PATH: &str = "tests/diagnostics/N0001.nl";

fn missing_scope_line() -> Diagnostic {
    Diagnostic::error(Code::MissingScopeLine, "missing scope line")
        .with_primary(Span::new(FileId(0), 8, 13), "`scope N0001;` comes before this")
        .with_help("insert the scope line")
        .with_edit(Applicability::Certain, Span::new(FileId(0), 8, 8), "scope N0001;\n\n")
}

#[test]
fn render_forms_agree_on_location() {
    let lines = LineIndex::new(SOURCE);
    let files = [SourceView { path: PATH, source: SOURCE, lines: &lines }];
    let diagnostic = missing_scope_line();
    let human = render_human(&diagnostic, &files);
    assert!(human.starts_with("error[N0001]: missing scope line\n --> tests/diagnostics/N0001.nl:2:1\n"), "{human}");
    assert!(human.contains("2 + scope N0001;\n"), "{human}");
    let short = render_short(&diagnostic, &files);
    assert_eq!(short, "tests/diagnostics/N0001.nl:2:1: error[N0001]: missing scope line\n");
    let event: serde_json::Value = serde_json::from_str(&render_json(&diagnostic, &files)).expect("one JSON line");
    assert_eq!(event["spans"][0]["line"].as_u64(), Some(2));
    assert_eq!(event["spans"][0]["file"].as_str(), Some(PATH));
}

#[test]
fn line_index_columns_count_bytes_from_one() {
    let lines = LineIndex::new("é\nx".as_bytes());
    assert_eq!(lines.position(2), Position { line: 1, column: 3 });
    assert_eq!(lines.position(3), Position { line: 2, column: 1 });
}

/// A simulated console that is a terminal.
#[derive(Default)]
struct TerminalConsole(SimulatedConsole);

impl Console for TerminalConsole {
    fn output_write(&self, bytes: &[u8]) {
        self.0.output_write(bytes);
    }

    fn error_write(&self, bytes: &[u8]) {
        self.0.error_write(bytes);
    }

    fn output_is_terminal(&self) -> bool {
        true
    }
}

/// `text` without its ANSI escape sequences, each `ESC [` up to its final byte in `@` to `~`.
fn ansi_strip(text: &str) -> String {
    let mut plain = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            characters.next();
            for following in characters.by_ref() {
                if ('@'..='~').contains(&following) {
                    break;
                }
            }
        } else {
            plain.push(character);
        }
    }
    plain
}

/// One check of `source` at `path` under `-format <format>`: the exit code and standard output.
fn check_output(platform: &Platform, path: &str, source: &[u8], format: &str) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    platform.files.write(Path::new(path), source).expect("the simulated file system writes");
    let code = cli::run(&["check", path, "-format", format].map(str::to_owned), &platform);
    (code, String::from_utf8(console.output()).expect("output is UTF-8"))
}

#[test]
fn r140_a_checker_diagnostic_carries_its_model_in_every_form() {
    let platform = platform_with_std(Seed(0));
    let path = "/project/tally.nl";
    let source = b"scope tally;\n\nconst count: u8 = 256;\n";
    let literal_start = source.windows(3).position(|window| window == b"256").expect("the literal") as u64;
    let (code, output) = check_output(&platform, path, source, "json");
    assert_eq!(code, 1);
    let diagnostics: Vec<serde_json::Value> = output
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("one JSON event a line"))
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic["severity"], "error");
    assert_eq!(diagnostic["source"], "compiler");
    let code_text = diagnostic["code"].as_str().expect("a code").to_owned();
    assert!(
        code_text.len() == 5 && code_text.starts_with('N') && code_text[1..].bytes().all(|byte| byte.is_ascii_digit()),
        "a stable code `Nxxxx`: {code_text}"
    );
    let message = diagnostic["message"].as_str().expect("a message").to_owned();
    assert!(!message.is_empty());
    let spans = diagnostic["spans"].as_array().expect("spans");
    assert_eq!(spans.iter().filter(|span| span["primary"] == true).count(), 1, "one primary span: {spans:?}");
    let span = primary_span(diagnostic);
    assert!(span["label"].as_str().is_some_and(|label| !label.is_empty()), "the primary span is labelled: {span}");
    let located = (
        span["file"].as_str(),
        span["byte_start"].as_u64(),
        span["byte_end"].as_u64(),
        (span["line"].as_u64(), span["column"].as_u64()),
        (span["end_line"].as_u64(), span["end_column"].as_u64()),
        span["text"].as_str(),
    );
    assert_eq!(
        located,
        (
            Some(path),
            Some(literal_start),
            Some(literal_start + 3),
            (Some(3), Some(19)),
            (Some(3), Some(22)),
            Some("256")
        ),
        "the span is the literal, lines and byte columns from 1"
    );
    let (code, short) = check_output(&platform, path, source, "short");
    assert_eq!(code, 1);
    assert!(short.starts_with(&format!("{path}:3:19: error[{code_text}]: {message}\n")), "{short}");
    let (code, human) = check_output(&platform, path, source, "human");
    assert_eq!(code, 1);
    assert!(human.starts_with(&format!("error[{code_text}]: {message}\n --> {path}:3:19\n")), "{human}");
    let label = span["label"].as_str().expect("a label");
    let underlined = format!("\n3 | const count: u8 = 256;\n  | {}^^^ {label}\n", " ".repeat(18));
    assert!(human.contains(&underlined), "the source line, the literal underlined at columns 19 to 21: {human}");
    assert!(!human.contains('\u{1b}'), "plain off a terminal: {human}");
    let console = Arc::new(TerminalConsole::default());
    let terminal = Platform { console: console.clone(), ..platform.clone() };
    terminal.files.write(Path::new(path), source).expect("the simulated file system writes");
    assert_eq!(cli::run(&["check", path, "-format", "human"].map(str::to_owned), &terminal), 1);
    let coloured = String::from_utf8(console.0.output()).expect("output is UTF-8");
    assert!(coloured.contains("\u{1b}["), "in colour on a terminal: {coloured:?}");
    assert_eq!(ansi_strip(&coloured), human, "the colour is the only difference from the plain form");
}

/// The error `diagnostic` events of `output` the compiler wrote, a later phase's library checks left out.
fn compiler_errors(output: &str) -> Vec<serde_json::Value> {
    output
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("one JSON event a line"))
        .filter(|event| event["event"] == "diagnostic" && event["severity"] == "error" && event["source"] == "compiler")
        .collect()
}

#[test]
fn r140_a_secondary_span_in_another_file_is_labelled_in_every_form() {
    let platform = platform_with_std(Seed(0));
    let circle = "/project/shapes/circle.nl";
    let round = "/project/shapes/round.nl";
    for (path, radius) in [(circle, "1"), (round, "2")] {
        let source = format!("scope circle;\n\npub const radius: u32 = {radius};\n");
        platform.files.write(Path::new(path), source.as_bytes()).expect("the simulated file system writes");
    }
    let main = "/project/main.nl";
    let source = b"scope main;\n\nconst shapes := scope \"shapes\";\n";
    let (code, output) = check_output(&platform, main, source, "json");
    assert_eq!(code, 1, "two files of `shapes` stating `circle` is an error: {output}");
    let diagnostics = compiler_errors(&output);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    assert_eq!(spans.len(), 2, "a span at each stated name: {spans:?}");
    let mut located: Vec<(&str, bool, u64, u64, &str)> = spans
        .iter()
        .map(|span| {
            assert!(span["label"].as_str().is_some_and(|label| !label.is_empty()), "each span is labelled: {span}");
            (
                span["file"].as_str().expect("a file"),
                span["primary"].as_bool().expect("primary or not"),
                span["line"].as_u64().expect("a line"),
                span["column"].as_u64().expect("a column"),
                span["text"].as_str().expect("its text"),
            )
        })
        .collect();
    located.sort();
    let files: Vec<&str> = located.iter().map(|&(file, ..)| file).collect();
    assert_eq!(files, [circle, round], "one span in each file: {spans:?}");
    let primaries = located.iter().filter(|&&(_, primary, ..)| primary).count();
    assert_eq!(primaries, 1, "one primary span, the other secondary: {spans:?}");
    for &(file, _, line, column, text) in &located {
        assert_eq!((line, column, text), (1, 7, "circle"), "the span in {file} is its stated name");
    }
    let (code, human) = check_output(&platform, main, source, "human");
    assert_eq!(code, 1);
    for span in spans {
        let file = span["file"].as_str().expect("a file");
        assert!(human.contains(&format!("{file}:1:7\n")), "the human form locates {file}: {human}");
        let label = span["label"].as_str().expect("a label");
        let mark = if span["primary"] == true { "^^^^^^" } else { "------" };
        let underlined = format!("1 | scope circle;\n  |       {mark} {label}\n");
        assert!(human.contains(&underlined), "the human form underlines `circle` in {file}: {human}");
    }
}

#[test]
fn r140_a_fix_comes_with_its_help_in_every_form() {
    let platform = platform_with_std(Seed(0));
    let path = "/project/main.nl";
    let source = b"scope main;\n\nconst mode: u32 = 0755;\n";
    let (code, output) = check_output(&platform, path, source, "json");
    assert_eq!(code, 1, "`0755` is an error: {output}");
    let diagnostics = compiler_errors(&output);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let notes = diagnostics[0]["notes"].as_array().expect("a diagnostic carries its notes");
    let helps: Vec<&str> =
        notes.iter().filter(|note| note["kind"] == "help").filter_map(|note| note["text"].as_str()).collect();
    assert_eq!(helps.len(), 1, "the fix has one help: {notes:?}");
    assert!(!helps[0].is_empty(), "the help says what the fix does");
    let edits = diagnostics[0]["edits"].as_array().expect("a diagnostic carries its edits");
    assert_eq!(edits.len(), 1, "one fix: {edits:?}");
    let (code, human) = check_output(&platform, path, source, "human");
    assert_eq!(code, 1);
    assert!(human.contains(&format!("\nhelp: {}\n", helps[0])), "the human form heads the fix with its help: {human}");
    assert!(human.contains("3 | const mode: u32 = 0o755;\n"), "the human form shows the fixed line: {human}");
}
