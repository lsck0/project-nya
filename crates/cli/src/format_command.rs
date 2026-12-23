//! `nya format`, R-004, R-001: every file its paths name, and every source file under a directory among them, formatted
//! in place or, under `+check`, compared; no path is the current directory, and `-` alone formats standard input to
//! standard output. Each file is one job, which reads, parses, formats and replaces it in one step, so a run that fails
//! leaves every file as it was or formatted whole. A file with syntax errors is left as it is and its diagnostics name
//! it, exit 1, COMPILER_SPEC, Failure modes; its imports are never read.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::diagnostic::{Diagnostic, Event, FileId, Format, LineIndex, Position, SourceView};
use frontend::format::{Refusal, tree_format};
use frontend::loader::{SOURCE_EXTENSION, VENDOR_DIRECTORY};
use frontend::syntax::parse;
use harness::crash::panic_resume;
use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::sim::{Console, FileSystem, Platform};
use serde_json::Map;

use crate::commands::Invocation;
use crate::{
    EXIT_ENVIRONMENT, EXIT_INTERNAL, EXIT_PROGRAM, EXIT_SUCCESS, EXIT_USAGE, Outcome, Output, diagnostics_report,
    file_stem, output_event, tree_dump,
};

/// The path that stands for standard input.
const INPUT_PATH: &str = "-";
/// How a message names standard input, and the scope name its missing scope line's fix writes.
const INPUT_SHOWN: &str = "<stdin>";
const INPUT_STEM: &str = "main";
const INPUT_CHUNK_BYTES: usize = 64 * 1024;
/// The directories no walk enters, R-228's layout: what `nya` generates and the dependencies' own checkouts.
const DIRECTORIES_SKIPPED: &[&str] = &["out", VENDOR_DIRECTORY];
/// The file kinds of LANGUAGE_SPEC, The nya command, that a later phase brings, R-086, R-410 and R-408.
const EXTENSIONS_LATER: &[(&str, &str)] = &[("ni", "P5"), ("nc", "P8"), ("ns", "P8")];

/// The files to format, in path order, each once, by its canonical path, with the path that reached it first, which
/// messages show and whose stem and extension count.
pub(crate) type Sources = BTreeMap<PathBuf, PathBuf>;

