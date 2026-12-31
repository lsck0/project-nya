//! The diagnostic renderer's three forms over a line index, R-140, R-336, its 10k diagnostics in colour under 10 ms,
//! and the checker's diagnostics through `nya check` in each form: candidate lists, a secondary span in another file
//! and its rendering, a fix under its help, colour on a terminal, R-140, certain and suggested edits, `nya fix` and the
//! language server's code actions, R-141, and the one-mutation suite, R-309, its pass rate held to
//! `benches/budgets.toml`; and errors that point at the code the reader wrote, R-143.

use std::path::Path;
use std::sync::Arc;

use super::check::{
    check_run, diagnostic_lines, names_all, platform_with_std, primary_of, primary_site, primary_span, program,
    span_places,
};
use frontend::diagnostic::{
    Applicability, Code, Diagnostic, FileId, LineIndex, Position, SourceView, Span, render_human, render_json,
    render_short, render_terminal,
};
use fuzz::fuzz::{DiagnosticMutationKind, diagnostic_mutation};
use harness::log::Level;
use harness::sim::{
    Clock, Console, FileSystem, Platform, Random, RealClock, RealFileSystem, Seed, SimulatedConsole,
    wall_time_clause_runs,
};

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

/// The diagnostics the renderer's budget clause renders, R-140.
const RENDERED_COUNT: u32 = 10_000;
const RENDERED_MAIN: &[u8] = b"scope main;\n\nconst report := scope \"report\";\n\nconst main := fn() {\n    let count := report.shuot(\"hello\");\n};\n";
const RENDERED_REPORT: &[u8] = b"scope report;\n\npub const shout := fn(text: String) -> u32 {\n    return 1;\n};\n";

/// The `index`th of the rendered diagnostics: a primary span in `main.nl`, a secondary one in `report.nl`, a note, and
/// a help heading a `certain` edit; each one's message differs.
fn rendered_diagnostic(index: u32) -> Diagnostic {
    let name = offset_of(RENDERED_MAIN, "shuot") as u32;
    let declared = offset_of(RENDERED_REPORT, "shout") as u32;
    Diagnostic::error(Code::MissingScopeLine, format!("diagnostic {index} of the renderer's budget"))
        .with_primary(Span::new(FileId(0), name, name + 5), "not found in `report`")
        .with_secondary(Span::new(FileId(1), declared, declared + 5), "a function of a close name")
        .with_note("candidates:\n    report.shout: fn(text: String) -> u32")
        .with_help("use the closest name")
        .with_edit(Applicability::Certain, Span::new(FileId(0), name, name + 5), "shout")
}

#[test]
fn r140_renderer_renders_10k_diagnostics_in_colour_under_10_ms() {
    let main_lines = LineIndex::new(RENDERED_MAIN);
    let report_lines = LineIndex::new(RENDERED_REPORT);
    let files = [
        SourceView { path: "/project/main.nl", source: RENDERED_MAIN, lines: &main_lines },
        SourceView { path: "/project/report.nl", source: RENDERED_REPORT, lines: &report_lines },
    ];
    let diagnostics: Vec<Diagnostic> = (0..RENDERED_COUNT).map(rendered_diagnostic).collect();
    let clock = RealClock::new();
    let start = clock.now_ns();
    let coloured: Vec<String> = diagnostics.iter().map(|diagnostic| render_terminal(diagnostic, &files)).collect();
    let elapsed_ns = clock.now_ns() - start;
    for (diagnostic, coloured) in diagnostics.iter().zip(&coloured) {
        assert!(coloured.contains("\u{1b}["), "colour on a terminal: {coloured}");
        assert_eq!(colour_stripped(coloured), render_human(diagnostic, &files), "the plain form with colour added");
    }
    if wall_time_clause_runs("r140_renderer_renders_10k_diagnostics_in_colour_under_10_ms", &Platform::real()) {
        assert!(elapsed_ns < 10_000_000, "10k diagnostics rendered in {elapsed_ns} ns, over 10 ms");
    }
}

#[test]
fn line_index_columns_count_bytes_from_one() {
    let lines = LineIndex::new("é\nx".as_bytes());
    assert_eq!(lines.position(2), Position { line: 1, column: 3 });
    assert_eq!(lines.position(3), Position { line: 2, column: 1 });
}

