//! Diagnostics and the compiler's own renderer, R-140: a severity, a stable code, a message, labelled spans in any
//! file, notes, help and edits, rendered over a per-file line index in the forms of R-336, `human` in rustc's layout
//! without colour, `short` one line per diagnostic and `json` one `diagnostic` event. The event schema of R-336 and
//! its one renderer live here too, so every event of every command, a diagnostic among them, renders through
//! `Event::render`.

use std::borrow::Cow;
use std::fmt;
use std::fmt::Write as _;

use serde_json::{Map, Value, json};

// ----------------------------------------------------------------------------------------------------------- events

/// The envelope version of every `-format json` event, R-336.
pub const JSON_VERSION: u64 = 1;

/// The three forms of R-336.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Human,
    Short,
    Json,
}

impl Format {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "human" => Some(Self::Human),
            "short" => Some(Self::Short),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

/// One event kind of the schema: its name and the fields every event of it carries beside the envelope.
pub struct EventKind {
    pub name: &'static str,
    pub fields: &'static [&'static str],
}

/// The schema of R-336, one row per event kind that has landed.
pub const EVENT_KINDS: &[EventKind] = &[
    EventKind { name: "diagnostic", fields: &["severity", "code", "message", "spans", "notes", "edits", "source"] },
    EventKind { name: "difference", fields: &["file", "line", "column"] },
    EventKind { name: "dump", fields: &["stage"] },
    EventKind { name: "output", fields: &["stream", "text"] },
    EventKind { name: "query", fields: &["kind", "answer"] },
    EventKind { name: "help", fields: &["text"] },
    EventKind { name: "version", fields: &["commit", "dirty", "built", "mode"] },
    EventKind { name: "summary", fields: &["command", "exit_code", "counts", "time_ms", "trust"] },
];

/// The fields of every span of a `diagnostic` event, R-336.
pub const SPAN_FIELDS: &[&str] =
    &["file", "byte_start", "byte_end", "line", "column", "end_line", "end_column", "text", "label", "primary"];

pub fn event_kind(name: &str) -> Option<&'static EventKind> {
    EVENT_KINDS.iter().find(|kind| kind.name == name)
}

/// One event of R-336: its kind, its fields under `json`, and the text it writes under `short` and `human`, each
/// newline ended and empty for none.
#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    pub kind: &'static str,
    pub fields: Map<String, Value>,
    pub short: String,
    pub human: String,
}

impl Event {
    /// An event whose `short` and `human` forms are the one `line`, none when it is empty.
    pub fn new(kind: &'static str, fields: Map<String, Value>, line: &str) -> Self {
        let text = if line.is_empty() { String::new() } else { format!("{line}\n") };
        Self { kind, fields, short: text.clone(), human: text }
    }

    /// The event under its envelope, `{"nya":1,"event":<kind>,...}`.
    pub fn json(&self) -> Value {
        let mut object = Map::new();
        object.insert("nya".to_owned(), JSON_VERSION.into());
        object.insert("event".to_owned(), self.kind.into());
        object.extend(self.fields.clone());
        Value::Object(object)
    }

    /// The event in `format`; empty when the form shows nothing for it.
    pub fn render(&self, format: Format) -> String {
        match format {
            Format::Json => {
                let mut line = self.json().to_string();
                line.push('\n');
                line
            }
            Format::Short => self.short.clone(),
            Format::Human => self.human.clone(),
        }
    }
}

/// A file of the session, the index of its `SourceView` in the slice a renderer is given.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct FileId(pub u32);