/// What a file is by its path's extension.
pub(crate) enum FileKind {
    Source,
    /// Of nya's, but not before its phase.
    Later(&'static str),
    Other,
}

pub(crate) fn file_kind(path: &Path) -> FileKind {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    match EXTENSIONS_LATER.iter().find(|(known, _)| *known == extension) {
        Some((_, phase)) => FileKind::Later(phase),
        None if extension == SOURCE_EXTENSION => FileKind::Source,
        None => FileKind::Other,
    }
}

/// What one file's job did.
enum Formatted {
    /// Formatted already, or, without `+check`, now; `Some` where the source first differs from its formatted form.
    Done(Option<Position>),
    /// Left as it is: it did not read or parse, its diagnostics saying why.
    Erroneous { source: Vec<u8>, diagnostics: Vec<Diagnostic> },
    /// Left as it is: a formatter fault.
    Refused(Refusal),
    /// Left as it is: its formatted form did not write.
    Unwritten(io::Error),
}

/// A job's result with the source it read, kept only for `-compiler_dump`.
struct FileReport {
    formatted: Formatted,
    source: Option<Vec<u8>>,
}

pub(crate) fn format(
    invocation: &Invocation,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> Outcome {
    let _span = harness::probe!("format.command");
    let check = invocation.boolean("check");
    let dump = invocation.text("compiler_dump");
    let mut totals = Totals::default();
    if invocation.positionals.iter().any(|path| path == INPUT_PATH) {
        if invocation.positionals.len() > 1 {
            output.error(&format!("nya format: `{INPUT_PATH}`, standard input, stands alone"));
            return Outcome::exit(EXIT_USAGE);
        }
        input_format(platform.console.as_ref(), check, dump, output, &mut totals);
        return totals.outcome();
    }
    let sources = match sources_find(platform, &invocation.positionals, output) {
        Ok(sources) => sources,
        Err(exit_code) => return Outcome::exit(exit_code),
    };
    harness::counter!("format.files", sources.len() as u64);
    let (paths, shown): (Vec<PathBuf>, Vec<PathBuf>) = sources.into_iter().unzip();
    let files = platform.files.clone();
    let keep = dump.is_some();
    let jobs: Vec<(PathBuf, PathBuf)> = paths.into_iter().zip(shown.iter().cloned()).collect();
    let work =
        Arc::new(move |(path, shown): (PathBuf, PathBuf)| file_format(files.as_ref(), &path, &shown, check, keep));
    for (report, shown) in map(executor, jobs, work).into_iter().zip(&shown) {
        // A crashed job resumes its panic with its record once every other file is done, as the loader's do.
        let report = report.unwrap_or_else(|record| panic_resume(record));
        if let (Some(stage), Some(source)) = (dump, &report.source) {
            let stem = file_stem(shown);
            tree_dump(&parse(source, FileId(0), &stem), source, &stem, stage, output);
        }
        totals.add(&report.formatted, &shown.to_string_lossy(), check, output);
    }
    harness::counter!("format.changed", totals.changed);
    totals.outcome()
}

/// The files `paths` name, or an exit code after its message: 2 for a path that does not exist, is no source file or is
/// of a kind a later phase brings, every such path named and nothing formatted, and 3 for a directory that does not
/// list.
fn sources_find(platform: &Platform, paths: &[String], output: &Output<'_>) -> Result<Sources, u8> {
    let _span = harness::probe!("format.walk");
    let current = platform.environment.current_directory().map_err(|error| {
        output.error(&format!("nya format: the current directory cannot be read: {error}"));
        EXIT_ENVIRONMENT
    })?;
    let mut sources = Sources::new();
    let mut later = Vec::new();
    let mut exit_code = EXIT_SUCCESS;
    let whole = [String::new()];
    for shown in if paths.is_empty() { &whole } else { paths } {
        // An empty path, an unset shell variable's, names nothing, though it joins to the current directory.
        let found = if shown.is_empty() && !paths.is_empty() {
            Err(io::ErrorKind::NotFound.into())
        } else {
            // Its components, so a separator at a file's end counts for nothing.
            platform.files.canonicalize(&current.join(shown).components().collect::<PathBuf>())
        };
        let walked = found
            .map_err(|error| (PathBuf::from(shown), error))
            .and_then(|path| sources_walk(platform.files.as_ref(), &path, Path::new(shown), &mut sources, &mut later));
        match walked {
            Ok(true) => {}
            Ok(false) => {
                output.error(&format!("nya format: `{shown}` is no `.{SOURCE_EXTENSION}` file"));
                exit_code = exit_code.max(EXIT_USAGE);
            }
            Err((_, error)) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                output.error(&format!("nya format: `{shown}` does not exist"));
                exit_code = exit_code.max(EXIT_USAGE);
            }
            Err((path, error)) => {
                output.error(&format!("nya format: `{}` cannot be read: {error}", path.display()));
                exit_code = exit_code.max(EXIT_ENVIRONMENT);
            }
        }
    }
    for (path, phase) in later {
        output.error(&format!("nya format: `{}`: not supported yet: {phase}", path.display()));
        exit_code = exit_code.max(EXIT_USAGE);
    }
    if exit_code == EXIT_SUCCESS { Ok(sources) } else { Err(exit_code) }
}

/// Adds the source file at the canonical `path`, or each one under it in path order, and to `later` each file of a kind
/// a later phase brings; `false` for a file of no kind of nya's. A walk enters no `out/`, no `vendor/`, no hidden entry
/// and no symbolic link, though a path given names any of them.
pub(crate) fn sources_walk(
    files: &dyn FileSystem,
    path: &Path,
    shown: &Path,
    sources: &mut Sources,
    later: &mut Vec<(PathBuf, &'static str)>,
) -> Result<bool, (PathBuf, io::Error)> {
    let entries = match files.read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
            match file_kind(shown) {
                FileKind::Source => {
                    sources.entry(path.to_path_buf()).or_insert_with(|| shown.to_path_buf());
                }
                FileKind::Later(phase) => later.push((shown.to_path_buf(), phase)),
                FileKind::Other => return Ok(false),
            }
            return Ok(true);
        }
        Err(error) => return Err((shown.to_path_buf(), error)),
    };
    for entry in entries {
        let Some(name) = entry.file_name() else { continue };
        let text = name.to_string_lossy();
        if text.starts_with('.') || DIRECTORIES_SKIPPED.contains(&text.as_ref()) || files.is_symlink(&entry) {
            continue;
        }
        match sources_walk(files, &entry, &shown.join(name), sources, later) {
            // An entry removed since its directory was listed is no file of the walk.
            Err((_, error)) if error.kind() == io::ErrorKind::NotFound => {}
            result => {
                result?;
            }
        }
    }
    Ok(true)
}