/// The lines of a text whose length and line breaks take every place in a block of bytes, beside the bytes that differ
/// from a line break in one bit, among them the high one.
#[test]
fn line_index_finds_each_line_break_wherever_it_stands() {
    let mut random = Random::from_seed(Seed(0x6c69_6e65));
    let bytes = [b'\n', b'\n' | 0x80, b'\n' ^ 1, b'\n' ^ 2, 0, 0x7f, 0x80, 0xff];
    for length in 0..200 {
        let source: Vec<u8> = (0..length).map(|_| bytes[random.below(bytes.len() as u64) as usize]).collect();
        let lines = LineIndex::new(&source);
        let mut start = 0;
        for (number, line) in (1..).zip(source.split(|&byte| byte == b'\n')) {
            let end = start + u32::try_from(line.len()).expect("a short line");
            assert_eq!(lines.line_range(number), (start, end), "line {number} of {source:?}");
            start = end + 1;
        }
        assert_eq!(lines.line_count() as usize, source.split(|&byte| byte == b'\n').count(), "{source:?}");
    }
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

    fn output_error(&self) -> Option<String> {
        self.0.output_error()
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
fn a_second_language_item_names_the_first_in_its_own_file() {
    let platform = platform_with_std(Seed(0));
    let core_path = Path::new(super::check::CORE_PATH);
    let core = platform.files.read(core_path).expect("the prelude reads");
    let extra_path = Path::new(super::check::STD_PATH).join("extra.nl");
    let extra = b"scope extra;\n\n@lang(.void)\npub const nothing := struct {};\n";
    platform.files.write(&extra_path, extra).expect("the simulated file system writes");
    let source = b"scope main;\n\nconst extra := scope \"std/extra\";\nconst Nothing := extra.nothing;\n";
    let (code, output) = check_output(&platform, MAIN_PATH, source, "json");
    let diagnostics = compiler_errors(&output);
    assert_eq!((code, diagnostics.len()), (1, 1), "one second declaration: {output}");
    let primary = primary_span(&diagnostics[0]);
    assert_eq!((primary["file"].as_str(), primary["line"].as_u64()), (extra_path.to_str(), Some(3)), "{primary}");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    let first = spans.iter().find(|span| span["primary"] == false).expect("the first declaration's span");
    let declared = offset_of(&core, "void := struct");
    assert_eq!(first["file"].as_str(), core_path.to_str());
    assert_eq!((first["byte_start"].as_u64(), first["text"].as_str()), (Some(declared), Some("void")), "{first}");
    let (_, short) = check_output(&platform, MAIN_PATH, source, "short");
    let noted = format!("    {}:{}:{}: note: ", core_path.display(), first["line"], first["column"]);
    assert_eq!(short.lines().filter(|line| line.starts_with(&noted)).count(), 1, "one note line: {short}");
}

/// The one error of `source` beside `area.nl`, whose `measure` takes a `u8` second and whose `narrow` a `u8`.
fn area_error(source: &str) -> serde_json::Value {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(AREA_PATH), AREA_SOURCE).expect("the simulated file system writes");
    let source = format!("scope main;\n\nconst area := scope \"area\";\n\n{source}");
    let (code, output) = check_output(&platform, MAIN_PATH, source.as_bytes(), "json");
    let mut diagnostics = compiler_errors(&output);
    assert_eq!((code, diagnostics.len()), (1, 1), "one mismatch: {output}");
    diagnostics.remove(0)
}

const AREA_PATH: &str = "/project/area.nl";
const AREA_SOURCE: &[u8] = b"scope area;\n\npub const measure := fn(width: u8, height: u8) -> u8 {\n    return width;\n};\n\npub const narrow := fn(value: u8) -> u8 {\n    return value;\n};\n\npub const flag := fn(ready: b8) -> u8 {\n    return 1;\n};\n";

/// The secondary spans as `(file, byte_start, byte_end, text, label)`.
fn secondary_spans(diagnostic: &serde_json::Value) -> Vec<(&str, u64, u64, &str, &str)> {
    let spans = diagnostic["spans"].as_array().expect("spans");
    spans
        .iter()
        .filter(|span| span["primary"] == false)
        .map(|span| {
            let text = |name: &str| span[name].as_str().expect("a text field");
            let byte = |name: &str| span[name].as_u64().expect("a byte offset");
            (text("file"), byte("byte_start"), byte("byte_end"), text("text"), text("label"))
        })
        .collect()
}

#[test]
fn a_mismatched_argument_names_the_parameter_in_its_own_file() {
    let parameter = |text: &'static str| {
        let start = offset_of(AREA_SOURCE, text);
        vec![(AREA_PATH, start, start + text.len() as u64, text, "the parameter it is passed to")]
    };
    // The argument itself, the same behind parentheses, and a mismatch inside a nested call, whose own parameter is
    // the only one named.
    for (argument, named) in [("wide", "height: u8"), ("((wide))", "height: u8"), ("area.narrow(wide)", "value: u8")] {
        let source =
            format!("const f := fn(small: u8, wide: u64) -> u8 {{\n    return area.measure(small, {argument});\n}};\n");
        let diagnostic = area_error(&source);
        assert!(primary_span(&diagnostic)["text"].as_str().is_some_and(|text| text.contains("wide")), "{diagnostic}");
        assert_eq!(secondary_spans(&diagnostic), parameter(named), "of `{argument}`");
    }
    // A negative literal is one argument, its `-` in the span, R-143.
    for literal in ["5", "-5"] {
        let diagnostic = area_error(&format!("const f := fn() -> u8 {{\n    return area.flag({literal});\n}};\n"));
        assert_eq!(primary_span(&diagnostic)["text"], literal, "{diagnostic}");
        assert_eq!(secondary_spans(&diagnostic), parameter("ready: b8"), "of `{literal}`");
    }
}

/// Several errors in two files, one naming a place in the other, print the same bytes in every form whatever threads
/// or schedule checked them.
#[test]
fn every_form_prints_the_same_at_each_thread_count_and_schedule() {
    let platform = platform_with_std(Seed(0));
    let area = [AREA_SOURCE, b"\npub const broken := fn(value: u64) -> u8 {\n    return u8.(value);\n};\n"].concat();
    platform.files.write(Path::new(AREA_PATH), &area).expect("the simulated file system writes");
    let source = b"scope main;\r\n\r\nconst area := scope \"area\";\r\n\r\nconst f := fn(wide: u64) -> u8 {\r\n    \
                   return area.measure(1,\r\n        wide);\r\n};\r\n\r\nconst g := fn() -> u8 {\r\n    return \
                   missing;\r\n};\r\n";
    platform.files.write(Path::new(MAIN_PATH), source).expect("the simulated file system writes");
    let output = |format: &str, flag: &str, value: &str| {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform.clone() };
        let arguments = ["check", MAIN_PATH, "-format", format, flag, value].map(str::to_owned);
        assert_eq!(cli::run(&arguments, &platform), 1, "{format} {flag} {value}");
        let text = String::from_utf8(console.output()).expect("output is UTF-8");
        // The summary, the last line, carries the run's time.
        text.trim_end().rsplit_once('\n').expect("diagnostics before the summary").0.to_owned()
    };
    for format in ["human", "short", "json"] {
        let reference = output(format, "-compiler_threads", "1");
        assert_eq!(reference.matches("N00").count(), 3, "three errors: {reference}");
        assert!(reference.contains(AREA_PATH), "{reference}");
        for threads in ["2", "8"] {
            assert_eq!(output(format, "-compiler_threads", threads), reference, "at {threads} threads");
        }
        for seed in 0..20 {
            let seed = seed.to_string();
            assert_eq!(output(format, "-compiler_seed", &seed), reference, "under schedule {seed}");
        }
    }
}

#[test]
fn a_missing_semicolon_carries_its_help_in_every_form() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst a: u8 = 3";
    let (code, output) = check_output(&platform, MAIN_PATH, source, "json");
    let diagnostics = compiler_errors(&output);
    assert_eq!((code, diagnostics.len()), (1, 1), "{output}");
    assert_eq!(diagnostics[0]["edits"].as_array().map(Vec::len), Some(1), "{output}");
    assert_eq!(notes_text(&diagnostics[0]), "insert the missing `;`");
    let (_, human) = check_output(&platform, MAIN_PATH, source, "human");
    assert!(human.contains("\nhelp: insert the missing `;`\n"), "{human}");
}

#[test]
fn r140_a_fix_comes_with_its_help_in_every_form() {
    let platform = platform_with_std(Seed(0));
    let path = "/project/main.nl";
    let source = b"scope main;\n\nconst mode: u32 = 5.;\n";
    let (code, output) = check_output(&platform, path, source, "json");
    assert_eq!(code, 1, "`5.` is an error: {output}");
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
    assert!(human.contains("3 | const mode: u32 = 5.0;\n"), "the human form shows the fixed line: {human}");
}

#[test]
fn a_number_with_a_leading_zero_shows_each_reading_under_its_own_help() {
    let source = b"scope main;\n\nconst mode: u32 = 0010;\n";
    let (code, human) = check_output(&platform_with_std(Seed(0)), "/project/main.nl", source, "human");
    assert_eq!(code, 1, "{human}");
    let decimal = human.find("\nhelp: write the decimal `10`\n").expect("the decimal reading has its help");
    let octal = human.find("\nhelp: write the octal `0o10`\n").expect("the octal reading has its help");
    assert!(decimal < octal, "{human}");
    assert!(human[decimal..octal].contains("3 | const mode: u32 = 10;\n"), "{human}");
    assert!(human[octal..].contains("3 | const mode: u32 = 0o10;\n"), "{human}");
}

// ------------------------------------------------------------------------------------------- the checker's diagnostics

const MAIN_PATH: &str = "/project/main.nl";