/// The bytes `start..end` of one file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(file: FileId, start: u32, end: u32) -> Self {
        Self { file, start, end: end.max(start) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// Every diagnostic code, `N` and four digits, allocated in order of first use from `N0001` and never reused, R-145.
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Code {
    /// A file whose first line that is not a comment is no scope line, its fix inserting `scope <file stem>;`, R-238.
    MissingScopeLine = 1,
    /// A source file that exists and cannot be read, carrying the OS error, R-380.
    ReadFailed = 2,
    /// A token the grammar does not take where it stands, a missing `;` with its insert among them, R-027, R-141.
    UnexpectedToken = 3,
    /// Nesting past `syntax::NESTING_MAX`, once per file, COMPILER_SPEC, Pipeline and data structures.
    NestingTooDeep = 4,
    /// A token the lexer could not read: a stray byte, invalid UTF-8 or a token past its size bound, R-122, R-262.
    InvalidToken = 5,
    /// A `///` comment above the scope line, where only `//!` and `//` stand, its fix making it `//!`, R-238.
    DocCommentAboveScopeLine = 6,
    /// An import naming no file, or no path from the project root, R-021, reported once at the import, R-380.
    ImportUnresolved = 7,
    /// A name no scope declares, R-258.
    NameUnknown = 8,
    /// A value of another type than its place takes.
    TypeMismatch = 9,
    /// A number or string literal its rules refuse, R-262, R-106, or out of its type's range, R-310.
    LiteralInvalid = 10,
    /// A `T.(x)` no declaration converts, R-044, R-031.
    ConversionInvalid = 11,
    /// A call whose arguments no overload takes.
    ArgumentsInvalid = 12,
    /// A mark that is unknown, misplaced or malformed, R-401, R-247, R-057.
    MarkInvalid = 13,
    /// A language item missing, declared twice, or against its row, R-401.
    LanguageItemInvalid = 14,
    /// An operator no declaration gives for its operands.
    OperatorUnknown = 15,
    /// A `return` against its function's result, or a body ending without one.
    ReturnInvalid = 16,
    /// A name of another kind than its place takes: a type as a value, a value as a type.
    KindWrong = 17,
    /// More than one overload takes the arguments, R-186.
    OverloadAmbiguous = 18,
    /// A function declared without a body or a mark that gives one, R-057.
    BodyMissing = 19,
    /// A field its struct does not declare.
    FieldUnknown = 20,
    /// A program built or run whose root file declares no `main := fn()`, R-337.
    EntryMissing = 21,
    /// A second operator of a precedence group that does not chain, `associativity = .none`, R-269.
    ChainInvalid = 22,
    /// Two operators beside each other that only parentheses order: their groups have no path between them, or a
    /// grouped prefix or postfix stands beside a tighter operator, R-269.
    ParenthesesNeeded = 23,
    /// A precedence group or an operator's group the program's graph refuses, R-269.
    PrecedenceInvalid = 24,
    /// A type past the largest size, once, at the declaration whose parts all have a size, R-330.
    TypeTooLarge = 25,
    /// A function whose values need more stack than `layout::FRAME_BYTES_MAX`, R-330.
    FrameTooLarge = 26,
    /// A program under `nya run` that a signal ended, which has no exit code of its own, R-337.
    ProgramSignalled = 27,
    /// A build whose environment failed: a tool that did not start or died, a file that was not written, R-337.
    EnvironmentFailed = 28,
    /// A program whose objects the linker refused: it imports a symbol no library defines, R-337.
    LinkRefused = 29,
    /// A name declared, given or bound twice: a second function of one name, operator or conversion in a scope, equal
    /// in parameter and result types, R-186.
    NameTaken = 30,
    /// A `const _` without a tag, which nothing can reach, R-064.
    TagMissing = 31,
    /// A new name in a pattern without `as`, or an `as` that gives none, its fix the one spelling, R-212.
    PatternNameInvalid = 32,
}

/// A code with its one-line summary, the table `nya explain +list` prints.
pub struct CodeEntry {
    pub code: Code,
    pub summary: &'static str,
}

pub const CODES: &[CodeEntry] = &[
    CodeEntry { code: Code::MissingScopeLine, summary: "missing scope line" },
    CodeEntry { code: Code::ReadFailed, summary: "file read failed" },
    CodeEntry { code: Code::UnexpectedToken, summary: "unexpected token" },
    CodeEntry { code: Code::NestingTooDeep, summary: "nesting too deep" },
    CodeEntry { code: Code::InvalidToken, summary: "invalid token" },
    CodeEntry { code: Code::DocCommentAboveScopeLine, summary: "doc comment above the scope line" },
    CodeEntry { code: Code::ImportUnresolved, summary: "unresolved import" },
    CodeEntry { code: Code::NameUnknown, summary: "unknown name" },
    CodeEntry { code: Code::TypeMismatch, summary: "mismatched types" },
    CodeEntry { code: Code::LiteralInvalid, summary: "invalid literal" },
    CodeEntry { code: Code::ConversionInvalid, summary: "invalid conversion" },
    CodeEntry { code: Code::ArgumentsInvalid, summary: "invalid arguments" },
    CodeEntry { code: Code::MarkInvalid, summary: "invalid mark" },
    CodeEntry { code: Code::LanguageItemInvalid, summary: "invalid language item" },
    CodeEntry { code: Code::OperatorUnknown, summary: "unknown operator" },
    CodeEntry { code: Code::ReturnInvalid, summary: "invalid return" },
    CodeEntry { code: Code::KindWrong, summary: "wrong kind of name" },
    CodeEntry { code: Code::OverloadAmbiguous, summary: "ambiguous overload" },
    CodeEntry { code: Code::BodyMissing, summary: "missing body" },
    CodeEntry { code: Code::FieldUnknown, summary: "unknown field" },
    CodeEntry { code: Code::EntryMissing, summary: "missing main" },
    CodeEntry { code: Code::ChainInvalid, summary: "operator does not chain" },
    CodeEntry { code: Code::ParenthesesNeeded, summary: "operators need parentheses" },
    CodeEntry { code: Code::PrecedenceInvalid, summary: "invalid precedence group" },
    CodeEntry { code: Code::TypeTooLarge, summary: "type too large" },
    CodeEntry { code: Code::FrameTooLarge, summary: "stack frame too large" },
    CodeEntry { code: Code::ProgramSignalled, summary: "a signal ended the program" },
    CodeEntry { code: Code::EnvironmentFailed, summary: "the environment failed" },
    CodeEntry { code: Code::LinkRefused, summary: "the linker refused the program" },
    CodeEntry { code: Code::NameTaken, summary: "name taken" },
    CodeEntry { code: Code::TagMissing, summary: "missing tag" },
    CodeEntry { code: Code::PatternNameInvalid, summary: "invalid pattern name" },
];

impl Code {
    pub fn number(self) -> u16 {
        self as u16
    }

    pub fn summary(self) -> &'static str {
        CODES.iter().find(|entry| entry.code == self).map_or("", |entry| entry.summary)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "N{:04}", self.number())
    }
}

