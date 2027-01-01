//! Diagnostics and their rendering, R-140, and the event schema of `-format json`, R-336.
//!
//! A stage builds a `Diagnostic`: a severity, a stable `Code`, a message, labelled spans in any file, notes, help and
//! edits. `diagnostic_render` writes it in one of three forms:
//!
//! - `short`: one line, and one more per secondary span.
//! - `json`: one `diagnostic` event, `json_line` escaping what drives a terminal.
//! - `human`, by `human_render`, in rustc's layout and coloured on a terminal: `labels_place` finds each label's line,
//!   then a `Page` takes the title, the labelled source lines, the notes and the edits, in that order.
//!
//! Every other event of every command renders through `Event::render`.

use std::borrow::Cow;
use std::fmt;
use std::fmt::Write as _;
use std::ops::Range;

use harness::target::Target;
use serde_json::{Map, Value, json};
use unicode_width::UnicodeWidthChar;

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
    EventKind {
        name: "test",
        fields: &["symbol", "file", "line", "column", "outcome", "regression", "finding", "repro"],
    },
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
            Format::Json => json_line(&self.json()),
            Format::Short => self.short.clone(),
            Format::Human => self.human.clone(),
        }
    }
}

/// The one JSON line of an event. What `character_shown` replaces in the text forms is written as its `\uXXXX` escape,
/// C0 controls by `serde_json` and the others here, so the line parses back to the same text and drives no terminal.
fn json_line(event: &Value) -> String {
    let mut line = event.to_string();
    if line.contains(is_control_past_c0) {
        line = controls_escape(&line);
    }
    line.push('\n');
    line
}

/// JSON text with each control past C0 as its escape: it stands only inside a string, where that means the same.
fn controls_escape(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len() + RENDERED_BYTES);
    for character in json.chars() {
        if is_control_past_c0(character) {
            let _ = write!(escaped, "\\u{:04x}", u32::from(character));
        } else {
            escaped.push(character);
        }
    }
    escaped
}

/// A file a span names. A renderer takes it as the index of a `SourceView` in the slice it is given; a diagnostic the
/// database holds names its own file `FileId(0)` and another place by `database::file_id` or
/// `database::declaration_file_id`, which its caller maps to that slice, `Diagnostic::spans_map`.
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

    /// The bytes from the first of the two to the last, both of one file.
    pub fn joined(self, other: Self) -> Self {
        Self { file: self.file, start: self.start.min(other.start), end: self.end.max(other.end) }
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
    /// An import naming no file, or no path from the project root, R-021, reported once at the import, R-380, or a
    /// file to embed that the calling file's repository does not own, R-105.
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
    /// A program built or run whose root file declares no `main := fn()`, R-337, or a `main` of a type that no program
    /// starts with, R-242.
    EntryMissing = 21,
    /// A second operator of a precedence group that does not chain, `associativity = .none`, R-269.
    ChainInvalid = 22,
    /// Two operators beside each other that only parentheses order: their groups have no path between them, or a
    /// grouped prefix or postfix stands beside a tighter operator, R-269.
    ParenthesesNeeded = 23,
    /// A precedence group or an operator's group the program's graph refuses, R-269.
    PrecedenceInvalid = 24,
    /// A type past the largest size, once, at the declaration whose parts all have a size, R-330, or an embedded file
    /// past what a body's text may hold, R-105.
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
    /// in parameter and result types, R-186, a field, a variant, a literal's field, R-102, or another name of one scope,
    /// or one shadowing a constant or a `let mut`, R-210, R-258, R-021.
    NameTaken = 30,
    /// A `const _` without a tag, which nothing can reach, R-064.
    TagMissing = 31,
    /// A new name in a pattern without `as`, or an `as` that gives none, its fix the one spelling, R-212.
    PatternNameInvalid = 32,
    /// A struct literal without a field that has no default, R-049.
    FieldMissing = 33,
    /// A write or a `&mut` through what no `mut` marks, R-047, or one of a value that is no place, R-113.
    PlaceInvalid = 34,
    /// A `switch` that leaves a value of its scrutinee to no arm, R-046.
    SwitchUncovered = 35,
    /// A `case` no value reaches, since the arms before it take all of its own, R-046.
    ArmUnreachable = 36,
    /// A pattern its scrutinee's type does not have, or a value where a constant stands, R-212.
    PatternInvalid = 37,
    /// A `break` or `continue` out of no loop or label, or one its target does not take, R-284.
    JumpInvalid = 38,
    /// A `limit` clause its loop does not take, R-067.
    LimitInvalid = 39,
    /// A block used as a value that control leaves at its end without one, R-061, or a value where a function's body
    /// ends, R-050, that misses its `return`; one that misses its `;` alone is `UnexpectedToken`.
    BlockValueInvalid = 40,
    /// A constant, type, alias or template whose computation needs itself, once per cycle, R-198.
    NeedsItself = 41,
    /// A `let mut` from an untyped value that states no type, R-210, or a `.{ ... }` or `.name` where nothing gives its
    /// type, R-141.
    TypeUnstated = 42,
    /// A constant, type or alias that needs more than `check::NEEDS_MAX` others in a row, R-198.
    NeedsTooLong = 43,
    /// Two scopes or declarations of one stable symbol, R-025.
    SymbolTaken = 44,
    /// A C function two `@c_import` declarations give different signatures, both called, on a target whose objects type
    /// each import, R-057.
    ImportSignatures = 45,
    /// A declaration of a C header that no interface can hold, or not with all C says of it, R-304.
    DeclarationUnbound = 46,
    /// A C header clang does not compile, for one target or for any, R-304.
    HeaderInvalid = 47,
    /// A constant whose evaluation gives no value: it traps, R-121, passes a budget, R-080, reaches what cannot run
    /// while compiling, R-077, or gives a pointer it may not, R-290.
    EvaluationFailed = 48,
    /// Code a `@shader` entry reaches that no shader may hold, once for an entry and a construct, by the path to the
    /// first function that holds it, R-091.
    ShaderInvalid = 49,
    InstancesTooDeep = 50,
    DeferExpansionsTooMany = 51,
}