/// The texts of a diagnostic's notes and help, one a line.
fn notes_text(diagnostic: &serde_json::Value) -> String {
    let notes = diagnostic["notes"].as_array().expect("a diagnostic carries notes");
    notes.iter().map(|note| note["text"].as_str().expect("a note has text")).collect::<Vec<_>>().join("\n")
}

/// The byte offset of the first `needle` in `source`.
fn offset_of(source: &[u8], needle: &str) -> u64 {
    source.windows(needle.len()).position(|window| window == needle.as_bytes()).expect("the needle is in the source")
        as u64
}

/// The `certain` edits of every diagnostic, each `(byte_start, byte_end, text)`, all in `MAIN_PATH`.
fn certain_edits(diagnostics: &[serde_json::Value]) -> Vec<(u64, u64, String)> {
    edits_of(diagnostics, "certain")
}

/// The edits of `applicability` of every diagnostic, each `(byte_start, byte_end, text)`, all in `MAIN_PATH`.
fn edits_of(diagnostics: &[serde_json::Value], applicability: &str) -> Vec<(u64, u64, String)> {
    let mut edits = Vec::new();
    for diagnostic in diagnostics {
        for edit in diagnostic["edits"].as_array().expect("a diagnostic carries edits") {
            if edit["applicability"] != applicability {
                continue;
            }
            assert_eq!(edit["span"]["file"], MAIN_PATH, "the edit is in the checked file: {edit}");
            let start = edit["span"]["byte_start"].as_u64().expect("an edit's start");
            let end = edit["span"]["byte_end"].as_u64().expect("an edit's end");
            edits.push((start, end, edit["text"].as_str().expect("an edit's text").to_owned()));
        }
    }
    edits
}

/// `source` with `edits` applied, the last first so each range still names the bytes it was made for.
fn edits_apply(source: &[u8], edits: &[(u64, u64, String)]) -> Vec<u8> {
    let mut sorted = edits.to_vec();
    sorted.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut applied = source.to_vec();
    for (start, end, text) in sorted {
        applied.splice(start as usize..end as usize, text.bytes());
    }
    applied
}

/// Whether a diagnostic's notes hold a help note, which heads its edits, R-140, R-141.
fn has_help(diagnostic: &serde_json::Value) -> bool {
    diagnostic["notes"].as_array().is_some_and(|notes| notes.iter().any(|note| note["kind"] == "help"))
}

#[test]
fn r140_unresolved_field_lists_candidates_of_its_kind_closest_first() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst Hero := struct {\n    marker_abbb: u32;\n    marker_aabb: u32;\n    marker_aaab: u32;\n};\n\nconst marker_aaac := fn() -> u32 {\n    return 0;\n};\n\nconst marked := fn(hero: Hero) -> u32 {\n    return hero.marker_aaaa;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved field: {diagnostics:?}");
    let primary = primary_of(&diagnostics[0]);
    assert_eq!(primary["text"], "marker_aaaa", "the error is at the field name: {primary}");
    assert_eq!(primary["line"].as_u64(), Some(14));
    let notes = notes_text(&diagnostics[0]);
    let positions: Vec<Option<usize>> =
        ["marker_aaab", "marker_aabb", "marker_abbb"].iter().map(|name| notes.find(name)).collect();
    assert!(positions.iter().all(Option::is_some), "every field of `Hero` is a candidate: {notes}");
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "closest first: {notes}");
    assert!(!notes.contains("marker_aaac"), "a function is no candidate for a field: {notes}");
}

#[test]
fn r140_candidate_list_caps_at_32_with_the_count_beyond() {
    let platform = platform_with_std(Seed(0));
    let names: Vec<String> = "abcdefgh"
        .chars()
        .flat_map(|first| "abcde".chars().map(move |second| format!("slot_{first}{second}")))
        .collect();
    assert_eq!(names.len(), 40);
    let fields: String = names.iter().map(|name| format!("    {name}: u32;\n")).collect();
    let source = format!(
        "scope main;\n\nconst Bag := struct {{\n{fields}}};\n\nconst first := fn(bag: Bag) -> u32 {{\n    return bag.slot_zz;\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved field: {diagnostics:?}");
    let notes = notes_text(&diagnostics[0]);
    let listed = names.iter().filter(|name| notes.contains(name.as_str())).count();
    assert_eq!(listed, 32, "32 of the 40 fields are listed: {notes}");
    // The count follows the list: in the rest of the note holding the candidates, after the line of the last one, or
    // in the note after it when the list ends its note.
    let texts: Vec<&str> = diagnostics[0]["notes"]
        .as_array()
        .expect("a diagnostic carries notes")
        .iter()
        .map(|note| note["text"].as_str().expect("a note has text"))
        .collect();
    let holds_candidate = |line: &str| names.iter().any(|name| line.contains(name.as_str()));
    let list_note = texts.iter().position(|text| text.lines().any(holds_candidate)).expect("a note lists them");
    assert!(
        texts[list_note + 1..].iter().all(|text| !text.lines().any(holds_candidate)),
        "one note lists every candidate: {texts:?}"
    );
    let lines: Vec<&str> = texts[list_note].lines().collect();
    let last = lines.iter().rposition(|line| holds_candidate(line)).expect("the list's last line");
    let after = lines[last + 1..].join("\n");
    let beyond =
        if after.trim().is_empty() { texts.get(list_note + 1).copied().unwrap_or_default() } else { after.as_str() };
    let numbers: Vec<&str> =
        beyond.split(|character: char| !character.is_ascii_digit()).filter(|number| !number.is_empty()).collect();
    assert_eq!(numbers, vec!["8"], "the 8 fields beyond the cap are counted after the list: {texts:?}");
}

/// A second project file declaring a function, so a test pins no `std` source.
const REPORT_PATH: &str = "/project/report.nl";
const REPORT: &[u8] =
    b"scope report;\n\n/// Counts a shouted text.\npub const shout := fn(text: String) -> u32 {\n    return 1;\n};\n";

/// `platform_with_std` with `REPORT` written at `REPORT_PATH`.
fn platform_with_report() -> Platform {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(REPORT_PATH), REPORT).expect("the simulated file system writes");
    platform
}

#[test]
fn r140_unresolved_function_candidate_prints_its_type_in_source_syntax() {
    let platform = platform_with_report();
    let source = b"scope main;\n\nconst report := scope \"report\";\n\nconst main := fn() {\n    let count := report.shuot(\"hello\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved name: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["text"], "shuot");
    let notes = notes_text(&diagnostics[0]);
    assert!(
        notes.lines().any(|line| line.trim() == "report.shout: fn(text: String) -> u32"),
        "the candidate with its scope path and its type in source syntax, ready to paste: {notes}"
    );
}

/// The position of each of `names` in `notes`, every one present.
fn positions_in(notes: &str, names: &[&str]) -> Vec<usize> {
    names.iter().map(|name| notes.find(name).unwrap_or_else(|| panic!("`{name}` is a candidate: {notes}"))).collect()
}