/// A span with its label; the primary one is where the diagnostic points.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Label {
    pub span: Span,
    pub text: String,
    pub primary: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteKind {
    Note,
    /// Heads the diagnostic's edits when it has any, R-141.
    Help,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Note {
    pub kind: NoteKind,
    pub text: String,
}

/// R-141: `certain` edits `nya fix` applies, `suggested` ones it only shows.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Applicability {
    Certain,
    Suggested,
}

impl Applicability {
    pub fn name(self) -> &'static str {
        match self {
            Self::Certain => "certain",
            Self::Suggested => "suggested",
        }
    }
}

/// Replaces the span's bytes with `text`; an empty span inserts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Edit {
    pub applicability: Applicability,
    pub span: Span,
    pub text: String,
}

/// Who wrote the message, R-140.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Origin {
    Compiler,
    Std,
    Project,
    /// Compile time code of a vendored package, by its path: its message renders behind `[path]`, capped at 1 KiB.
    Package(String),
}

/// A vendored package's message is capped at this many bytes, R-140.
const PACKAGE_MESSAGE_BYTES_MAX: usize = 1024;

impl Origin {
    pub fn name(&self) -> &str {
        match self {
            Self::Compiler => "compiler",
            Self::Std => "std",
            Self::Project => "project",
            Self::Package(path) => path,
        }
    }
}

const _: () = assert!(size_of::<FileId>() == 4);
const _: () = assert!(size_of::<Span>() == 12);
const _: () = assert!(size_of::<Label>() == 40);
const _: () = assert!(size_of::<Note>() == 32);
const _: () = assert!(size_of::<Edit>() == 40);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: Code,
    pub message: String,
    /// The primary label first, then the secondary ones in any file.
    pub labels: Vec<Label>,
    pub notes: Vec<Note>,
    pub edits: Vec<Edit>,
    pub origin: Origin,
}

impl Diagnostic {
    pub fn new(severity: Severity, code: Code, message: impl Into<String>) -> Self {
        Self {
            severity,
            code,
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            edits: Vec::new(),
            origin: Origin::Compiler,
        }
    }

    pub fn error(code: Code, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, code, message)
    }

    /// Sets the primary label, keeping it first.
    pub fn with_primary(mut self, span: Span, text: impl Into<String>) -> Self {
        self.labels.retain(|label| !label.primary);
        self.labels.insert(0, Label { span, text: text.into(), primary: true });
        self
    }

    pub fn with_secondary(mut self, span: Span, text: impl Into<String>) -> Self {
        self.labels.push(Label { span, text: text.into(), primary: false });
        self
    }

    pub fn with_note(mut self, text: impl Into<String>) -> Self {
        self.notes.push(Note { kind: NoteKind::Note, text: text.into() });
        self
    }

    pub fn with_help(mut self, text: impl Into<String>) -> Self {
        self.notes.push(Note { kind: NoteKind::Help, text: text.into() });
        self
    }

    pub fn with_edit(mut self, applicability: Applicability, span: Span, text: impl Into<String>) -> Self {
        self.edits.push(Edit { applicability, span, text: text.into() });
        self
    }

    pub fn with_origin(mut self, origin: Origin) -> Self {
        self.origin = origin;
        self
    }

    pub fn primary(&self) -> Option<&Label> {
        self.labels.iter().find(|label| label.primary)
    }

    /// The message as a reader sees it: a vendored package's behind its path and capped.
    fn message_shown(&self) -> String {
        let Origin::Package(path) = &self.origin else { return self.message.clone() };
        let mut end = self.message.len().min(PACKAGE_MESSAGE_BYTES_MAX);
        while !self.message.is_char_boundary(end) {
            end -= 1;
        }
        format!("[{path}] {}", &self.message[..end])
    }

    /// N0002, R-380: the one diagnostic of a file that exists and did not read, at its start, carrying the OS error.
    pub fn read_failed(file: FileId, path: &str, error: &dyn fmt::Display) -> Self {
        Self::error(Code::ReadFailed, format!("`{path}` did not read: {error}"))
            .with_primary(Span::new(file, 0, 0), "the read failed here")
    }

    /// N0021, R-337: the one diagnostic of a program built or run whose root file declares no `main := fn()`, at the
    /// root file's start.
    pub fn entry_missing(file: FileId, path: &str) -> Self {
        Self::error(Code::EntryMissing, format!("`{path}` declares no `main := fn()` to run"))
            .with_primary(Span::new(file, 0, 0), "the program's root file")
            .with_help("declare `const main := fn() { ... };` in this file")
    }

    /// N0028, N0029 or N0027, R-337: the one diagnostic of a build or run that failed past the program's checks, at the
    /// root file's start. `reason` is the failure as the backend worded it, a tool's lines joined into one, so
    /// `-format short` stays one line per event.
    pub fn build_failed(code: Code, file: FileId, reason: &dyn fmt::Display) -> Self {
        let reason = reason.to_string();
        let lines: Vec<&str> = reason.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        Self::error(code, lines.join("; ")).with_primary(Span::new(file, 0, 0), "the program's root file")
    }

    /// N0028, R-337: a source file, `path` as the command names it, that a command could not write.
    pub fn write_failed(file: FileId, path: &str, error: &dyn fmt::Display) -> Self {
        Self::error(Code::EnvironmentFailed, format!("`{path}` was not written: {error}"))
            .with_primary(Span::new(file, 0, 0), "left as it was")
    }

    fn title(&self) -> String {
        format!("{}[{}]: {}", self.severity.name(), self.code, self.message_shown())
    }
}