/// One file's job.
fn file_format(files: &dyn FileSystem, path: &Path, shown: &Path, check: bool, keep: bool) -> FileReport {
    let _span = harness::probe!("format.file");
    let source = match files.read(path) {
        Ok(source) => source,
        Err(error) => {
            let diagnostics = vec![Diagnostic::read_failed(FileId(0), &shown.to_string_lossy(), &error)];
            return FileReport { formatted: Formatted::Erroneous { source: Vec::new(), diagnostics }, source: None };
        }
    };
    let kept = keep.then(|| source.clone());
    let formatted = match source_format(source, &file_stem(shown)) {
        Ok((source, text)) => {
            let difference = difference_find(&source, &text);
            match difference {
                Some(_) if !check => match files.replace(path, &text) {
                    Ok(()) => Formatted::Done(difference),
                    Err(error) => Formatted::Unwritten(error),
                },
                _ => Formatted::Done(difference),
            }
        }
        Err(formatted) => formatted,
    };
    FileReport { formatted, source: kept }
}

/// The source beside its formatted form, or why it is left as it is.
fn source_format(source: Vec<u8>, stem: &str) -> Result<(Vec<u8>, Vec<u8>), Formatted> {
    let tree = parse(&source, FileId(0), stem);
    if tree.has_errors() {
        return Err(Formatted::Erroneous { source, diagnostics: tree.diagnostics });
    }
    let text = tree_format(&tree, &source, stem).map_err(Formatted::Refused)?;
    Ok((source, text))
}

/// Where the source first differs from its formatted form.
fn difference_find(source: &[u8], formatted: &[u8]) -> Option<Position> {
    if source == formatted {
        return None;
    }
    let shared = source.iter().zip(formatted).take_while(|(left, right)| left == right).count();
    Some(LineIndex::new(source).position(shared as u32))
}

/// The `difference` event of R-336: a file `+check` finds unformatted, at the first place that would change.
fn difference_event(shown: &str, place: Position) -> Event {
    let mut fields = Map::new();
    fields.insert("file".to_owned(), shown.into());
    fields.insert("line".to_owned(), place.line.into());
    fields.insert("column".to_owned(), place.column.into());
    Event::new("difference", fields, &format!("{shown}:{}:{}: not formatted", place.line, place.column))
}