#[test]
fn r140_unresolved_variant_lists_the_variants_closest_first() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst Mode := enum u8 {\n    idle;\n    paused;\n    running;\n    stopped;\n};\n\nconst start := fn() -> Mode {\n    return .runing;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved variant: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["text"], "runing");
    let notes = notes_text(&diagnostics[0]);
    let [running, idle, paused, stopped] = positions_in(&notes, &["running", "idle", "paused", "stopped"])[..] else {
        unreachable!("four names give four positions")
    };
    assert!(running < idle.min(paused) && idle.max(paused) < stopped, "closest first: {notes}");
}

#[test]
fn r140_unresolved_overload_lists_every_overload_with_its_type() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst scale := fn(value: u32) -> u32 {\n    return value;\n};\n\nconst scale := fn(value: u32, factor: u32) -> u32 {\n    return value * factor;\n};\n\nconst main := fn(flag: b8) {\n    let result := scale(1, flag);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "no overload fits: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["line"].as_u64(), Some(12));
    let notes = notes_text(&diagnostics[0]);
    for candidate in ["scale: fn(value: u32) -> u32", "scale: fn(value: u32, factor: u32) -> u32"] {
        assert!(notes.lines().any(|line| line.trim() == candidate), "`{candidate}` is a candidate: {notes}");
    }
}

#[test]
fn r140_unresolved_import_lists_the_scopes_closest_first() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst io := scope \"std/oi\";\n\nconst main := fn() {\n    io.println(\"hello\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "the import alone, its names silent: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["text"], "\"std/oi\"", "the error is at the path");
    let notes = notes_text(&diagnostics[0]);
    let [io, meta] = positions_in(&notes, &["std/io", "std/meta"])[..] else { unreachable!("two positions") };
    assert!(io < meta, "`std/io` is closer to `std/oi` than `std/meta`: {notes}");
}

/// A call of `report.shout` with an argument of the wrong type, its parameter in `REPORT_PATH`.
const SHOUT_FIVE: &[u8] =
    b"scope main;\n\nconst report := scope \"report\";\n\nconst main := fn() {\n    let count := report.shout(5);\n};\n";