// ------------------------------------------------------------------------------------------------------- line index

/// A line and a column, both from 1, the column in bytes, R-140.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

/// The start of every line of one file, built once; a position is one binary search.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LineIndex {
    line_starts: Vec<u32>,
    length: u32,
}

impl LineIndex {
    pub fn new(source: &[u8]) -> Self {
        let length = u32::try_from(source.len()).unwrap_or(u32::MAX);
        let mut line_starts = vec![0];
        let newlines = source.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
        line_starts.extend(newlines.map(|(offset, _)| u32::try_from(offset + 1).unwrap_or(u32::MAX)));
        Self { line_starts, length }
    }

    pub fn line_count(&self) -> u32 {
        u32::try_from(self.line_starts.len()).unwrap_or(u32::MAX)
    }

    /// The position of byte `offset`, an offset past the end taken as the end.
    pub fn position(&self, offset: u32) -> Position {
        let offset = offset.min(self.length);
        let line = self.line_starts.partition_point(|&start| start <= offset);
        Position { line: line as u32, column: offset - self.line_starts[line - 1] + 1 }
    }

    /// The bytes of line `line`, from 1, without its line break.
    pub fn line_range(&self, line: u32) -> (u32, u32) {
        let index = (line.max(1) - 1) as usize;
        let start = self.line_starts.get(index).copied().unwrap_or(self.length);
        let end = self.line_starts.get(index + 1).map_or(self.length, |next| next - 1);
        (start, end)
    }
}

/// One file as the renderer reads it.
#[derive(Clone, Copy)]
pub struct SourceView<'a> {
    pub path: &'a str,
    pub source: &'a [u8],
    pub lines: &'a LineIndex,
}