/// Formats standard input to standard output; no source is written there under `+check` or for one left as it is.
fn input_format(console: &dyn Console, check: bool, dump: Option<&str>, output: &Output<'_>, totals: &mut Totals) {
    let source = match input_read(console) {
        Ok(source) => source,
        Err(error) => {
            output.error(&format!("nya format: standard input did not read: {error}"));
            totals.exit_code = EXIT_ENVIRONMENT;
            return;
        }
    };
    if let Some(stage) = dump {
        tree_dump(&parse(&source, FileId(0), INPUT_STEM), &source, INPUT_STEM, stage, output);
    }
    match source_format(source, INPUT_STEM) {
        Ok((source, text)) if check => {
            totals.add(&Formatted::Done(difference_find(&source, &text)), INPUT_SHOWN, check, output);
        }
        Ok((_, text)) => {
            // The bytes as they are outside `json`: a string or a comment that is not UTF-8 is the checker's to report.
            let written = match output.format {
                Format::Json => output_event("stdout", &text).render(Format::Json).into_bytes(),
                Format::Short | Format::Human => text,
            };
            if let Err(error) = console.output_write_checked(&written) {
                output.error(&format!("nya format: standard output was not written: {error}"));
                totals.exit_code = EXIT_ENVIRONMENT;
            }
        }
        Err(formatted) => totals.add(&formatted, INPUT_SHOWN, check, output),
    }
}

/// Standard input to its end.
fn input_read(console: &dyn Console) -> io::Result<Vec<u8>> {
    let mut source = Vec::new();
    let mut chunk = vec![0; INPUT_CHUNK_BYTES];
    loop {
        match console.input_read(&mut chunk) {
            Ok(0) => return Ok(source),
            Ok(count) => source.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// The run's exit code and the counts of its summary.
#[derive(Default)]
struct Totals {
    exit_code: u8,
    errors: u64,
    warnings: u64,
    /// The files that were formatted, or under `+check` would be.
    changed: u64,
}

impl Totals {
    /// Reports one file: its diagnostics and, under `+check`, its difference as events, and on standard error a
    /// formatter fault and a failed write.
    fn add(&mut self, formatted: &Formatted, shown: &str, check: bool, output: &Output<'_>) {
        let exit_code = match formatted {
            Formatted::Done(None) => EXIT_SUCCESS,
            Formatted::Done(Some(place)) => {
                self.changed += 1;
                if check {
                    output.event(&difference_event(shown, *place));
                    EXIT_PROGRAM
                } else {
                    harness::log!(Level::Info, "format.replaced", text = shown);
                    EXIT_SUCCESS
                }
            }
            Formatted::Erroneous { source, diagnostics } => {
                let lines = LineIndex::new(source);
                let views = [SourceView { path: shown, source, lines: &lines }];
                let reported = diagnostics_report(diagnostics, &views, output);
                let count =
                    |name| reported.counts.iter().find(|(known, _)| *known == name).map_or(0, |(_, count)| *count);
                self.errors += count("errors");
                self.warnings += count("warnings");
                reported.exit_code
            }
            Formatted::Refused(refusal) => {
                self.errors += 1;
                output.error(&format!("nya format: `{shown}` is left as it is: {refusal}"));
                EXIT_INTERNAL
            }
            Formatted::Unwritten(error) => {
                self.errors += 1;
                output.error(&format!("nya format: `{shown}` was not written: {error}"));
                EXIT_ENVIRONMENT
            }
        };
        self.exit_code = self.exit_code.max(exit_code);
    }

    fn outcome(self) -> Outcome {
        Outcome {
            exit_code: self.exit_code,
            counts: vec![("errors", self.errors), ("warnings", self.warnings), ("changed", self.changed)],
            database: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_is_at_the_first_byte_that_changes() {
        assert_eq!(difference_find(b"scope a;\n", b"scope a;\n"), None);
        assert_eq!(difference_find(b"scope a;\n  x", b"scope a;\n    x"), Some(Position { line: 2, column: 3 }));
        assert_eq!(difference_find(b"scope a;", b"scope a;\n"), Some(Position { line: 1, column: 9 }));
    }

    #[test]
    fn a_source_with_errors_is_left_as_it_is() {
        let source = b"scope main;\nconst a:=1;\nconst b := (;\n".to_vec();
        match source_format(source.clone(), "main") {
            Err(Formatted::Erroneous { source: kept, diagnostics }) => {
                assert_eq!(kept, source);
                assert!(!diagnostics.is_empty());
            }
            _ => panic!("a syntax error leaves the file"),
        }
    }
}