#[test]
fn r140_secondary_span_in_another_file_carries_its_bytes() {
    let platform = platform_with_report();
    let (_, code, diagnostics) = check_run(&platform, SHOUT_FIVE);
    assert_eq!((code, diagnostics.len()), (1, 1), "an argument of the wrong type: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["text"], "5", "the error is at the argument");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    let secondary: Vec<&serde_json::Value> = spans.iter().filter(|span| span["primary"] == false).collect();
    assert_eq!(secondary.len(), 1, "the parameter is the secondary span: {spans:?}");
    let parameter = secondary[0];
    assert_eq!(parameter["file"], REPORT_PATH, "the secondary span is in `report.nl`: {parameter}");
    assert_eq!(parameter["text"], "text: String");
    let start = offset_of(REPORT, "text: String");
    assert_eq!(
        (parameter["byte_start"].as_u64(), parameter["byte_end"].as_u64()),
        (Some(start), Some(start + 12)),
        "its bytes are those of `report.nl`: {parameter}"
    );
    assert_eq!((parameter["line"].as_u64(), parameter["column"].as_u64()), (Some(4), Some(23)));
    assert!(parameter["label"].as_str().is_some_and(|label| !label.is_empty()), "it is labelled: {parameter}");
}

#[test]
fn r140_secondary_span_in_another_file_renders_its_location_and_underline() {
    let platform = platform_with_report();
    let (platform, _, diagnostics) = check_run(&platform, SHOUT_FIVE);
    assert_eq!(diagnostics.len(), 1, "an argument of the wrong type: {diagnostics:?}");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    let parameter = spans.iter().find(|span| span["primary"] == false).expect("the parameter's secondary span");
    let label = parameter["label"].as_str().expect("the secondary span's label");
    let console = Arc::new(SimulatedConsole::new());
    console_check(&platform, console.clone(), &["-format", "human"]);
    let human = String::from_utf8(console.output()).expect("the output is UTF-8");
    let rendered: Vec<&str> = human.lines().collect();
    assert!(
        rendered.iter().any(|line| line.trim_start() == "--> /project/main.nl:6:31"),
        "the primary file's location: {human}"
    );
    assert!(
        rendered.iter().any(|line| line.trim_start() == "::: /project/report.nl:4:23"),
        "the other file's location: {human}"
    );
    let source_line = rendered
        .iter()
        .position(|line| *line == "4 | pub const shout := fn(text: String) -> u32 {")
        .unwrap_or_else(|| panic!("the parameter's source line: {human}"));
    assert_eq!(
        rendered.get(source_line + 1).copied(),
        Some(format!("  | {}{} {label}", " ".repeat(22), "-".repeat(12)).as_str()),
        "the parameter underlined with `-`, its label after: {human}"
    );
}

/// `nya check MAIN_PATH <flags>` over the file `platform` holds there, writing to `console`: the exit code.
fn console_check(platform: &Platform, console: Arc<dyn Console>, flags: &[&str]) -> u8 {
    let platform = Platform { console, ..platform.clone() };
    let mut arguments = vec!["check".to_owned(), MAIN_PATH.to_owned()];
    arguments.extend(flags.iter().map(|flag| (*flag).to_owned()));
    cli::run(&arguments, &platform)
}

/// `text` without its SGR escapes, `ESC [ ... m`.
fn colour_stripped(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("\u{1b}[") {
        plain.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find('m').expect("an escape ends with `m`");
        rest = &after[end + 1..];
    }
    plain.push_str(rest);
    plain
}

#[test]
fn r140_human_is_coloured_on_a_terminal_and_plain_otherwise() {
    let platform = platform_with_report();
    let (platform, _, diagnostics) = check_run(&platform, SHOUT_FIVE);
    assert_eq!(diagnostics.len(), 1, "an argument of the wrong type: {diagnostics:?}");
    let terminal = Arc::new(TerminalConsole::default());
    assert_eq!(console_check(&platform, terminal.clone(), &[]), 1);
    let coloured = String::from_utf8(terminal.0.output()).expect("the output is UTF-8");
    let plain_console = Arc::new(SimulatedConsole::new());
    assert_eq!(console_check(&platform, plain_console.clone(), &["-format", "human"]), 1);
    let plain = String::from_utf8(plain_console.output()).expect("the output is UTF-8");
    assert!(plain.starts_with("error[N"), "the plain rendering is the human form: {plain}");
    assert!(!plain.contains('\u{1b}'), "no escape off a terminal: {plain}");
    assert!(coloured.contains("\u{1b}["), "colour on a terminal: {coloured}");
    assert_eq!(colour_stripped(&coloured), plain, "the coloured form is the plain one with colour added");
}

#[test]
fn r140_duplicate_declaration_carries_a_labelled_secondary_span() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst cap := fn() -> u32 {\n    return 1;\n};\n\nconst cap := fn() -> u32 {\n    return 2;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one duplicate declaration: {diagnostics:?}");
    let spans = diagnostics[0]["spans"].as_array().expect("spans");
    let primary = primary_of(&diagnostics[0]);
    assert_eq!(primary["line"].as_u64(), Some(7), "the error is at the second declaration: {primary}");
    let secondary: Vec<&serde_json::Value> = spans.iter().filter(|span| span["primary"] == false).collect();
    assert_eq!(secondary.len(), 1, "the first declaration is the secondary span: {spans:?}");
    assert_eq!(secondary[0]["line"].as_u64(), Some(3));
    assert_eq!(secondary[0]["file"], MAIN_PATH);
    for span in spans {
        assert!(span["text"].as_str().is_some_and(|text| text.contains("cap")), "each span covers a `cap`: {span}");
        assert!(span["label"].as_str().is_some_and(|label| !label.is_empty()), "each span is labelled: {span}");
    }
}

#[test]
fn r141_misspelt_name_gets_the_closest_name_as_a_certain_edit() {
    let platform = platform_with_std(Seed(0));
    let valid = b"scope main;\n\nconst Entity := struct {\n    health: u32;\n};\n\nconst entity_heal := fn(entity: *mut Entity, amount: u32) {\n    entity.health = entity.health + amount;\n};\n\nconst main := fn() {\n    let mut hero: Entity = .{ health = 5 };\n    entity_heal(&mut hero, 3);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, valid);
    assert_eq!((code, diagnostics.len()), (0, 0), "the valid program checks: {diagnostics:?}");
    let misspelt = String::from_utf8_lossy(valid).replace("    entity_heal(&mut", "    entity_hael(&mut").into_bytes();
    let (_, code, diagnostics) = check_run(&platform, &misspelt);
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved name: {diagnostics:?}");
    let start = offset_of(&misspelt, "entity_hael");
    assert_eq!(certain_edits(&diagnostics), vec![(start, start + 11, "entity_heal".to_owned())]);
    assert!(has_help(&diagnostics[0]), "a help note heads the edit: {}", diagnostics[0]);
    assert_eq!(edits_apply(&misspelt, &certain_edits(&diagnostics)), valid.to_vec(), "the edit restores the program");
}

#[test]
fn r141_unimported_scope_gets_its_import_as_a_certain_edit() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst main := fn() {\n    io.println(\"hello\");\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved name: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["text"], "io");
    let edits = certain_edits(&diagnostics);
    assert_eq!(edits.len(), 1, "one certain edit: {edits:?}");
    assert!(edits[0].2.contains("const io := scope \"std/io\";"), "the edit writes the import: {edits:?}");
    let fixed = edits_apply(source, &edits);
    let (_, code, diagnostics) = check_run(&platform, &fixed);
    assert_eq!((code, diagnostics.len()), (0, 0), "the fixed program checks: {diagnostics:?}");
}

#[test]
fn r141_missing_semicolon_gets_a_certain_insert() {
    let platform = platform_with_std(Seed(0));
    let valid =
        b"scope main;\n\nconst next := fn(count: u32) -> u32 {\n    let total := count + 1;\n    return total;\n};\n";
    let missing = String::from_utf8_lossy(valid).replace("count + 1;", "count + 1").into_bytes();
    let (_, code, diagnostics) = check_run(&platform, &missing);
    assert_eq!((code, diagnostics.len()), (1, 1), "one missing `;`: {diagnostics:?}");
    let end = offset_of(&missing, "count + 1") + 9;
    assert_eq!(certain_edits(&diagnostics), vec![(end, end, ";".to_owned())], "`;` inserted after the value");
    assert_eq!(edits_apply(&missing, &certain_edits(&diagnostics)), valid.to_vec());
}

#[test]
fn r141_missing_mut_gets_a_certain_insert() {
    let platform = platform_with_std(Seed(0));
    let valid = b"scope main;\n\nconst sum := fn(count: u32) -> u32 {\n    let mut total: u32 = 0;\n    total = total + count;\n    return total;\n};\n";
    let missing = String::from_utf8_lossy(valid).replace("let mut total", "let total").into_bytes();
    let (_, code, diagnostics) = check_run(&platform, &missing);
    assert_eq!((code, diagnostics.len()), (1, 1), "one assignment to a local without `mut`: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["line"].as_u64(), Some(5), "the error is at the assignment");
    let fixed = edits_apply(&missing, &certain_edits(&diagnostics));
    assert_eq!(fixed, valid.to_vec(), "the certain edit inserts `mut `: {diagnostics:?}");
}

#[test]
fn r141_nya_fix_applies_every_certain_edit() {
    let platform = platform_with_std(Seed(0));
    let valid = b"scope main;\n\nconst next := fn(count: u32) -> u32 {\n    let total := count + 1;\n    return total;\n};\n\nconst main := fn() {\n    let value := next(2);\n};\n";
    let broken = String::from_utf8_lossy(valid).replace("count + 1;", "count + 1").replace("next(2)", "nxet(2)");
    let (platform, code, diagnostics) = check_run(&platform, broken.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 2), "two independent errors: {diagnostics:?}");
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console, ..platform };
    assert_eq!(cli::run(&["fix", MAIN_PATH].map(str::to_owned), &platform), 0, "every error had a certain fix");
    let fixed = platform.files.read(Path::new(MAIN_PATH)).expect("the fixed file reads");
    assert_eq!(String::from_utf8_lossy(&fixed), String::from_utf8_lossy(valid), "`nya fix` restored the program");
}

#[test]
fn r141_tied_names_are_suggested_edits_nya_fix_never_applies() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst count_a := fn() -> u32 {\n    return 1;\n};\n\nconst count_c := fn() -> u32 {\n    return 3;\n};\n\nconst main := fn() {\n    let value := count_b();\n};\n";
    let (platform, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one unresolved name: {diagnostics:?}");
    assert_eq!(certain_edits(&diagnostics), Vec::new(), "two names tie, so neither is certain");
    let start = offset_of(source, "count_b");
    let mut suggested = edits_of(&diagnostics, "suggested");
    suggested.sort();
    assert_eq!(
        suggested,
        vec![(start, start + 7, "count_a".to_owned()), (start, start + 7, "count_c".to_owned())],
        "each tied name is a suggested edit: {diagnostics:?}"
    );
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console, ..platform };
    cli::run(&["fix", MAIN_PATH].map(str::to_owned), &platform);
    let after = platform.files.read(Path::new(MAIN_PATH)).expect("the file reads");
    assert_eq!(String::from_utf8_lossy(&after), String::from_utf8_lossy(source), "`nya fix` applies no suggested edit");
}

/// One language server message framed as LSP frames it over stdio, `Content-Length` then the JSON body.
fn lsp_frame(message: &serde_json::Value) -> Vec<u8> {
    let body = message.to_string();
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(body.as_bytes());
    frame
}

/// The JSON bodies of the frames a language server wrote, in order.
fn lsp_messages(mut output: &[u8]) -> Vec<serde_json::Value> {
    const HEADER: &[u8] = b"Content-Length: ";
    let mut messages = Vec::new();
    while !output.is_empty() {
        assert!(output.starts_with(HEADER), "a frame opens with its length: {}", String::from_utf8_lossy(output));
        let header_end = output.windows(4).position(|window| window == b"\r\n\r\n").expect("a frame's header ends");
        let length: usize = String::from_utf8_lossy(&output[HEADER.len()..header_end])
            .trim()
            .parse()
            .expect("a frame's length is a number");
        let body = &output[header_end + 4..header_end + 4 + length];
        messages.push(serde_json::from_slice(body).expect("a frame's body is JSON"));
        output = &output[header_end + 4 + length..];
    }
    messages
}