impl SourceView<'_> {
    /// The line's bytes, which its columns count, without its line break.
    fn line_bytes(&self, line: u32) -> &[u8] {
        let (start, end) = self.lines.line_range(line);
        let bytes = self.source.get(start as usize..end as usize).unwrap_or_default();
        bytes.strip_suffix(b"\r").unwrap_or(bytes)
    }

    fn text(&self, span: Span) -> String {
        let bytes = self.source.get(span.start as usize..span.end as usize).unwrap_or_default();
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn view<'a>(files: &'a [SourceView<'a>], file: FileId) -> Option<&'a SourceView<'a>> {
    files.get(file.0 as usize)
}

fn location(files: &[SourceView<'_>], span: Span) -> String {
    match view(files, span.file) {
        Some(file) => {
            let position = file.lines.position(span.start);
            format!("{}:{}:{}", file.path, position.line, position.column)
        }
        None => format!("<file {}>", span.file.0),
    }
}

// -------------------------------------------------------------------------------------------------------- rendering

/// The line's text before `column`. A column counts the source's bytes, so a line is cut before it is decoded, invalid
/// bytes each taking a replacement character of another length.
fn text_before(line: &[u8], column: u32) -> Cow<'_, str> {
    String::from_utf8_lossy(line.get(..(column - 1) as usize).unwrap_or(line))
}

/// The line's text before `column` as blanks, tabs kept, one blank per character, so an underline sits under it.
fn underline_indent(line: &[u8], column: u32) -> String {
    text_before(line, column).chars().map(|character| if character == '\t' { '\t' } else { ' ' }).collect()
}

fn digits(number: u32) -> usize {
    number.checked_ilog10().map_or(1, |log| log as usize + 1)
}

/// The source lines of one file's labels, each underlined from its column, `^` for the primary and `-` for the others;
/// a span over several lines is underlined on its first.
fn snippet_write(output: &mut String, file: &SourceView<'_>, labels: &[&Label], gutter: &str) {
    let mut lines: Vec<(u32, &Label)> =
        labels.iter().map(|label| (file.lines.position(label.span.start).line, *label)).collect();
    lines.sort_by_key(|(line, _)| *line);
    let width = gutter.len();
    let mut last_line = None;
    for (line, label) in &lines {
        let text = file.line_bytes(*line);
        if last_line != Some(*line) {
            if last_line.is_some_and(|last| line - last > 1) {
                let _ = writeln!(output, "...");
            }
            let _ = writeln!(output, "{line:>width$} | {}", String::from_utf8_lossy(text));
        }
        last_line = Some(*line);
        let start = file.lines.position(label.span.start);
        let end = file.lines.position(label.span.end);
        let end_column = if end.line == start.line { end.column } else { text.len() as u32 + 1 };
        let covered = text.get((start.column - 1) as usize..(end_column - 1) as usize).unwrap_or_default();
        let length = String::from_utf8_lossy(covered).chars().count().max(1);
        let mark = if label.primary { "^" } else { "-" };
        let underline = mark.repeat(length);
        let indent = underline_indent(text, start.column);
        let label_text = if label.text.is_empty() { String::new() } else { format!(" {}", label.text) };
        let _ = writeln!(output, "{gutter} | {indent}{underline}{label_text}");
    }
}

/// An edit as the lines it gives, a `|` line after them: an insertion of whole lines at a line's start as `+` lines, a
/// deletion of whole lines or of all but the blanks on its lines as `-` lines, any other edit as the edited lines with
/// `~` under the new text.
fn edit_write(output: &mut String, file: &SourceView<'_>, edit: &Edit, width: usize) {
    let gutter = " ".repeat(width);
    let start = file.lines.position(edit.span.start);
    let end = file.lines.position(edit.span.end);
    let empty = edit.span.start == edit.span.end;
    let first = file.line_bytes(start.line);
    let last = file.line_bytes(end.line);
    let before = text_before(first, start.column);
    let after = String::from_utf8_lossy(last.get((end.column - 1) as usize..).unwrap_or_default());
    let whole_lines = start.column == 1 && end.column == 1;
    let leaves_blanks = before.trim().is_empty() && after.trim().is_empty();
    if start.column == 1 && empty && edit.text.ends_with('\n') {
        for (offset, line) in edit.text.lines().enumerate() {
            let number = start.line as usize + offset;
            let _ = writeln!(output, "{number:>width$} + {line}");
        }
    } else if edit.text.is_empty() && !empty && (whole_lines || leaves_blanks) {
        for number in start.line..end.line + u32::from(end.column > 1) {
            let _ = writeln!(output, "{number:>width$} - {}", String::from_utf8_lossy(file.line_bytes(number)));
        }
    } else {
        let edited = format!("{before}{}{after}", edit.text);
        for (offset, line) in edited.lines().enumerate() {
            let number = start.line as usize + offset;
            let _ = writeln!(output, "{number:>width$} | {line}");
            if offset == 0 {
                let length = edit.text.lines().next().unwrap_or_default().chars().count().max(1);
                let _ = writeln!(output, "{gutter} | {}{}", underline_indent(first, start.column), "~".repeat(length));
            }
        }
    }
    let _ = writeln!(output, "{gutter} |");
}

/// `-format human`, R-140: rustc's layout without colour, the title, `--> file:line:column`, the underlined source
/// lines of each file, the notes, then each edit under its help, a help several edits share once, and a blank line
/// after.
pub fn render_human(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "{}", diagnostic.title());
    let label_lines = diagnostic
        .labels
        .iter()
        .filter_map(|label| view(files, label.span.file).map(|file| file.lines.position(label.span.end).line));
    let edit_lines = diagnostic.edits.iter().filter_map(|edit| {
        let added = u32::try_from(edit.text.matches('\n').count()).unwrap_or(u32::MAX);
        view(files, edit.span.file).map(|file| file.lines.position(edit.span.end).line.saturating_add(added))
    });
    let width = label_lines.chain(edit_lines).map(digits).max().unwrap_or(1);
    let gutter = " ".repeat(width);
    let mut file_order: Vec<FileId> = Vec::new();
    for label in &diagnostic.labels {
        if !file_order.contains(&label.span.file) {
            file_order.push(label.span.file);
        }
    }
    for (index, file_id) in file_order.iter().enumerate() {
        let labels: Vec<&Label> = diagnostic.labels.iter().filter(|label| label.span.file == *file_id).collect();
        let arrow = if index == 0 { "-->" } else { ":::" };
        let Some(first) = labels.iter().find(|label| label.primary).or(labels.first()) else { continue };
        let _ = writeln!(output, "{gutter}{arrow} {}", location(files, first.span));
        if let Some(file) = view(files, *file_id) {
            let _ = writeln!(output, "{gutter} |");
            snippet_write(&mut output, file, &labels, &gutter);
        }
    }
    let help_heads_edits = !diagnostic.edits.is_empty();
    let notes: Vec<&Note> =
        diagnostic.notes.iter().filter(|note| !(help_heads_edits && note.kind == NoteKind::Help)).collect();
    if !notes.is_empty() {
        let _ = writeln!(output, "{gutter} |");
    }
    for note in notes {
        let kind = if note.kind == NoteKind::Help { "help" } else { "note" };
        let _ = writeln!(output, "{gutter} = {kind}: {}", note.text);
    }
    let helps: Vec<&Note> = diagnostic.notes.iter().filter(|note| note.kind == NoteKind::Help).collect();
    for (index, edit) in diagnostic.edits.iter().enumerate() {
        if index == 0 || index < helps.len() {
            let help = helps.get(index).map_or("apply this edit", |note| note.text.as_str());
            let _ = writeln!(output, "help: {help}\n{gutter} |");
        }
        match view(files, edit.span.file) {
            Some(file) => edit_write(&mut output, file, edit, width),
            None => {
                let _ = writeln!(output, "{gutter} = {}: {:?}", location(files, edit.span), edit.text);
            }
        }
    }
    output.push('\n');
    output
}