/// The digits every code is written with, R-145.
const CODE_DIGITS: usize = 4;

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
    CodeEntry { code: Code::EntryMissing, summary: "missing or wrong main" },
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
    CodeEntry { code: Code::FieldMissing, summary: "field missing" },
    CodeEntry { code: Code::PlaceInvalid, summary: "place not writable" },
    CodeEntry { code: Code::SwitchUncovered, summary: "uncovered switch" },
    CodeEntry { code: Code::ArmUnreachable, summary: "unreachable arm" },
    CodeEntry { code: Code::PatternInvalid, summary: "invalid pattern" },
    CodeEntry { code: Code::JumpInvalid, summary: "invalid break or continue" },
    CodeEntry { code: Code::LimitInvalid, summary: "invalid limit" },
    CodeEntry { code: Code::BlockValueInvalid, summary: "invalid block value" },
    CodeEntry { code: Code::NeedsItself, summary: "a value or type that needs itself" },
    CodeEntry { code: Code::TypeUnstated, summary: "type not stated" },
    CodeEntry { code: Code::NeedsTooLong, summary: "too many values or types needed in a row" },
    CodeEntry { code: Code::SymbolTaken, summary: "two declarations of one symbol" },
    CodeEntry { code: Code::ImportSignatures, summary: "two signatures of one C function" },
    CodeEntry { code: Code::DeclarationUnbound, summary: "C declaration not bound as it is" },
    CodeEntry { code: Code::HeaderInvalid, summary: "C header does not compile" },
    CodeEntry { code: Code::EvaluationFailed, summary: "a constant without a value" },
    CodeEntry { code: Code::ShaderInvalid, summary: "code no shader may hold" },
    CodeEntry { code: Code::InstancesTooDeep, summary: "instances nested too deep" },
    CodeEntry { code: Code::DeferExpansionsTooMany, summary: "deferred code expanded too often" },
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
        write!(formatter, "N{:0CODE_DIGITS$}", self.number())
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

    /// Whether both say the same of the same place, whatever other places each names, R-142.
    pub(crate) fn is_same_mistake(&self, other: &Self) -> bool {
        self.code == other.code && self.message == other.message && self.primary() == other.primary()
    }

    /// The message as a reader sees it: a vendored package's behind its path and capped.
    fn message_shown(&self) -> Cow<'_, str> {
        let Origin::Package(path) = &self.origin else { return Cow::Borrowed(&self.message) };
        let mut end = self.message.len().min(PACKAGE_MESSAGE_BYTES_MAX);
        while !self.message.is_char_boundary(end) {
            end -= 1;
        }
        Cow::Owned(format!("[{path}] {}", &self.message[..end]))
    }

    /// Whether the labels and the edits lie in more than one file.
    fn spans_several_files(&self) -> bool {
        let label_files = self.labels.iter().map(|label| label.span.file);
        let edit_files = self.edits.iter().map(|edit| edit.span.file);
        let mut files = label_files.chain(edit_files);
        let first = files.next();
        files.any(|file| Some(file) != first)
    }

    /// N0002, R-380: the one diagnostic of a file that exists and did not read, at its start, carrying the OS error.
    pub fn read_failed(file: FileId, path: &str, error: &dyn fmt::Display) -> Self {
        let message = format!("`{path}` did not read: {error}");
        Self::error(Code::ReadFailed, message).with_primary(Span::new(file, 0, 0), "the read failed here")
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

    /// N0026, R-330: a function named `name` whose stack slots take `bytes`, past `layout::FRAME_BYTES_MAX`, at its name.
    pub fn frame_too_large(span: Span, name: &str, bytes: u64) -> Self {
        let max = crate::layout::FRAME_BYTES_MAX;
        let message =
            format!("`{name}` needs {bytes} bytes of stack for its values, more than a function may, {max} bytes");
        Self::error(Code::FrameTooLarge, message)
            .with_primary(span, "too large a frame")
            .with_help("pass a large value by pointer, or keep it out of the stack")
    }

    /// N0051, R-056: a function named `name` whose deferred blocks lower to more than `layout::DEFER_ROWS_MAX` rows, at
    /// its name.
    pub fn defers_too_many(span: Span, name: &str) -> Self {
        let max = crate::layout::DEFER_ROWS_MAX;
        let message = format!(
            "`{name}` lowers its deferred blocks to more than {max} rows, since each exit of a scope runs them again"
        );
        Self::error(Code::DeferExpansionsTooMany, message)
            .with_primary(span, "too much deferred code to expand")
            .with_help("defer less, or move deferred code that has a `defer` of its own into a function")
    }

    /// N0025: a type named `written` past the target's largest size or most values, at the name of the declaration. The
    /// second limit is named where a program meets it, with 32-bit pointers.
    pub fn type_too_large(span: Span, written: &str, target: &Target) -> Self {
        let (bytes_max, count_max) = (target.type_bytes_max(), target.array_count_max());
        let mut message = format!("`{written}` is larger than a type may be, {bytes_max} bytes");
        if count_max < u64::MAX {
            let _ = write!(message, ", or holds an array of more than {count_max} values");
        }
        Self::error(Code::TypeTooLarge, message).with_primary(span, "too large")
    }

    /// Puts each span of the labels and the edits through `map`, as a caller holding the files they name places them.
    pub fn spans_map(&mut self, mut map: impl FnMut(Span) -> Span) {
        for label in &mut self.labels {
            label.span = map(label.span);
        }
        for edit in &mut self.edits {
            edit.span = map(edit.span);
        }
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
        let mut line_break_push = |offset: usize| line_starts.push(u32::try_from(offset + 1).unwrap_or(u32::MAX));
        let (blocks, rest) = source.as_chunks::<8>();
        for (index, block) in blocks.iter().enumerate() {
            let mut line_breaks = line_breaks_of_block(u64::from_le_bytes(*block));
            while line_breaks != 0 {
                line_break_push(index * 8 + line_breaks.trailing_zeros() as usize / 8);
                line_breaks &= line_breaks - 1;
            }
        }
        let rest_start = source.len() - rest.len();
        let line_breaks = rest.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
        line_breaks.for_each(|(offset, _)| line_break_push(rest_start + offset));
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

/// The high bit of each byte of `block` that is a line break. The low seven bits of a byte plus 0x7f carry into its
/// high bit unless all of them are zero, and never into the next byte.
fn line_breaks_of_block(block: u64) -> u64 {
    const LOW_BITS: u64 = u64::from_ne_bytes([0x7f; 8]);
    let difference = block ^ u64::from_ne_bytes([b'\n'; 8]);
    let is_other = ((difference & LOW_BITS) + LOW_BITS) | difference;
    !is_other & !LOW_BITS
}

/// One file as the renderer reads it.
#[derive(Clone, Copy)]
pub struct SourceView<'a> {
    pub path: &'a str,
    pub source: &'a [u8],
    pub lines: &'a LineIndex,
}

impl SourceView<'_> {
    /// The bytes of line `line`, from 1, without its line break.
    fn line(&self, line: u32) -> &[u8] {
        let (start, end) = self.lines.line_range(line);
        let bytes = self.source.get(start as usize..end as usize).unwrap_or_default();
        bytes.strip_suffix(b"\r").unwrap_or(bytes)
    }

    /// What of line `number`, one the human form shows for `span`, lies in the span.
    fn mark_on_line(&self, number: u32, span: Span) -> LineMark {
        let line = self.line(number);
        let start = self.lines.position(span.start);
        let end = self.end_shown(span);
        let mark_end = if number < end.line { line.len() } else { line.len().min((end.column - 1) as usize) };
        let mark_start = if number == start.line {
            (start.column - 1) as usize
        } else {
            line[..mark_end].iter().position(|byte| !matches!(byte, b' ' | b'\t')).unwrap_or(0)
        };
        LineMark { bytes: mark_start..mark_end, span_last_line: end.line }
    }

    /// Where the span ends as the human form shows it: past its last byte, a line break at its end left out.
    fn end_shown(&self, span: Span) -> Position {
        let end = self.lines.position(span.end);
        if end.column == 1 && span.end > span.start { self.lines.position(span.end - 1) } else { end }
    }

    fn text(&self, span: Span) -> String {
        let bytes = self.source.get(span.start as usize..span.end as usize).unwrap_or_default();
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// The part of a line a span marks.
struct LineMark {
    /// In the line, the blanks before the span's end left out on its last line.
    bytes: Range<usize>,
    /// The number of the last line the span shows on.
    span_last_line: u32,
}

/// The bytes of the lines `edit` touches that it keeps: those before it on its first line and after it on its last.
struct EditContext<'source> {
    before: &'source [u8],
    after: &'source [u8],
}

impl<'source> EditContext<'source> {
    fn around(file: &'source SourceView<'_>, edit: &Edit) -> Self {
        let start = file.lines.position(edit.span.start);
        let end = file.lines.position(edit.span.end);
        let first_line = file.line(start.line);
        let last_line = file.line(end.line);
        Self {
            before: first_line.get(..(start.column - 1) as usize).unwrap_or(first_line),
            after: last_line.get((end.column - 1) as usize..).unwrap_or_default(),
        }
    }
}

fn source_view_find<'a>(files: &'a [SourceView<'a>], file: FileId) -> Option<&'a SourceView<'a>> {
    files.get(file.0 as usize)
}

// -------------------------------------------------------------------------------------------------------- rendering

/// The SGR escapes of `render_terminal`, R-140: colour repeats what the text already says, never the only signal.
const STYLE_ERROR: &str = "\u{1b}[1;31m";
const STYLE_WARNING: &str = "\u{1b}[1;33m";
const STYLE_MESSAGE: &str = "\u{1b}[1m";
/// The gutter, the arrows and the secondary labels.
const STYLE_FRAME: &str = "\u{1b}[1;34m";
const STYLE_NOTE: &str = "\u{1b}[1;32m";
const STYLE_HELP: &str = "\u{1b}[1;36m";
/// The text an edit writes.
const STYLE_EDIT: &str = "\u{1b}[32m";
const STYLE_END: &str = "\u{1b}[0m";

/// Runs of the characters a rendering repeats.
const BLANKS: &str = "                                                                ";
const CARETS: &str = "^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^";
const DASHES: &str = "--------------------------------";
const TILDES: &str = "~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~";
const ZEROS: &str = "0000";

/// The gutter's end before a source line.
const GUTTER_SOURCE: &str = " | ";
/// The gutter's end before a note.
const GUTTER_NOTE: &str = " = ";

/// What a rendering usually takes, so its string grows once at most.
const RENDERED_BYTES: usize = 1024;

/// DEL, a C1 control or a bidirectional override: what a terminal acts on beside the C0 controls.
fn is_control_past_c0(character: char) -> bool {
    matches!(character, '\u{7f}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The character a reader is shown for `character`: a control character's picture, `U+2400` onward, and `U+FFFD` for a
/// C1 control or a bidirectional override, so a source or a message can neither drive a terminal nor reorder a line.
fn character_shown(character: char) -> char {
    match character {
        '\t' => '\t',
        '\0'..='\u{1f}' => char::from_u32(0x2400 + u32::from(character)).unwrap_or(char::REPLACEMENT_CHARACTER),
        '\u{7f}' => '\u{2421}',
        _ if is_control_past_c0(character) => char::REPLACEMENT_CHARACTER,
        _ => character,
    }
}

/// Whether every byte is printable ASCII, so the text shows as it is, one cell a byte.
fn is_plain(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| matches!(byte, b' '..=b'~'))
}

/// The terminal's tab stops, one every this many cells.
const TAB_CELLS: usize = 8;

/// What stands for the lines, or the part of one, left out.
const CUT: &str = "...";

/// The most cells a page shows of one source line, the width of a formatted line, R-004.
const LINE_CELLS_MAX: usize = 120;

/// The cells a line cut to `LINE_CELLS_MAX` keeps before its mark.
const LEAD_CELLS: usize = 40;

/// The most bytes read for one cell of a cut line, UTF-8's longest character.
const CELL_BYTES_MAX: usize = 4;

/// The most bytes of a line on either side of an edit that decide what shows around it: `line_shown` reaches at most
/// `LINE_CELLS_MAX` cells from the edit, and as many again tell it that the line goes on.
const CONTEXT_BYTES_MAX: usize = 2 * LINE_CELLS_MAX * CELL_BYTES_MAX;

/// How many terminal cells `bytes` shows as from the cell `start` of its line: a wide character two, a combining or
/// zero-width one none, a tab as many as reach the next stop.
fn cell_width(bytes: &[u8], start: usize) -> usize {
    if is_plain(bytes) {
        return bytes.len();
    }
    let end = String::from_utf8_lossy(bytes).chars().fold(start, |cell, character| match character_shown(character) {
        '\t' => (cell / TAB_CELLS + 1) * TAB_CELLS,
        shown => cell + shown.width().unwrap_or(0),
    });
    end - start
}

/// The text form being written, its colour added only when `colour` is set, so both forms share every other byte.
struct Page {
    output: String,
    colour: bool,
    /// The gutter's width, the digits of the greatest line number shown.
    width: usize,
}

impl Page {
    fn new(colour: bool) -> Self {
        Self { output: String::with_capacity(RENDERED_BYTES), colour, width: 0 }
    }

    fn style_write(&mut self, style: &str) {
        if self.colour {
            self.output.push_str(style);
        }
    }

    /// The compiler's own words, written as they are.
    fn styled_write(&mut self, style: &str, words: &str) {
        self.style_write(style);
        self.output.push_str(words);
        self.style_write(STYLE_END);
    }

    /// Text from outside the renderer on one line, each character as `character_shown` gives it.
    fn text_write(&mut self, bytes: &[u8]) {
        match std::str::from_utf8(bytes) {
            Ok(text) if is_plain(bytes) => self.output.push_str(text),
            _ => self.output.extend(String::from_utf8_lossy(bytes).chars().map(character_shown)),
        }
    }

    /// `count` of a run's one character, taken from the run a slice at a time.
    fn run_write(&mut self, run: &str, mut count: usize) {
        while count > run.len() {
            self.output.push_str(run);
            count -= run.len();
        }
        self.output.push_str(&run[..count]);
    }

    /// The number in decimal: a rendering writes a dozen, which `write!` would make a third of its time.
    fn number_write(&mut self, number: u32) {
        let mut power = 10u32.pow(digit_count(number) as u32 - 1);
        while power > 0 {
            self.output.push(char::from(b'0' + (number / power % 10) as u8));
            power /= 10;
        }
    }

    fn line_end_write(&mut self) {
        self.output.push('\n');
    }

    /// `path:line:column` of the span's first byte.
    fn location_write(&mut self, files: &[SourceView<'_>], span: Span) {
        match source_view_find(files, span.file) {
            Some(file) => {
                let position = file.lines.position(span.start);
                self.text_write(file.path.as_bytes());
                self.output.push(':');
                self.number_write(position.line);
                self.output.push(':');
                self.number_write(position.column);
            }
            None => {
                let _ = write!(self.output, "<file {}>", span.file.0);
            }
        }
    }

    /// `severity[code]: message`, a vendored package's message behind its path and capped, R-140.
    fn title_write(&mut self, diagnostic: &Diagnostic) {
        self.style_write(severity_style(diagnostic.severity));
        self.output.push_str(diagnostic.severity.name());
        self.output.push_str("[N");
        let code = u32::from(diagnostic.code.number());
        self.run_write(ZEROS, CODE_DIGITS.saturating_sub(digit_count(code)));
        self.number_write(code);
        self.output.push(']');
        self.style_write(STYLE_END);
        self.style_write(STYLE_MESSAGE);
        self.output.push_str(": ");
        self.text_write(diagnostic.message_shown().as_bytes());
        self.style_write(STYLE_END);
        self.line_end_write();
    }

    /// The gutter without a number, then `mark`: ` | `, ` = `.
    fn gutter_write(&mut self, mark: &str) {
        self.style_write(STYLE_FRAME);
        self.run_write(BLANKS, self.width);
        self.output.push_str(mark);
        self.style_write(STYLE_END);
    }

    fn empty_gutter_write(&mut self) {
        self.gutter_write(" |");
        self.line_end_write();
    }

    /// A numbered line's gutter, the number right aligned.
    fn numbered_gutter_write(&mut self, line: u32, style: &str, mark: &str) {
        self.style_write(style);
        self.run_write(BLANKS, self.width.saturating_sub(digit_count(line)));
        self.number_write(line);
        self.output.push_str(mark);
        self.style_write(STYLE_END);
    }

    /// The bytes of `line` that `shown` leaves, `...` where it cuts, and the line's end.
    fn source_line_write(&mut self, line: &[u8], shown: &Range<usize>) {
        if shown.start > 0 {
            self.output.push_str(CUT);
        }
        self.text_write(&line[shown.clone()]);
        if shown.end < line.len() {
            self.output.push_str(CUT);
        }
        self.line_end_write();
    }

    /// `mark` in `style` under the bytes `marked` of `line`, at least once, on the terminal cells they show at where
    /// `source_line_write` wrote `shown` of it; the style is left open for what follows on the line. The tabs before
    /// the mark stay tabs, so it holds its place whatever the terminal's stops are.
    fn underline_write(&mut self, line: &[u8], shown: &Range<usize>, marked: &Range<usize>, style: &str, mark: &str) {
        self.gutter_write(GUTTER_SOURCE);
        let mut cell = self.width + GUTTER_SOURCE.len();
        if shown.start > 0 {
            self.run_write(BLANKS, CUT.len());
            cell += CUT.len();
        }
        let start = marked.start.clamp(shown.start, shown.end);
        let end = marked.end.clamp(start, shown.end);
        for (index, part) in line[shown.start..start].split(|byte| *byte == b'\t').enumerate() {
            if index > 0 {
                self.output.push('\t');
                cell += cell_width(b"\t", cell);
            }
            let blanks = cell_width(part, cell);
            self.run_write(BLANKS, blanks);
            cell += blanks;
        }
        self.style_write(style);
        self.run_write(mark, cell_width(&line[start..end], cell).max(1));
    }

    /// The source lines of one file's labels, in line order, each underlined. A span over several lines is underlined
    /// on its first, which names its last, and on its last, which carries the label; lines left out show as `...`.
    fn snippet_write(&mut self, file: &SourceView<'_>, labels: &[Placed<'_>], severity: Severity) {
        let mut previous_line = None;
        for line_labels in labels.chunk_by(|left, right| left.line == right.line) {
            let line = line_labels[0].line;
            if previous_line.is_some_and(|previous| line - previous > 1) {
                self.styled_write(STYLE_FRAME, CUT);
                self.line_end_write();
            }
            previous_line = Some(line);
            self.labelled_line_write(file, line, line_labels, severity);
        }
    }

    /// One source line, then each of its labels underlined, `^` for the primary and `-` for the others.
    fn labelled_line_write(&mut self, file: &SourceView<'_>, number: u32, labels: &[Placed<'_>], severity: Severity) {
        let line = file.line(number);
        // A line too long to show whole is cut around the primary label, or the first one where it has none.
        let head = labels.iter().find(|placed| placed.label.primary).unwrap_or(&labels[0]);
        let shown = line_shown(line, file.mark_on_line(number, head.label.span).bytes.start);
        self.numbered_gutter_write(number, STYLE_FRAME, GUTTER_SOURCE);
        self.source_line_write(line, &shown);
        for placed in labels {
            let label = placed.label;
            let style = if label.primary { severity_style(severity) } else { STYLE_FRAME };
            let underline = if label.primary { CARETS } else { DASHES };
            let mark = file.mark_on_line(number, label.span);
            self.underline_write(line, &shown, &mark.bytes, style, underline);
            if number < mark.span_last_line {
                self.output.push_str(" continues to line ");
                self.number_write(mark.span_last_line);
            } else if !label.text.is_empty() {
                self.output.push(' ');
                self.text_write(label.text.as_bytes());
            }
            self.style_write(STYLE_END);
            self.line_end_write();
        }
    }

    /// ` = note: text`, a text of several lines continued under its first.
    fn note_write(&mut self, note: &Note) {
        let (kind, style) = match note.kind {
            NoteKind::Note => ("note", STYLE_NOTE),
            NoteKind::Help => ("help", STYLE_HELP),
        };
        const COLON: &str = ": ";
        for (index, line) in note.text.split('\n').enumerate() {
            if index == 0 {
                self.gutter_write(GUTTER_NOTE);
                self.styled_write(style, kind);
                self.output.push_str(COLON);
            } else {
                self.run_write(BLANKS, self.width + GUTTER_NOTE.len() + kind.len() + COLON.len());
            }
            self.text_write(line.as_bytes());
            self.line_end_write();
        }
    }

    /// An edit as the lines it gives, a `|` line after them.
    fn edit_write(&mut self, file: &SourceView<'_>, edit: &Edit) {
        let shown = ShownEdit::from_edit(file, edit);
        match shown.shape {
            EditShape::Adds => self.added_lines_write(edit, shown.lines),
            EditShape::Removes => self.removed_lines_write(file, shown.lines),
            EditShape::Replaces => self.replaced_lines_write(file, edit, shown.lines),
        }
        self.empty_gutter_write();
    }

    /// The lines of the edit's text, after `+`.
    fn added_lines_write(&mut self, edit: &Edit, numbers: Range<u32>) {
        for (number, line) in numbers.zip(lines_split(edit.text.as_bytes())) {
            self.numbered_gutter_write(number, STYLE_EDIT, " + ");
            self.source_line_write(line, &line_shown(line, 0));
        }
    }

    /// The file's lines, after `-`.
    fn removed_lines_write(&mut self, file: &SourceView<'_>, numbers: Range<u32>) {
        for number in numbers {
            let line = file.line(number);
            self.numbered_gutter_write(number, STYLE_ERROR, " - ");
            self.source_line_write(line, &line_shown(line, 0));
        }
    }

    /// The lines as the edit leaves them, `~` under the first line of the new text.
    fn replaced_lines_write(&mut self, file: &SourceView<'_>, edit: &Edit, numbers: Range<u32>) {
        let text = edit.text.as_bytes();
        let context = EditContext::around(file, edit);
        // Past `CONTEXT_BYTES_MAX` of a side every byte is cut away, so no more of the line is copied.
        let before = &context.before[context.before.len().saturating_sub(CONTEXT_BYTES_MAX)..];
        let after = &context.after[..context.after.len().min(CONTEXT_BYTES_MAX)];
        let edited = [before, text, after].concat();
        let first_number = numbers.start;
        for (number, line) in numbers.zip(lines_split(&edited)) {
            let is_first = number == first_number;
            let text_start = if is_first { before.len().min(line.len()) } else { 0 };
            let shown = line_shown(line, text_start);
            self.numbered_gutter_write(number, STYLE_FRAME, GUTTER_SOURCE);
            self.source_line_write(line, &shown);
            if is_first {
                let text_line = text.split(|byte| *byte == b'\n').next().unwrap_or_default();
                let written = text_start..text_start + text_line.len();
                self.underline_write(line, &shown, &written, STYLE_EDIT, TILDES);
                self.style_write(STYLE_END);
                self.line_end_write();
            }
        }
    }

    // ----------------------------------------------------------------------------------------- parts of the human form

    /// Each file's labels: where its first one lies, `-->` for the diagnostic's first file and `:::` for another, then
    /// its underlined source lines.
    fn labels_write(&mut self, diagnostic: &Diagnostic, placed: &[Placed<'_>], files: &[SourceView<'_>]) {
        for file_labels in placed.chunk_by(|left, right| left.file_order == right.file_order) {
            let file_id = file_labels[0].label.span.file;
            // The primary label heads its file; another file is located at the label the diagnostic names first.
            let labels_here = diagnostic.labels.iter().filter(|label| label.span.file == file_id);
            let Some(head) = labels_here.min_by_key(|label| !label.primary) else { continue };
            let arrow = if file_labels[0].file_order == 0 { "-->" } else { ":::" };
            self.located_line_write(arrow, files, head.span);
            if let Some(file) = source_view_find(files, file_id) {
                self.empty_gutter_write();
                self.snippet_write(file, file_labels, diagnostic.severity);
            }
        }
    }

    /// The gutter with `arrow`, then the span's `path:line:column`.
    fn located_line_write(&mut self, arrow: &str, files: &[SourceView<'_>], span: Span) {
        self.gutter_write(arrow);
        self.output.push(' ');
        self.location_write(files, span);
        self.line_end_write();
    }

    /// The notes and the helps past the edits; each help before those heads its edit instead.
    fn notes_write(&mut self, diagnostic: &Diagnostic) {
        let mut helps_heading_edits = diagnostic.edits.len();
        let mut is_first = true;
        for note in &diagnostic.notes {
            if note.kind == NoteKind::Help && helps_heading_edits > 0 {
                helps_heading_edits -= 1;
                continue;
            }
            if is_first {
                self.empty_gutter_write();
            }
            is_first = false;
            self.note_write(note);
        }
    }

    /// Each edit under its help, a help several edits share once. Where the labels and edits lie in more than one file,
    /// each edit names its own.
    fn edits_write(&mut self, diagnostic: &Diagnostic, files: &[SourceView<'_>]) {
        let mut helps = diagnostic.notes.iter().filter(|note| note.kind == NoteKind::Help);
        let names_file = diagnostic.spans_several_files();
        for (index, edit) in diagnostic.edits.iter().enumerate() {
            let heading = match helps.next() {
                Some(help) => Some(help.text.as_str()),
                None if index == 0 => Some("apply this edit"),
                None => None,
            };
            if let Some(heading) = heading {
                self.styled_write(STYLE_HELP, "help");
                self.output.push_str(": ");
                self.text_write(heading.as_bytes());
                self.line_end_write();
            }
            let Some(file) = source_view_find(files, edit.span.file) else {
                self.edit_without_source_write(files, edit);
                continue;
            };
            if names_file {
                self.located_line_write("-->", files, edit.span);
            }
            if heading.is_some() || names_file {
                self.empty_gutter_write();
            }
            self.edit_write(file, edit);
        }
    }

    /// An edit of a file without a view: its place and its text on one line.
    fn edit_without_source_write(&mut self, files: &[SourceView<'_>], edit: &Edit) {
        self.gutter_write(GUTTER_NOTE);
        self.location_write(files, edit.span);
        self.output.push_str(": ");
        self.text_write(edit.text.as_bytes());
        self.line_end_write();
    }
}

fn severity_style(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => STYLE_ERROR,
        Severity::Warning => STYLE_WARNING,
    }
}

/// The lines of `text`, each without its line break, `\r` included.
fn lines_split(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|byte| *byte == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

/// The bytes of `line` a page shows: all of a line of at most `LINE_CELLS_MAX` cells and `CELL_BYTES_MAX` bytes for
/// each of them, and of a longer one that many cells around the byte `mark`, `LEAD_CELLS` of them before it. A line is
/// read no further than it is shown, so a diagnostic on a line of megabytes costs what any other does.
fn line_shown(line: &[u8], mark: usize) -> Range<usize> {
    // A tab is one byte of several cells, so a short line may still be a wide one.
    let is_short = line.len() <= LINE_CELLS_MAX && !line.contains(&b'\t');
    if is_short || line.len() <= LINE_CELLS_MAX * CELL_BYTES_MAX && cell_width(line, 0) <= LINE_CELLS_MAX {
        return 0..line.len();
    }
    let start = cells_back(line, mark.min(line.len()), LEAD_CELLS);
    let end = cells_forward(line, start, LINE_CELLS_MAX);
    if end < line.len() {
        return start..end;
    }
    cells_back(line, end, LINE_CELLS_MAX)..end
}

/// The byte `cells_max` cells of whole characters past `from`, or the line's end. A tab counts as the most it can show
/// as, and a run of characters without a cell ends after `CELL_BYTES_MAX` bytes a cell.
fn cells_forward(line: &[u8], from: usize, cells_max: usize) -> usize {
    let character_end = |at: usize| {
        (at + 1..=line.len()).find(|&next| is_character_boundary(line, next) || next - at == CELL_BYTES_MAX)
    };
    let mut at = from;
    let mut cells_taken = 0;
    while let Some(next) = character_end(at) {
        cells_taken += cell_width(&line[at..next], 0);
        if cells_taken > cells_max || next - from > cells_max * CELL_BYTES_MAX {
            break;
        }
        at = next;
    }
    at
}

/// `cells_forward` the other way: the byte `cells_max` cells before `from`, or the line's start.
fn cells_back(line: &[u8], from: usize, cells_max: usize) -> usize {
    let character_start = |at: usize| {
        (0..at).rev().find(|&previous| is_character_boundary(line, previous) || at - previous == CELL_BYTES_MAX)
    };
    let mut at = from;
    let mut cells_taken = 0;
    while let Some(previous) = character_start(at) {
        cells_taken += cell_width(&line[previous..at], 0);
        if cells_taken > cells_max || from - previous > cells_max * CELL_BYTES_MAX {
            break;
        }
        at = previous;
    }
    at
}

/// Whether no UTF-8 character goes on at byte `at`.
fn is_character_boundary(line: &[u8], at: usize) -> bool {
    line.get(at).is_none_or(|byte| byte & 0xc0 != 0x80)
}

fn digit_count(number: u32) -> usize {
    number.checked_ilog10().map_or(1, |log| log as usize + 1)
}

/// How a page shows an edit.
enum EditShape {
    /// Whole lines inserted before a line.
    Adds,
    /// Whole lines deleted, or all but the blanks on them.
    Removes,
    Replaces,
}

/// An edit's shape and the numbers of the lines `Page::edit_write` shows for it.
struct ShownEdit {
    shape: EditShape,
    lines: Range<u32>,
}

impl ShownEdit {
    fn from_edit(file: &SourceView<'_>, edit: &Edit) -> Self {
        let start = file.lines.position(edit.span.start);
        let end = file.lines.position(edit.span.end);
        let is_insertion = edit.span.start == edit.span.end;
        let line_breaks = u32::try_from(edit.text.matches('\n').count()).unwrap_or(u32::MAX);
        let text_last_line = start.line.saturating_add(line_breaks);
        if is_insertion && start.column == 1 && edit.text.ends_with('\n') {
            return Self { shape: EditShape::Adds, lines: start.line..text_last_line };
        }
        if !is_insertion && edit.text.is_empty() {
            let context = EditContext::around(file, edit);
            let is_whole_lines = start.column == 1 && end.column == 1;
            let leaves_blanks = context.before.trim_ascii().is_empty() && context.after.trim_ascii().is_empty();
            if is_whole_lines || leaves_blanks {
                let lines_end = if end.column > 1 { end.line + 1 } else { end.line };
                return Self { shape: EditShape::Removes, lines: start.line..lines_end };
            }
        }
        Self { shape: EditShape::Replaces, lines: start.line..text_last_line.saturating_add(1) }
    }
}

/// A line on which the human form shows a label: its span's first, and its last when that is another.
struct Placed<'diagnostic> {
    /// The place of its file among the diagnostic's, in the order the labels first name them.
    file_order: u32,
    /// 0 in a file without a view.
    line: u32,
    label: &'diagnostic Label,
}
const _: () = assert!(size_of::<Placed<'_>>() == 16);

/// The labels grouped by file and sorted by line, each file's in the diagnostic's order within a line.
fn labels_place<'diagnostic>(
    diagnostic: &'diagnostic Diagnostic,
    files: &[SourceView<'_>],
) -> Vec<Placed<'diagnostic>> {
    let mut placed: Vec<Placed<'diagnostic>> = Vec::with_capacity(diagnostic.labels.len());
    for label in &diagnostic.labels {
        let file_order = match placed.iter().find(|placed| placed.label.span.file == label.span.file) {
            Some(known) => known.file_order,
            None => placed.iter().map(|placed| placed.file_order + 1).max().unwrap_or(0),
        };
        let file = source_view_find(files, label.span.file);
        let line = file.map_or(0, |file| file.lines.position(label.span.start).line);
        placed.push(Placed { file_order, line, label });
        let line_end = file.map_or(0, |file| file.end_shown(label.span).line);
        if line_end > line {
            placed.push(Placed { file_order, line: line_end, label });
        }
    }
    placed.sort_by_key(|placed| (placed.file_order, placed.line));
    placed
}

/// The human form, coloured when `colour` is set: rustc's layout, the title, the underlined source lines of each file,
/// the notes, then each edit under its help, and a blank line after.
fn human_render(diagnostic: &Diagnostic, files: &[SourceView<'_>], colour: bool) -> String {
    let mut page = Page::new(colour);
    let placed = labels_place(diagnostic, files);
    page.width = digit_count(line_number_max(diagnostic, &placed, files));
    page.title_write(diagnostic);
    page.labels_write(diagnostic, &placed, files);
    page.notes_write(diagnostic);
    page.edits_write(diagnostic, files);
    page.line_end_write();
    page.output
}

/// The greatest line number the human form shows, 0 for none.
fn line_number_max(diagnostic: &Diagnostic, placed: &[Placed<'_>], files: &[SourceView<'_>]) -> u32 {
    let label_line_max = placed.iter().map(|placed| placed.line).max().unwrap_or(0);
    let edit_last_line = |edit: &Edit| {
        source_view_find(files, edit.span.file).map(|file| ShownEdit::from_edit(file, edit).lines.end - 1)
    };
    let edit_line_max = diagnostic.edits.iter().filter_map(edit_last_line).max().unwrap_or(0);
    label_line_max.max(edit_line_max)
}

/// `-format human`, R-140, without colour.
pub fn render_human(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    human_render(diagnostic, files, false)
}

/// `-format human` for a terminal, R-140: `render_human`'s text with colour added by SGR escapes, so that stripping
/// them gives the plain form byte for byte.
pub fn render_terminal(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    human_render(diagnostic, files, true)
}

/// `-format short`, R-336: `file:line:column: severity[code]: message`, then each secondary span as an indented
/// `file:line:column: note: label`.
pub fn render_short(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    let mut page = Page::new(false);
    if let Some(primary) = diagnostic.primary() {
        page.location_write(files, primary.span);
        page.output.push_str(": ");
    }
    page.title_write(diagnostic);
    for label in diagnostic.labels.iter().filter(|label| !label.primary) {
        page.output.push_str("    ");
        page.location_write(files, label.span);
        page.output.push_str(": note: ");
        page.text_write(label.text.as_bytes());
        page.line_end_write();
    }
    page.output
}

/// The diagnostic in `format`, R-336, its human form in colour when `terminal` says the output is one, R-140.
pub fn diagnostic_render(diagnostic: &Diagnostic, files: &[SourceView<'_>], format: Format, terminal: bool) -> String {
    match format {
        Format::Json => render_json(diagnostic, files),
        Format::Short => render_short(diagnostic, files),
        Format::Human => human_render(diagnostic, files, terminal),
    }
}

/// A span's fields of R-336, the same set for every span: a file without a `SourceView` gives `null` for the fields
/// only its text could give.
pub fn span_json(files: &[SourceView<'_>], span: Span) -> serde_json::Map<String, Value> {
    let file = source_view_find(files, span.file);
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

/// The `diagnostic` event of R-336 as the JSON value of its line, envelope included.
pub fn diagnostic_json(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> Value {
    let spans: Vec<Value> = diagnostic.labels.iter().map(|label| label_json(label, files)).collect();
    let notes: Vec<Value> = diagnostic.notes.iter().map(note_json).collect();
    let edits: Vec<Value> = diagnostic.edits.iter().map(|edit| edit_json(edit, files)).collect();
    let mut fields = Map::new();
    fields.insert("severity".to_owned(), diagnostic.severity.name().into());
    fields.insert("code".to_owned(), diagnostic.code.to_string().into());
    fields.insert("message".to_owned(), diagnostic.message_shown().into());
    fields.insert("spans".to_owned(), spans.into());
    fields.insert("notes".to_owned(), notes.into());
    fields.insert("edits".to_owned(), edits.into());
    fields.insert("source".to_owned(), diagnostic.origin.name().into());
    Event::new("diagnostic", fields, "").json()
}

fn label_json(label: &Label, files: &[SourceView<'_>]) -> Value {
    let mut fields = span_json(files, label.span);
    fields.insert("label".to_owned(), label.text.clone().into());
    fields.insert("primary".to_owned(), label.primary.into());
    Value::Object(fields)
}

fn note_json(note: &Note) -> Value {
    let kind = if note.kind == NoteKind::Help { "help" } else { "note" };
    json!({ "kind": kind, "text": note.text })
}

fn edit_json(edit: &Edit, files: &[SourceView<'_>]) -> Value {
    json!({
        "applicability": edit.applicability.name(),
        "span": Value::Object(span_json(files, edit.span)),
        "text": edit.text,
    })
}

/// The `diagnostic` event as one JSON line.
pub fn render_json(diagnostic: &Diagnostic, files: &[SourceView<'_>]) -> String {
    json_line(&diagnostic_json(diagnostic, files))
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
            "main.nl:3:11: error[N0001]: message\n    main.nl:2:1: note: secondary\n    <file 1>: note: elsewhere\n"
        );
    }

    /// The human form of `diagnostic` over `source` alone.
    fn human_over(source: &str, diagnostic: &Diagnostic) -> String {
        let lines = LineIndex::new(source.as_bytes());
        render_human(diagnostic, &[SourceView { path: "main.nl", source: source.as_bytes(), lines: &lines }])
    }

    /// An error whose primary span covers `text` in `source`, labelled `here`.
    fn error_at(source: &str, text: &str) -> Diagnostic {
        let start = source.find(text).expect("the source holds the text");
        Diagnostic::error(Code::TypeMismatch, "message")
            .with_primary(Span::new(FileId(0), start as u32, (start + text.len()) as u32), "here")
    }

    #[test]
    fn underlines_sit_on_the_terminal_cells_of_their_text() {
        // Two cells a CJK character, none a combining accent or a zero-width space, a tab up to its stop.
        for (source, text, blanks, carets) in [
            ("take(\"\u{65e5}\u{672c}\u{8a9e}\", \"no\");\n", "\"no\"", 15, 4),
            ("take(\"\u{65e5}\u{672c}\u{8a9e}\", 1);\n", "\"\u{65e5}\u{672c}\u{8a9e}\"", 5, 8),
            ("take(\"e\u{301}\", 1);\n", "1", 10, 1),
            ("take(\"e\u{301}\u{200b}x\", 1);\n", "\"e\u{301}\u{200b}x\"", 5, 4),
            ("take(\"\u{e9}\", 1);\n", "1", 10, 1),
            // The text starts on cell 9 of the page, so the tab in it reaches cell 16.
            ("take(a,\tb);\n", "a,\tb", 5, 8),
        ] {
            let human = human_over(source, &error_at(source, text));
            let underlined = format!("1 | {source}  | {}{} here\n", " ".repeat(blanks), "^".repeat(carets));
            assert!(human.contains(&underlined), "{text:?} in {human}");
        }
        let source = "take(\"\u{65e5}\", 1);\n";
        let one = source.find('1').expect("the argument") as u32;
        let edited = Diagnostic::error(Code::TypeMismatch, "message").with_edit(
            Applicability::Certain,
            Span::new(FileId(0), one, one + 1),
            "\"\u{672c}\"",
        );
        let human = human_over(source, &edited);
        assert!(human.contains("1 | take(\"\u{65e5}\", \"\u{672c}\");\n  |            ~~~~\n"), "{human}");
    }

    #[test]
    fn a_span_over_several_lines_shows_its_first_line_and_its_end() {
        let source = "take(g(1,\n    2));\n";
        let human = human_over(source, &error_at(source, "g(1,\n    2)"));
        let expected = "error[N0009]: message\n --> main.nl:1:6\n  |\n1 | take(g(1,\n  |      ^^^^ continues to line \
                        2\n2 |     2));\n  |     ^^ here\n\n";
        assert_eq!(human, expected);
        // The lines between are left out, and another label among them keeps its place.
        let source = "a(\n  b,\n  c,\n  d,\n  e)\n";
        let whole = error_at(source, "a(\n  b,\n  c,\n  d,\n  e)");
        let human = human_over(source, &whole.clone());
        assert!(human.contains("1 | a(\n  | ^^ continues to line 5\n...\n5 |   e)\n  |   ^^ here\n"), "{human}");
        let human = human_over(source, &whole.with_secondary(Span::new(FileId(0), 10, 11), "this one"));
        assert!(human.contains("to line 5\n...\n3 |   c,\n  |   - this one\n...\n5 |   e)\n"), "{human}");
        // A line break at the span's end belongs to the line it ends, CRLF alike.
        for source in ["let x\nlet y\n", "let x\r\nlet y\r\n"] {
            let first_line = &source[..source.find('y').expect("the second line") - "let ".len()];
            let human = human_over(source, &error_at(source, first_line));
            assert!(human.contains("1 | let x\n  | ^^^^^ here\n\n"), "{human}");
        }
    }

    #[test]
    fn a_long_line_is_cut_around_its_mark() {
        // Exactly the bound shows whole; one cell more is cut, wherever the mark stands.
        let source = format!("{}xyz\n", "a".repeat(LINE_CELLS_MAX - 3));
        assert!(!human_over(&source, &error_at(&source, "xyz")).contains(CUT));
        for (before, after, unit) in
            [(0, 9000, "a"), (9000, 0, "a"), (9000, 9000, "a"), (0, 118, "a"), (300, 300, "\u{65e5}")]
        {
            let source = format!("{}xyz{}\n", unit.repeat(before), unit.repeat(after));
            let human = human_over(&source, &error_at(&source, "xyz"));
            let lines: Vec<&str> = human.lines().collect();
            let (code, mark) = (lines[3], lines[4]);
            assert!(cell_width(code.as_bytes(), 0) <= "1 | ".len() + 2 * CUT.len() + LINE_CELLS_MAX, "{human}");
            let marked = code.find("xyz").expect("the marked text shows");
            assert_eq!(mark.find('^'), Some(cell_width(&code.as_bytes()[..marked], 0)), "{human}");
            assert!(mark.ends_with("^^^ here"), "{human}");
            assert_eq!((code.starts_with("1 | ..."), code.ends_with(CUT)), (before > 0, after > 0), "{human}");
        }
        // A second label outside the part shown is marked at the cut, and an edit is cut around the text it writes.
        let source = format!("{}xyz\n", "a".repeat(500));
        let error = error_at(&source, "xyz").with_secondary(Span::new(FileId(0), 0, 2), "far").with_edit(
            Applicability::Certain,
            Span::new(FileId(0), 500, 503),
            "w",
        );
        let human = human_over(&source, &error);
        assert!(human.contains("\n  |    - far\n"), "{human}");
        assert!(human.contains(&format!("\n1 | ...{}w\n  | {}~\n", "a".repeat(119), " ".repeat(122))), "{human}");
        // Tabs are wider than their bytes: 100 of these take 240 cells.
        let source = format!("{}xyz{}\n", "\t".repeat(20), "a".repeat(77));
        let human = human_over(&source, &error_at(&source, "xyz"));
        assert!(human.contains("1 | ..."), "{human}");
        let source = format!("\t\txyz{}\n", "a".repeat(80));
        assert!(!human_over(&source, &error_at(&source, "xyz")).contains(CUT), "99 cells show whole");
        // An edit in a line of megabytes shows what it shows in a line just long enough to cut.
        let edited = |length: usize| {
            let source = format!("{}xyz{}\n", "a".repeat(length), "b".repeat(length));
            let at = length as u32;
            let error =
                error_at(&source, "xyz").with_edit(Applicability::Certain, Span::new(FileId(0), at, at + 3), "w");
            let human = human_over(&source, &error);
            human[human.find("help:").expect("the edit shows")..].to_owned()
        };
        assert_eq!(edited(4_000_000), edited(300));
        // Neither characters without a cell nor invalid bytes keep the line whole.
        for filler in ["\u{301}".as_bytes(), b"\xff", b"\t", b"\x80"] {
            let source = [&filler.repeat(5000)[..], b"xyz", &filler.repeat(5000)].concat();
            let lines = LineIndex::new(&source);
            let at = (filler.len() * 5000) as u32;
            let diagnostic =
                Diagnostic::error(Code::TypeMismatch, "message").with_primary(Span::new(FileId(0), at, at + 3), "here");
            let human = render_human(&diagnostic, &[SourceView { path: "main.nl", source: &source, lines: &lines }]);
            assert!(human.contains("xyz") && human.len() < 5000, "{} bytes: {human}", human.len());
        }
    }

    #[test]
    fn windows_line_ends_show_as_unix_ones_do() {
        let unix = "scope main;\nlet x := f(1,\n    2);\nlet y := 3;";
        let windows = unix.replace('\n', "\r\n");
        let render = |source: &str, line_end: &str| {
            let last = source.find('3').expect("the last value") as u32;
            let line_start = source.find("let x").expect("the second line") as u32;
            let edits = [
                (Span::new(FileId(0), line_start, line_start), format!("let w := 0;{line_end}")),
                (Span::new(FileId(0), last, last + 1), format!("g({line_end}4)")),
                (Span::new(FileId(0), 0, line_start), String::new()),
            ];
            let end = source.len() as u32;
            let error = error_at(source, &format!("f(1,{line_end}    2)"))
                .with_secondary(Span::new(FileId(0), end, end), "end");
            let error = edits
                .into_iter()
                .fold(error, |error, (span, text)| error.with_edit(Applicability::Certain, span, text));
            human_over(source, &error)
        };
        let human = render(unix, "\n");
        assert_eq!(human, render(&windows, "\r\n"));
        assert!(human.contains("\n4 | let y := 3;\n  |            - end\n"), "a span at the file's end: {human}");
        assert!(human.contains("\n1 - scope main;\n  |\n"), "{human}");
    }

    #[test]
    fn the_gutter_is_as_wide_as_the_greatest_number_it_shows() {
        let source = "\n".repeat(8) + "g(1,\n2)\n";
        let crossing = human_over(&source, &error_at(&source, "g(1,\n2)"));
        assert!(crossing.contains(" 9 | g(1,\n   | ^^^^ continues to line 10\n10 | 2)\n   | ^^ here\n"), "{crossing}");
        // The span ends at line 10's start, which is not shown.
        let ending = human_over(&source, &error_at(&source, "g(1,\n"));
        assert!(ending.contains("\n9 | g(1,\n  | ^^^^ here\n"), "{ending}");
        // Two lines inserted before line 8 are 8 and 9; one replacing lines 9 and 10 is line 9.
        for (start, end, text, shown) in [(7, 7, "a\nb\n", "\n8 + a\n9 + b\n"), (8, 15, "h()", "\n9 | h()\n")] {
            let edited = Diagnostic::error(Code::TypeMismatch, "message").with_edit(
                Applicability::Certain,
                Span::new(FileId(0), start, end),
                text,
            );
            let human = human_over(&source, &edited);
            assert!(human.contains(shown), "{human}");
        }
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
    fn an_edit_names_its_file_when_the_diagnostic_spans_several() {
        let other = b"\nconst z := 2;\n";
        let (lines, other_lines) = (LineIndex::new(SOURCE), LineIndex::new(other));
        let files = [
            SourceView { path: "main.nl", source: SOURCE, lines: &lines },
            SourceView { path: "report.nl", source: other, lines: &other_lines },
        ];
        let in_other = Diagnostic::error(Code::TypeMismatch, "message")
            .with_primary(Span::new(FileId(0), 14, 15), "here")
            .with_edit(Applicability::Certain, Span::new(FileId(1), 1, 1), "pub ");
        let human = render_human(&in_other, &files);
        let expected = "help: apply this edit\n --> report.nl:2:1\n  |\n2 | pub const z := 2;\n  | ~~~~\n  |\n\n";
        assert!(human.ends_with(expected), "{human}");
        // The snippet right above the edit is the other file's, so an edit in the primary's file names it too.
        let in_primary = Diagnostic::error(Code::TypeMismatch, "message")
            .with_primary(Span::new(FileId(0), 14, 15), "here")
            .with_secondary(Span::new(FileId(1), 7, 8), "there")
            .with_edit(Applicability::Certain, Span::new(FileId(0), 14, 15), "y");
        let human = render_human(&in_primary, &files);
        assert!(human.contains("help: apply this edit\n --> main.nl:2:7\n  |\n2 | const y := 1;\n"), "{human}");
    }

    #[test]
    fn terminal_adds_colour_to_the_plain_form() {
        let diagnostic = Diagnostic::new(Severity::Warning, Code::MissingScopeLine, "message")
            .with_primary(Span::new(FileId(0), 14, 15), "here")
            .with_secondary(Span::new(FileId(0), 8, 13), "there")
            .with_note("why")
            .with_help("do this")
            .with_edit(Applicability::Certain, Span::new(FileId(0), 14, 15), "y");
        let lines = LineIndex::new(SOURCE);
        let files = [SourceView { path: "main.nl", source: SOURCE, lines: &lines }];
        let coloured = render_terminal(&diagnostic, &files);
        for painted in [
            "\u{1b}[1;33mwarning[N0001]\u{1b}[0m\u{1b}[1m: message\u{1b}[0m\n",
            "\u{1b}[1;33m^ here\u{1b}[0m\n",
            "\u{1b}[1;34m----- there\u{1b}[0m\n",
            "\u{1b}[1;32mnote\u{1b}[0m: why\n",
            "\u{1b}[1;36mhelp\u{1b}[0m: do this\n",
            "\u{1b}[32m~\u{1b}[0m\n",
        ] {
            assert!(coloured.contains(painted), "{painted:?} in {coloured:?}");
        }
        let styles =
            [STYLE_ERROR, STYLE_WARNING, STYLE_MESSAGE, STYLE_FRAME, STYLE_NOTE, STYLE_HELP, STYLE_EDIT, STYLE_END];
        let stripped = styles.iter().fold(coloured, |text, style| text.replace(style, ""));
        assert_eq!(stripped, render_human(&diagnostic, &files));
    }

    #[test]
    fn control_characters_show_as_pictures_and_reach_no_terminal() {
        let source = "x\u{1b}[31m\u{202e}y\u{7f};\n".as_bytes();
        let lines = LineIndex::new(source);
        let files = [SourceView { path: "main.nl", source, lines: &lines }];
        let diagnostic = Diagnostic::error(Code::InvalidToken, "a\nb\u{1b}c")
            .with_primary(Span::new(FileId(0), 9, 10), "here\r")
            .with_note("first\nsecond");
        let human = render_human(&diagnostic, &files);
        let expected = "error[N0005]: a\u{240a}b\u{241b}c\n --> main.nl:1:10\n  |\n1 | x\u{241b}[31m\u{fffd}y\u{2421};\n  |        \
                        ^ here\u{240d}\n  |\n  = note: first\n          second\n\n";
        assert_eq!(human, expected);
        assert_eq!(render_short(&diagnostic, &files), "main.nl:1:10: error[N0005]: a\u{240a}b\u{241b}c\n");
    }

    #[test]
    fn json_escapes_what_drives_a_terminal_and_parses_back_to_it() {
        let text = "\u{1b}\u{7f}\u{80}\u{9b}\u{9f}\u{202a}\u{202e}\u{2066}\u{2069}\u{a0}\u{e9}\u{2065}";
        let diagnostic = Diagnostic::error(Code::InvalidToken, text);
        let line = render_json(&diagnostic, &[]);
        let escaped =
            "\"message\":\"\\u001b\\u007f\\u0080\\u009b\\u009f\\u202a\\u202e\\u2066\\u2069\u{a0}\u{e9}\u{2065}\"";
        assert!(line.contains(escaped), "{line:?}");
        let event: Value = serde_json::from_str(&line).expect("one JSON line");
        assert_eq!(event, diagnostic_json(&diagnostic, &[]));
        let mut fields = Map::new();
        fields.insert("text".to_owned(), text.into());
        let output = Event::new("output", fields, "").render(Format::Json);
        assert!(output.contains(&escaped["\"message\":".len()..]), "every event is escaped alike: {output:?}");
    }

    #[test]
    fn a_help_past_the_edits_stands_with_the_notes() {
        let diagnostic = Diagnostic::error(Code::MissingScopeLine, "message")
            .with_primary(Span::new(FileId(0), 14, 15), "")
            .with_help("rename it")
            .with_help("or remove it")
            .with_edit(Applicability::Suggested, Span::new(FileId(0), 14, 15), "y");
        let (human, _, _) = rendered(&diagnostic);
        assert!(human.contains("  |\n  = help: or remove it\nhelp: rename it\n  |\n2 | const y := 1;\n"), "{human}");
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
    fn diagnostic_renders_its_schema_row_and_each_form() {
        let diagnostic =
            Diagnostic::error(Code::MissingScopeLine, "message").with_primary(Span::new(FileId(0), 8, 13), "here");
        let lines = LineIndex::new(SOURCE);
        let files = [SourceView { path: "main.nl", source: SOURCE, lines: &lines }];
        let event = diagnostic_json(&diagnostic, &files);
        let kind = event_kind("diagnostic").map(|kind| kind.fields).unwrap_or_default();
        assert!(!kind.is_empty() && kind.iter().all(|field| !event[*field].is_null()), "{event}");
        let render = |format, terminal| diagnostic_render(&diagnostic, &files, format, terminal);
        for terminal in [false, true] {
            assert_eq!(render(Format::Json, terminal), format!("{event}\n"));
            assert_eq!(render(Format::Short, terminal), render_short(&diagnostic, &files));
        }
        assert_eq!(render(Format::Human, false), render_human(&diagnostic, &files));
        assert_eq!(render(Format::Human, true), render_terminal(&diagnostic, &files));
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