/// A misspelt name with one closest name, `totla`, whose edit is `certain`, and one tied between two, `count_b`, whose
/// two edits are `suggested`.
const CODE_ACTIONS: &str = "scope main;\n\nconst count_a := fn() -> u32 {\n    return 1;\n};\n\nconst count_c := fn() -> u32 {\n    return 3;\n};\n\nconst total := fn() -> u32 {\n    return 7;\n};\n\nconst main := fn() {\n    let value := count_b();\n    let other := totla();\n};\n";
const CODE_ACTIONS_URI: &str = "file:///project/main.nl";

#[test]
fn r141_language_server_offers_edits_as_code_actions_certain_first() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, CODE_ACTIONS.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 2), "two unresolved names: {diagnostics:?}");
    let messages = [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"processId": null, "rootUri": "file:///project", "capabilities": {}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": CODE_ACTIONS_URI, "languageId": "nya", "version": 1, "text": CODE_ACTIONS}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/codeAction", "params": {"textDocument": {"uri": CODE_ACTIONS_URI}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 18, "character": 0}}, "context": {"diagnostics": []}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}),
        serde_json::json!({"jsonrpc": "2.0", "method": "exit"}),
    ];
    let input: Vec<u8> = messages.iter().flat_map(lsp_frame).collect();
    let console = Arc::new(SimulatedConsole::with_input(input));
    let session = Platform { console: console.clone(), ..platform };
    assert_eq!(cli::run(&["lsp".to_owned()], &session), 0, "the session ends with `shutdown` and `exit`");
    let replies = lsp_messages(&console.output());
    let reply = replies.iter().find(|message| message["id"] == 2).expect("the code action request is answered");
    let actions = reply["result"].as_array().unwrap_or_else(|| panic!("the reply lists code actions: {reply}"));
    // Each action as the one text edit it makes in the open file: `(line, start, end, new text)`.
    let edits: Vec<(u64, u64, u64, String)> = actions
        .iter()
        .map(|action| {
            let changes = action["edit"]["changes"].as_object().expect("an action carries its edit");
            assert_eq!(changes.keys().collect::<Vec<_>>(), vec![CODE_ACTIONS_URI], "it edits the open file: {action}");
            let [edit] = changes[CODE_ACTIONS_URI].as_array().expect("its text edits").as_slice() else {
                panic!("one text edit an action: {action}")
            };
            let (start, end) = (&edit["range"]["start"], &edit["range"]["end"]);
            assert_eq!(start["line"], end["line"], "the edit stays on one line: {edit}");
            (
                start["line"].as_u64().expect("a line"),
                start["character"].as_u64().expect("a character"),
                end["character"].as_u64().expect("a character"),
                edit["newText"].as_str().expect("its text").to_owned(),
            )
        })
        .collect();
    assert_eq!(edits.len(), 3, "the certain edit and the two suggested ones: {actions:?}");
    assert_eq!(edits[0], (16, 17, 22, "total".to_owned()), "the certain edit is offered first: {actions:?}");
    let mut suggested = edits[1..].to_vec();
    suggested.sort();
    assert_eq!(
        suggested,
        vec![(15, 17, 24, "count_a".to_owned()), (15, 17, 24, "count_c".to_owned())],
        "the suggested edits follow it: {actions:?}"
    );
}

/// Every edit whose text holds `needle`, whatever its applicability, each `(byte_start, byte_end, text)`.
fn edits_holding(diagnostics: &[serde_json::Value], needle: &str) -> Vec<(u64, u64, String)> {
    let mut edits = certain_edits(diagnostics);
    edits.extend(edits_of(diagnostics, "suggested"));
    edits.retain(|edit| edit.2.contains(needle));
    edits
}

/// `edits` applied to `source` give a program that checks on `platform`.
fn edits_restore_assert(platform: &Platform, source: &[u8], edits: &[(u64, u64, String)]) {
    let fixed = edits_apply(source, edits);
    let (_, code, diagnostics) = check_run(platform, &fixed);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "the fixed program checks: {}\n{diagnostics:?}",
        String::from_utf8_lossy(&fixed)
    );
}

#[test]
fn r141_missing_field_gets_a_certain_insert() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst Point := struct {\n    x: s32;\n    y: s32;\n};\n\nconst origin := fn() -> Point {\n    return .{ x = 0 };\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "one missing field: {diagnostics:?}");
    let edits = certain_edits(&diagnostics);
    assert_eq!(edits.len(), 1, "one certain edit: {edits:?}");
    assert!(edits[0].2.contains("y = "), "the edit inserts the missing field: {edits:?}");
    assert_eq!(edits[0].0, edits[0].1, "an insert replaces nothing: {edits:?}");
    edits_restore_assert(&platform, source, &edits);
}

#[test]
fn r141_untyped_literal_gets_its_type_written() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst Point := struct {\n    x: s32;\n    y: s32;\n};\n\nconst first := fn() -> s32 {\n    let point := .{ x = 1, y = 2 };\n    return point.x;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "a `.{{ }}` where no type is expected: {diagnostics:?}");
    let start = offset_of(source, ".{ x = 1");
    assert_eq!(edits_holding(&diagnostics, "Point"), vec![(start, start, "Point".to_owned())], "`T.{{ ... }}`");
    edits_restore_assert(&platform, source, &edits_holding(&diagnostics, "Point"));
}

/// Asserts a `number` given for a `Meters` over it, whose unimported scope declares the conversion, is one error at the
/// argument with an edit that imports that scope, R-279.
fn assert_unimported_implicit_imported(number: &str) {
    let platform = platform_with_std(Seed(0));
    let units = format!(
        "scope units;\n\npub const Meters := struct {{\n    value: {number};\n}};\n\npub const span := fn(length: Meters) -> {number} {{\n    return length.value;\n}};\n"
    );
    let convert = format!(
        "scope convert;\n\nconst units := scope \"units\";\n\n@implicit\npub const meters := fn(value: {number}) -> units.Meters {{\n    return .{{ value = value }};\n}};\n"
    );
    platform.files.write(Path::new("/project/units.nl"), units.as_bytes()).expect("the simulated file system writes");
    platform
        .files
        .write(Path::new("/project/convert.nl"), convert.as_bytes())
        .expect("the simulated file system writes");
    let source = format!(
        "scope main;\n\nconst units := scope \"units\";\n\nconst measured := fn(length: {number}) -> {number} {{\n    return units.span(length);\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a `{number}` for a `Meters`: {diagnostics:?}");
    assert_eq!(primary_of(&diagnostics[0])["text"], "length", "the error is at the argument");
    let edits = edits_holding(&diagnostics, "const convert := scope \"convert\";");
    assert_eq!(edits.len(), 1, "the edit writes the import of the conversion's scope: {diagnostics:?}");
    edits_restore_assert(&platform, source.as_bytes(), &edits);
}

#[test]
fn r141_unimported_implicit_gets_its_import() {
    assert_unimported_implicit_imported("u32");
}