/// `-format human` for a terminal, R-140: [`render_human`]'s text with colour added by SGR escapes, so that stripping
/// them gives the plain form byte for byte.
pub fn render_terminal(_diagnostic: &Diagnostic, _files: &[SourceView<'_>]) -> String {
    harness::not_supported("P2")
}

/// `-format short`, R-336: `file:line:column: severity[code]: message`, each secondary span an indented `note:` line.
pub fn render_short(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    let mut output = String::new();
    match diagnostic.primary() {
        Some(primary) => {
            let _ = writeln!(output, "{}: {}", location(files, primary.span), diagnostic.title());
        }
        None => {
            let _ = writeln!(output, "{}", diagnostic.title());
        }
    }
    for label in diagnostic.labels.iter().filter(|label| !label.primary) {
        let _ = writeln!(output, "    note: {}: {}", location(files, label.span), label.text);
    }
    output
}

/// A span's fields of R-336, the same set for every span: a file without a `SourceView` gives `null` for the fields
/// only its text could give.
pub fn span_json(files: &[SourceView<'_>], span: Span) -> serde_json::Map<String, Value> {
    let file = view(files, span.file);
    let start = file.map(|file| file.lines.position(span.start));
    let end = file.map(|file| file.lines.position(span.end));
    let mut fields = serde_json::Map::new();
    fields.insert("file".to_owned(), file.map(|file| file.path).into());
    fields.insert("byte_start".to_owned(), span.start.into());
    fields.insert("byte_end".to_owned(), span.end.into());
    fields.insert("line".to_owned(), start.map(|start| start.line).into());
    fields.insert("column".to_owned(), start.map(|start| start.column).into());
    fields.insert("end_line".to_owned(), end.map(|end| end.line).into());
    fields.insert("end_column".to_owned(), end.map(|end| end.column).into());
    fields.insert("text".to_owned(), file.map(|file| file.text(span)).into());
    fields
}

/// The `diagnostic` event of R-336: the fields of `-format json`, the text of `render_short` and of `render_human`.
pub fn diagnostic_event(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> Event {
    let spans: Vec<Value> = diagnostic
        .labels
        .iter()
        .map(|label| {
            let mut fields = span_json(files, label.span);
            fields.insert("label".to_owned(), label.text.clone().into());
            fields.insert("primary".to_owned(), label.primary.into());
            Value::Object(fields)
        })
        .collect();
    let notes: Vec<Value> = diagnostic
        .notes
        .iter()
        .map(|note| {
            let kind = if note.kind == NoteKind::Help { "help" } else { "note" };
            json!({ "kind": kind, "text": note.text })
        })
        .collect();
    let edits: Vec<Value> = diagnostic
        .edits
        .iter()
        .map(|edit| {
            json!({
                "applicability": edit.applicability.name(),
                "span": Value::Object(span_json(files, edit.span)),
                "text": edit.text,
            })
        })
        .collect();
    let message = match diagnostic.origin {
        Origin::Package(_) => diagnostic.message_shown(),
        _ => diagnostic.message.clone(),
    };
    let mut fields = Map::new();
    fields.insert("severity".to_owned(), diagnostic.severity.name().into());
    fields.insert("code".to_owned(), diagnostic.code.to_string().into());
    fields.insert("message".to_owned(), message.into());
    fields.insert("spans".to_owned(), spans.into());
    fields.insert("notes".to_owned(), notes.into());
    fields.insert("edits".to_owned(), edits.into());
    fields.insert("source".to_owned(), diagnostic.origin.name().into());
    Event { kind: "diagnostic", fields, short: render_short(diagnostic, files), human: render_human(diagnostic, files) }
}

/// The `diagnostic` event as the JSON value of its line, envelope included.
pub fn diagnostic_json(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> Value {
    diagnostic_event(diagnostic, files).json()
}

/// The `diagnostic` event as one JSON line.
pub fn render_json(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    diagnostic_event(diagnostic, files).render(Format::Json)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &[u8] = b"//! doc\nconst x := 1;\n\tlet y := x;\n";

    fn rendered(diagnostic: &Diagnostic) -> (String, String, Value) {
        let lines = LineIndex::new(SOURCE);
        let files = [SourceView { path: "main.nl", source: SOURCE, lines: &lines }];
        (render_human(diagnostic, &files), render_short(diagnostic, &files), diagnostic_json(diagnostic, &files))
    }

    #[test]
    fn code_table_starts_at_n0001_in_order() {
        assert_eq!(CODES[0].code.to_string(), "N0001");
        assert_eq!(Code::MissingScopeLine.summary(), "missing scope line");
        for (index, entry) in CODES.iter().enumerate() {
            assert_eq!(usize::from(entry.code.number()), index + 1, "codes are allocated in order");
        }
    }

    #[test]
    fn read_failed_names_the_path_and_the_os_error() {
        let error = std::io::Error::from_raw_os_error(5);
        let diagnostic = Diagnostic::read_failed(FileId(0), "main.nl", &error);
        assert_eq!(diagnostic.code, Code::ReadFailed);
        assert!(diagnostic.message.contains("main.nl"), "{}", diagnostic.message);
        assert!(diagnostic.message.contains(&error.to_string()), "{}", diagnostic.message);
        let lines = LineIndex::new(b"");
        let files = [SourceView { path: "main.nl", source: b"", lines: &lines }];
        assert!(render_short(&diagnostic, &files).starts_with("main.nl:1:1: error[N0002]: "));
    }

    #[test]
    fn build_failed_joins_a_tools_lines_into_one() {
        let reason =
            "the linker `cc` failed with exit code 1: ld: main.o: in main:\n  undefined reference to `gone`\n\n";
        let diagnostic = Diagnostic::build_failed(Code::LinkRefused, FileId(0), &reason);
        let lines = LineIndex::new(SOURCE);
        let files = [SourceView { path: "main.nl", source: SOURCE, lines: &lines }];
        assert_eq!(
            render_short(&diagnostic, &files),
            "main.nl:1:1: error[N0029]: the linker `cc` failed with exit code 1: ld: main.o: in main:; undefined \
             reference to `gone`\n"
        );
    }

    #[test]
    fn line_index_positions_by_binary_search() {
        let lines = LineIndex::new(SOURCE);
        assert_eq!(lines.line_count(), 4);
        assert_eq!(lines.position(0), Position { line: 1, column: 1 });
        assert_eq!(lines.position(7), Position { line: 1, column: 8 });
        assert_eq!(lines.position(8), Position { line: 2, column: 1 });
        assert_eq!(lines.position(14), Position { line: 2, column: 7 });
        assert_eq!(lines.position(u32::MAX), Position { line: 4, column: 1 });
        assert_eq!(lines.line_range(2), (8, 21));
        assert_eq!(lines.line_range(4), (35, 35));
        let crlf = LineIndex::new(b"a\r\nb");
        assert_eq!(crlf.position(3), Position { line: 2, column: 1 });
    }

    #[test]
    fn human_renders_rustc_layout_without_colour() {
        let diagnostic = Diagnostic::error(Code::MissingScopeLine, "missing scope line")
            .with_primary(Span::new(FileId(0), 8, 13), "`scope main;` comes before this")
            .with_note("every file states its scope")
            .with_help("insert the scope line")
            .with_edit(Applicability::Certain, Span::new(FileId(0), 8, 8), "scope main;\n\n");
        let (human, _, _) = rendered(&diagnostic);
        let expected = "error[N0001]: missing scope line\n --> main.nl:2:1\n  |\n2 | const x := 1;\n  | ^^^^^ \
                        `scope main;` comes before this\n  |\n  = note: every file states its scope\nhelp: insert \
                        the scope line\n  |\n2 + scope main;\n3 + \n  |\n\n";
        assert_eq!(human, expected);
    }

    #[test]
    fn human_keeps_tabs_under_secondary_labels_and_other_files() {
        let diagnostic = Diagnostic::error(Code::MissingScopeLine, "message")
            .with_primary(Span::new(FileId(0), 32, 33), "primary")
            .with_secondary(Span::new(FileId(0), 8, 13), "secondary")
            .with_secondary(Span::new(FileId(1), 0, 1), "elsewhere");
        let (human, short, _) = rendered(&diagnostic);
        assert!(
            human.contains("2 | const x := 1;\n  | ----- secondary\n3 | \tlet y := x;\n  | \t         ^ primary\n"),
            "{human}"
        );
        assert!(human.contains(" ::: <file 1>\n"), "{human}");
        assert_eq!(
            short,
            "main.nl:3:11: error[N0001]: message\n    note: main.nl:2:1: secondary\n    note: <file 1>: elsewhere\n"
        );
    }

    #[test]
    fn human_shows_replacement_edits_with_tildes() {
        let diagnostic = Diagnostic::error(Code::MissingScopeLine, "message")
            .with_primary(Span::new(FileId(0), 14, 15), "")
            .with_edit(Applicability::Suggested, Span::new(FileId(0), 14, 15), "y");
        let (human, _, _) = rendered(&diagnostic);
        assert!(human.ends_with("help: apply this edit\n  |\n2 | const y := 1;\n  |       ~\n  |\n\n"), "{human}");
    }

    #[test]
    fn json_carries_r336_fields() {
        let diagnostic = Diagnostic::error(Code::MissingScopeLine, "missing scope line")
            .with_primary(Span::new(FileId(0), 8, 13), "here")
            .with_help("insert")
            .with_edit(Applicability::Certain, Span::new(FileId(0), 8, 8), "scope main;\n");
        let (_, _, event) = rendered(&diagnostic);
        assert_eq!((event["nya"].as_u64(), event["event"].as_str()), (Some(1), Some("diagnostic")));
        assert_eq!((event["severity"].as_str(), event["code"].as_str()), (Some("error"), Some("N0001")));
        assert_eq!(event["source"].as_str(), Some("compiler"));
        let span = &event["spans"][0];
        let fields =
            ["file", "byte_start", "byte_end", "line", "column", "end_line", "end_column", "text", "label", "primary"];
        assert!(fields.iter().all(|field| !span[*field].is_null()), "{span}");
        assert_eq!(
            (span["line"].as_u64(), span["column"].as_u64(), span["end_column"].as_u64()),
            (Some(2), Some(1), Some(6))
        );
        assert_eq!(span["text"].as_str(), Some("const"));
        assert_eq!(event["edits"][0]["applicability"].as_str(), Some("certain"));
        assert_eq!(event["edits"][0]["span"]["byte_start"].as_u64(), Some(8));
        assert_eq!(event["notes"][0]["kind"].as_str(), Some("help"));
    }

    #[test]
    fn diagnostic_event_carries_its_schema_row_and_both_texts() {
        let diagnostic =
            Diagnostic::error(Code::MissingScopeLine, "message").with_primary(Span::new(FileId(0), 8, 13), "here");
        let lines = LineIndex::new(SOURCE);
        let files = [SourceView { path: "main.nl", source: SOURCE, lines: &lines }];
        let event = diagnostic_event(&diagnostic, &files);
        let kind = event_kind(event.kind).map(|kind| kind.fields).unwrap_or_default();
        assert!(!kind.is_empty() && kind.iter().all(|field| event.fields.contains_key(*field)), "{event:?}");
        assert_eq!(event.render(Format::Short), render_short(&diagnostic, &files));
        assert_eq!(event.render(Format::Human), render_human(&diagnostic, &files));
        assert_eq!(Event::new("dump", Map::new(), "").render(Format::Short), "");
    }

    #[test]
    fn json_span_of_unknown_file_keeps_every_field_as_null() {
        let diagnostic =
            Diagnostic::error(Code::MissingScopeLine, "message").with_primary(Span::new(FileId(7), 2, 4), "elsewhere");
        let (_, _, event) = rendered(&diagnostic);
        let span = event["spans"][0].as_object().cloned().unwrap_or_default();
        let unknown = ["file", "line", "column", "end_line", "end_column", "text"];
        assert!(unknown.iter().all(|field| span.get(*field) == Some(&Value::Null)), "{span:?}");
        assert_eq!((span["byte_start"].as_u64(), span["byte_end"].as_u64()), (Some(2), Some(4)));
        assert_eq!((span["label"].as_str(), span["primary"].as_bool()), (Some("elsewhere"), Some(true)));
        assert_eq!(span.len(), 10);
    }

    #[test]
    fn package_message_renders_behind_path_and_capped() {
        let long = "é".repeat(600);
        let diagnostic =
            Diagnostic::error(Code::MissingScopeLine, long).with_origin(Origin::Package("github.com/a/b".to_owned()));
        let (_, short, event) = rendered(&diagnostic);
        assert!(short.starts_with("error[N0001]: [github.com/a/b] éé"));
        let message = event["message"].as_str().unwrap_or_default();
        assert!(message.len() <= PACKAGE_MESSAGE_BYTES_MAX + "[github.com/a/b] ".len());
        assert_eq!(event["source"].as_str(), Some("github.com/a/b"));
    }
}