#[test]
fn r141_unimported_implicit_from_a_float_gets_its_import() {
    assert_unimported_implicit_imported("f64");
}

/// A deleted token's empty range overlaps a span that touches it; any other range overlaps by sharing a byte.
fn overlaps(span_start: u64, span_end: u64, start: u64, end: u64) -> bool {
    if start == end { span_start <= start && start <= span_end } else { span_start < end && start < span_end }
}

#[test]
fn r309_one_mutation_suite_meets_its_pass_rate() {
    const CASES: u64 = 10_000;
    let platform = platform_with_std(Seed(0));
    let mut passed = 0_u64;
    let mut kinds_seen = Vec::new();
    let (mut renames, mut renames_named) = (0_u64, 0_u64);
    let mut failing_seeds = Vec::new();
    for seed in 0..CASES {
        let case = diagnostic_mutation(Seed(seed));
        if !kinds_seen.contains(&case.kind) {
            kinds_seen.push(case.kind);
        }
        let (_, code, diagnostics) = check_run(&platform, &case.original);
        assert_eq!((code, diagnostics.len()), (0, 0), "seed {seed}: the original program checks: {diagnostics:?}");
        let (_, _, diagnostics) = check_run(&platform, &case.mutated);
        if case.kind == DiagnosticMutationKind::Rename {
            renames += 1;
            let name = case.original_name.as_deref().expect("a rename names its original");
            if diagnostics.len() == 1 && notes_text(&diagnostics[0]).contains(name) {
                renames_named += 1;
            }
        }
        let one = diagnostics.len() == 1;
        let located = one && {
            let primary = primary_of(&diagnostics[0]);
            let start = primary["byte_start"].as_u64().expect("a span's start");
            let end = primary["byte_end"].as_u64().expect("a span's end");
            primary["file"] == MAIN_PATH
                && overlaps(start, end, u64::from(case.mutated_start), u64::from(case.mutated_end))
        };
        // Where the mutation has a certain fix, applying the diagnostic's certain edits restores a program that checks.
        let fixed = !case.fix_certain || {
            let edits = certain_edits(&diagnostics);
            let (_, code, after) = check_run(&platform, &edits_apply(&case.mutated, &edits));
            !edits.is_empty() && code == 0 && after.is_empty()
        };
        if one && located && fixed {
            passed += 1;
        } else if failing_seeds.len() < 16 {
            failing_seeds.push(seed);
        }
    }
    assert_eq!(kinds_seen.len(), 4, "every mutation kind is drawn: {kinds_seen:?}");
    assert!(renames > 0, "renames are drawn");
    let pass_rate_min = mutation_pass_rate_min();
    let rate = passed as f64 / CASES as f64;
    let named = renames_named as f64 / renames as f64;
    // Both rates in basis points, on every run, the second tracked beside the budgeted first.
    harness::log!(Level::Info, "diagnostics.mutation_rates", passed * 10_000 / CASES, renames_named * 10_000 / renames);
    assert!(
        rate >= pass_rate_min,
        "pass rate {rate:.4} under {pass_rate_min}, rename candidates naming the original {named:.4}; first failing seeds {failing_seeds:?}"
    );
}

/// R-309's pass rate budget, `[diagnostics] one_mutation_pass_rate` of `benches/budgets.toml`, PROJECT_SPEC,
/// Development.
fn mutation_pass_rate_min() -> f64 {
    let budgets = RealFileSystem::new().read(Path::new("benches/budgets.toml")).expect("benches/budgets.toml reads");
    let budgets: toml::Table = String::from_utf8_lossy(&budgets).parse().expect("benches/budgets.toml is TOML");
    budgets
        .get("diagnostics")
        .and_then(|diagnostics| diagnostics.get("one_mutation_pass_rate"))
        .and_then(toml::Value::as_float)
        .expect("`[diagnostics] one_mutation_pass_rate` holds R-309's budget")
}
/// Whether a line of the diagnostic holds `word` whole, between characters that are no part of a name.
fn names_word(diagnostic: &serde_json::Value, word: &str) -> bool {
    diagnostic_lines(diagnostic).iter().any(|line| {
        line.split(|character: char| !(character.is_alphanumeric() || character == '_')).any(|part| part == word)
    })
}

#[test]
fn r143_failed_bound_names_the_clause_at_the_call() {
    let platform = platform_with_std(Seed(0));
    let mut lines = vec![
        "scope main;",
        "",
        "const first := fn(left: $T, right: $T) -> T",
        "requires T: Integer",
        "{",
        "    return left - right;",
        "};",
        "",
        "const main := fn() {",
    ];
    let mut integers = lines.clone();
    integers.extend(["    let one: u32 = 1;", "    let small := first(one, one);", "};"]);
    let (_, code, diagnostics) = check_run(&platform, &program(&integers));
    assert_eq!((code, diagnostics.len()), (0, 0), "`u32` is an `Integer`: {diagnostics:?}");
    lines.extend(["    let text: String = \"left\";", "    let name := first(text, text);", "};"]);
    let (_, code, diagnostics) = check_run(&platform, &program(&lines));
    assert_eq!((code, diagnostics.len()), (1, 1), "`String` fails the bound: {diagnostics:?}");
    let (line, column, _) = primary_site(&diagnostics[0]);
    assert_eq!((line, column), (11, 17), "the error is at the call, never in the instantiated body");
    assert!(names_all(&diagnostics[0], &["T: Integer"]), "it names the clause: {diagnostics:?}");
    let body: Vec<(String, u64)> = span_places(&diagnostics[0])
        .into_iter()
        .filter(|(file, line)| file == "main.nl" && (5..=7).contains(line))
        .collect();
    assert_eq!(body, Vec::new(), "no span lies in the instantiated body of `first`: {diagnostics:?}");
}

#[test]
fn r143_error_inside_an_expansion_points_at_the_code_as_written() {
    let platform = platform_with_std(Seed(0));
    let mut lines = vec![
        "scope main;",
        "",
        "const add := fn(left: u32, right: u32) -> u32 {",
        "    return left + right;",
        "};",
        "",
        "const main := fn() {",
        "    let total: u32 = 3;",
    ];
    let mut written = lines.clone();
    written.extend([
        "    let sum: u32 = total |> add(4);",
        "    if total == 3 {",
        "        let same: u32 = total;",
        "    }",
        "};",
    ]);
    let (_, code, diagnostics) = check_run(&platform, &program(&written));
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let mut piped = lines.clone();
    piped.extend(["    let sum: u32 = total |> add(\"four\");", "};"]);
    let (_, code, diagnostics) = check_run(&platform, &program(&piped));
    assert_eq!((code, diagnostics.len()), (1, 1), "a `String` for a `u32` through `|>`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (9, 33, "\"four\""), "the error is at the argument as written");
    assert!(names_all(&diagnostics[0], &["|>"]), "it names the form as written, `|>`: {diagnostics:?}");
    assert!(
        !names_all(&diagnostics[0], &["add(total"]),
        "a prelude form shows no expansion, `add(total, \"four\")`: {diagnostics:?}"
    );
    lines.extend(["    if total {", "        let same: u32 = total;", "    }", "};"]);
    let (_, code, diagnostics) = check_run(&platform, &program(&lines));
    assert_eq!((code, diagnostics.len()), (1, 1), "a `u32` for `if`'s `b8`: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (9, 8, "total"), "the error is at the condition as written");
    assert!(names_word(&diagnostics[0], "if"), "it names the form as written, `if`: {diagnostics:?}");
    assert!(!names_word(&diagnostics[0], "switch"), "a prelude form shows no expansion into `switch`: {diagnostics:?}");
}

#[test]
fn r143_compile_time_error_carries_the_compile_time_call_stack() {
    let platform = platform_with_std(Seed(0));
    let source = |divisor: &'static str| {
        program(&[
            "scope main;",
            "",
            "const inner := fn(divisor: u32) -> u32 {",
            "    return 10 / divisor;",
            "};",
            "",
            "const outer := fn(divisor: u32) -> u32 {",
            "    return inner(divisor);",
            "};",
            "",
            divisor,
            "",
            "const main := fn() {",
            "    let ratio: u32 = RATIO;",
            "};",
        ])
    };
    let (_, code, diagnostics) = check_run(&platform, &source("const RATIO := outer(5);"));
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &source("const RATIO := outer(0);"));
    assert_eq!((code, diagnostics.len()), (1, 1), "a trap while compiling is one error: {diagnostics:?}");
    assert!(names_all(&diagnostics[0], &["division"]), "it names the trap's kind: {diagnostics:?}");
    let lines = diagnostic_lines(&diagnostics[0]);
    let inner = lines.iter().position(|line| line.starts_with("/project/main.nl:4:") && line.ends_with(" inner"));
    let outer = lines.iter().position(|line| line == "/project/main.nl:8:12 outer");
    assert!(inner.is_some() && outer.is_some(), "one frame a line, `path:line:column function`: {lines:?}");
    assert!(inner < outer, "innermost first: {lines:?}");
}

#[test]
fn r143_exhaustiveness_error_shows_the_path_that_breaks_it() {
    let platform = platform_with_std(Seed(0));
    let source = |arm: Option<&'static str>| {
        let mut lines = vec![
            "scope main;",
            "",
            "const Color := enum {",
            "    red;",
            "    green;",
            "    blue;",
            "};",
            "",
            "const code := fn(color: ?Color) -> u32 {",
            "    return switch color {",
            "        case .some(.red): { 1 };",
            "        case .some(.green): { 2 };",
        ];
        lines.extend(arm);
        lines.extend(["        case .none: { 0 };", "    };", "};"]);
        program(&lines)
    };
    let (_, code, diagnostics) = check_run(&platform, &source(Some("        case .some(.blue): { 3 };")));
    assert_eq!((code, diagnostics.len()), (0, 0), "every value is covered: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &source(None));
    assert_eq!((code, diagnostics.len()), (1, 1), "`.some(.blue)` reaches no arm: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (10, 12, "switch"), "the error is at the switch");
    assert!(names_all(&diagnostics[0], &[".some(.blue)"]), "it shows the uncovered path: {diagnostics:?}");
}

#[test]
fn r143_initialization_error_shows_the_path_that_breaks_it() {
    let platform = platform_with_std(Seed(0));
    let source = |last: Option<&'static str>| {
        let mut lines = vec![
            "scope main;",
            "",
            "const found_or_stop := fn(value: ?u32, strict: b8) -> u32 {",
            "    let .some(found) := value else {",
            "        if strict {",
            "            return 0;",
            "        }",
        ];
        lines.extend(last);
        lines.extend(["    };", "    return found;", "};"]);
        program(&lines)
    };
    let (_, code, diagnostics) = check_run(&platform, &source(Some("        return 1;")));
    assert_eq!((code, diagnostics.len()), (0, 0), "every path of the `else` ends: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &source(None));
    assert_eq!((code, diagnostics.len()), (1, 1), "`strict` false leaves `found` unbound: {diagnostics:?}");
    let (line, column, text) = primary_site(&diagnostics[0]);
    assert_eq!((line, column, text.as_str()), (4, 31, "else"), "the error is at the `else` that must end its path");
    let path_lines: Vec<u64> = diagnostics[0]["spans"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|span| span["primary"] != true)
        .filter_map(|span| span["line"].as_u64())
        .collect();
    assert_eq!(path_lines, vec![5], "the path is `if strict` taken false: {diagnostics:?}");
}

/// The human form of the diagnostics of `source`, one string.
fn human_of(source: &[u8]) -> String {
    let lines = LineIndex::new(source);
    let files = [SourceView { path: "main.nl", source, lines: &lines }];
    let tree = frontend::syntax::parse(source, FileId(0), "main");
    tree.diagnostics.iter().map(|diagnostic| render_human(diagnostic, &files)).collect()
}

/// R-140: columns count bytes, so a line is cut at them before its invalid bytes become replacement characters.
#[test]
fn render_human_underlines_and_edits_after_invalid_bytes_where_they_are() {
    let human = human_of(b"scope main;\nconst a := \"\xff\xff\xff\" 1;\n");
    let expected = " --> main.nl:2:17\n  |\n2 | const a := \"\u{FFFD}\u{FFFD}\u{FFFD}\" 1;\n  |                 ^ expected `;`\n\
                    help: insert the missing `;`\n  |\n2 | const a := \"\u{FFFD}\u{FFFD}\u{FFFD}\"; 1;\n  |                 ~\n  |\n\n";
    assert!(human.ends_with(expected), "{human}");
}

/// R-140: whole lines an edit deletes stand as `-` lines, and one help over several edits prints once.
#[test]
fn render_human_shows_deleted_lines_and_a_shared_help_once() {
    let moved = human_of(b"const a := 1;\nscope main;\nconst b := 2;\n");
    let expected = "help: move the scope line up\n  |\n1 + scope main;\n  |\n2 - scope main;\n  |\n\n";
    assert!(moved.ends_with(expected), "{moved}");
    assert_eq!(moved.matches("help:").count(), 1, "{moved}");
    let last = human_of(b"const a := 1;\nscope main;\n@single");
    let expected =
        "help: move the scope line up\n  |\n1 + scope main;\n2 + @single\n  |\n2 - scope main;\n3 - @single\n  |\n\n";
    assert!(last.ends_with(expected), "{last}");
    for (indent, line) in [("", ";"), ("    ", "    ;"), ("  ", "  ;  ")] {
        let emptied = human_of(format!("scope main;\nconst main := fn() {{\n{indent}{{}}\n{line}\n}};\n").as_bytes());
        let expected = format!("help: delete the `;`\n  |\n4 - {line}\n  |\n\n");
        assert!(emptied.ends_with(&expected), "{emptied}");
    }
    let source = b"/// a\n// b\n/// c\nscope main;\n";
    let shared = human_of(source);
    let expected = "help: make it file documentation, `//!`\n  |\n1 | //! a\n  | ~~~\n  |\n3 | //! c\n  | ~~~\n  |\n\n";
    assert!(shared.ends_with(expected), "{shared}");
}
