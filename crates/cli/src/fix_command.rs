//! `nya fix [path]`, R-141: applies every certain edit of a program's diagnostics, never a suggested one, to all of
//! its files or to none.
//!
//! The program is checked in rounds over the files held in memory. A round applies the edits of as many diagnostics
//! as stand clear of each other, all of one diagnostic's or none, and the next round checks the result, until no
//! certain edit is left; only then is anything written. A file whose syntax a round's edits break further goes back
//! to its text before them and is edited no more, and so do all files of a round that breaks a program without errors,
//! while the others go on. The toolchain's `std/` and the vendored packages are not the program's to edit, by whatever
//! link they are reached, so their diagnostics are reported alone.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use frontend::database::{Database, SourceText};
use frontend::diagnostic::{Applicability, Code, Diagnostic, Edit, FileId, LineIndex, Severity, SourceView, Span};
use frontend::loader::{self, Layout, Loaded, SOURCE_EXTENSION, VENDOR_DIRECTORY};
use harness::crash::{self, NotSupported};
use harness::jobs::Executor;
use harness::log::Level;
use harness::sim::{FileSystem, Platform, ReplaceError, Replacement, files_replace};

use crate::commands::Invocation;
use crate::format_command::{FileKind, file_kind};
use crate::{EXIT_ENVIRONMENT, EXIT_USAGE, Output, Target, program_report, std_directory};

/// The rounds, dropped ones too, after which edits that still make new ones are a fault of the compiler's: touching
/// edits halve each round, and one fix reveals the next a few times, not without end.
const ROUNDS_MAX: usize = 64;

pub(crate) fn fix(
    invocation: &Invocation,
    target: &Target,
    platform: &Platform,
    executor: &dyn Executor,
    output: &Output<'_>,
) -> u8 {
    let _span = harness::probe!("fix");
    let (project, root) = match target {
        Target::Nothing | Target::Directory => harness::not_supported("P5"),
        Target::Missing => {
            let path = invocation.positionals.first().map_or("", String::as_str);
            output.error(&format!("nya fix: `{path}` does not exist"));
            return EXIT_USAGE;
        }
        Target::File { project, root } => (project, root),
    };
    match file_kind(root) {
        FileKind::Source => {}
        FileKind::Later(phase) => {
            output.error(&format!("nya fix: `{}`: not supported yet: {phase}", root.display()));
            return EXIT_USAGE;
        }
        FileKind::Other => {
            output.error(&format!("nya fix: `{}` is no `.{SOURCE_EXTENSION}` file", root.display()));
            return EXIT_USAGE;
        }
    }
    output.counts.name(&["errors", "warnings", "changed", "edits"]);
    let layout = Layout { std: std_directory(platform), project: project.clone() };
    // Loading or checking the program may stop at what a later phase brings, before a file is written: what the named
    // file's text alone decides is fixed all the same, and the phase reported.
    let settle = |depth| rounds_settle(platform, executor, &layout, root, depth);
    let (settled, stopped) = match crash::not_supported_catch(|| settle(Depth::Program)) {
        Ok(settled) => (settled, None),
        Err(phase) => (settle(Depth::File), Some(phase)),
    };
    let Settled { round, originals, held } = settled;
    let (replacements, edits) = replacements_find(originals, &held);
    harness::counter!("fix.edits", edits);
    if let Err(failed) = files_replace(platform.files.as_ref(), &replacements) {
        write_failure_report(&failed, &replacements, output);
        return EXIT_ENVIRONMENT;
    }
    output.counts.add("changed", replacements.len() as u64);
    output.counts.add("edits", edits);
    if let Some(NotSupported(phase)) = stopped {
        if !replacements.is_empty() {
            output.error(&format!("nya fix: changed `{}` before it stopped, edits {edits}", root.display()));
        }
        harness::not_supported(phase);
    }
    program_report(&round.loaded, |file| round.loaded.file_check(file).0, output)
}

/// What a round asks of the program.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Depth {
    /// The named file's own diagnostics, those its text alone gives, no import loaded.
    File,
    /// Every file's diagnostics, the checker's among them.
    Program,
}

/// Where the rounds ended.
struct Settled {
    round: Round,
    /// Each edited file as it stood before.
    originals: BTreeMap<PathBuf, Original>,
    held: Arc<HeldFiles>,
}

/// Checks to `depth` and applies the certain edits to files held in memory until none is left.
fn rounds_settle(platform: &Platform, executor: &dyn Executor, layout: &Layout, root: &Path, depth: Depth) -> Settled {
    let held = Arc::new(HeldFiles { files: platform.files.clone(), texts: Mutex::default() });
    let checked = Platform { files: held.clone(), ..platform.clone() };
    let check = || Round::check(&checked, executor, layout, root, depth);
    let mut originals: BTreeMap<PathBuf, Original> = BTreeMap::new();
    let mut round = check();
    // The files whose edits made them worse.
    let mut kept: BTreeSet<PathBuf> = BTreeSet::new();
    let mut rounds = 0;
    loop {
        let fixes = round.fixes(layout, root, &held, &kept);
        if fixes.is_empty() {
            break;
        }
        assert!(rounds < ROUNDS_MAX, "the certain edits of `{}` never settle", root.display());
        for fix in &fixes {
            held.hold(&fix.path, fix.after.clone());
        }
        rounds += 1;
        let next = check();
        // Of the edited files alone, each dropped round keeps one more file from the next.
        let mut worse: BTreeSet<PathBuf> = next.worse(&round).iter().map(|path| held.key(path)).collect();
        worse.retain(|path| fixes.iter().any(|fix| fix.path == *path));
        if !worse.is_empty() || (next.has_errors() && !round.has_errors()) {
            harness::log!(Level::Error, "fix.round_dropped", rounds as u64, worse.len() as u64);
            for fix in fixes {
                held.hold(&fix.path, fix.before);
                if worse.is_empty() || worse.contains(&fix.path) {
                    kept.insert(fix.path);
                }
            }
            continue;
        }
        for fix in fixes {
            originals.entry(fix.path).or_insert(Original { text: fix.before, edits: 0 }).edits += fix.edits;
        }
        round = next;
    }
    harness::counter!("fix.rounds", rounds as u64);
    // As `nya check` refuses it: once nothing else is wrong, and here before anything is written.
    if depth == Depth::Program
        && !round.has_errors()
        && let Some(phase) = round.loaded.database.phase_awaited()
    {
        harness::not_supported(phase);
    }
    Settled { round, originals, held }
}

/// An edited file's text before the run and the edits applied to it.
struct Original {
    text: Vec<u8>,
    edits: u64,
}

/// The files to write, those whose text the run changed, and the edits that changed them.
fn replacements_find(originals: BTreeMap<PathBuf, Original>, held: &HeldFiles) -> (Vec<Replacement>, u64) {
    let mut edits = 0;
    let mut replacements = Vec::new();
    for (path, original) in originals {
        let after = held.text(&path);
        if after != original.text {
            edits += original.edits;
            replacements.push(Replacement { path, before: original.text, after });
        }
    }
    (replacements, edits)
}

/// Reports the write that kept every file from being written as the one error of the run, at its file, and says where
/// the old text of a file stands that could not get it back.
fn write_failure_report(failed: &ReplaceError, replacements: &[Replacement], output: &Output<'_>) {
    let path = failed.path.to_string_lossy();
    let diagnostic = if failed.unrestored.is_empty() {
        Diagnostic::write_failed(FileId(0), &path, &format!("{}; no file was written", failed.error))
    } else {
        let mut message = format!("`{path}` was not written: {}", failed.error);
        for old in &failed.unrestored {
            let (path, beside) = (old.path.display(), old.beside.display());
            message.push_str(&format!("; `{path}` could not be put back, and its old text is in `{beside}`"));
        }
        Diagnostic::error(Code::EnvironmentFailed, message)
            .with_primary(Span::new(FileId(0), 0, 0), "the write that failed")
    };
    let replacement = replacements.iter().find(|replacement| replacement.path == failed.path);
    let source = replacement.map_or(&[][..], |replacement| &replacement.before);
    let lines = LineIndex::new(source);
    output.diagnostic(&diagnostic, &[SourceView { path: &path, source, lines: &lines }]);
}

/// The program as one round checked it: each file's diagnostics, in the database's file order.
struct Round {
    loaded: Loaded,
    diagnostics: Vec<Vec<Diagnostic>>,
}

/// One file's edits in a round.
struct Fix {
    path: PathBuf,
    before: Vec<u8>,
    after: Vec<u8>,
    edits: u64,
}

impl Round {
    fn check(platform: &Platform, executor: &dyn Executor, layout: &Layout, root: &Path, depth: Depth) -> Self {
        let _span = harness::probe!("fix.round");
        let loaded = match depth {
            Depth::File => {
                let mut database = Database::new(layout.clone(), executor.thread_count());
                let text = match platform.files.read(root) {
                    Ok(bytes) => SourceText::read(bytes),
                    Err(error) => SourceText::Failed(error.to_string()),
                };
                database.apply_edit(&[root.to_path_buf()], vec![text]);
                Loaded { database, files: Vec::new(), import_diagnostics: Vec::new() }
            }
            Depth::Program => loader::load(platform, executor, layout.clone(), root),
        };
        let file_check = |file| {
            let (diagnostics, form) = loaded.file_check(file);
            // A form of a later phase in a file that did not parse waits for the fix of its syntax.
            match form.filter(|_| loaded.database.file_diagnostics(file).is_empty()) {
                Some(NotSupported(phase)) => harness::not_supported(phase),
                None => diagnostics,
            }
        };
        let diagnostics = |&file| match depth {
            Depth::File => loaded.database.file_diagnostics(file).to_vec(),
            Depth::Program => file_check(file),
        };
        let diagnostics = loaded.database.files().iter().map(diagnostics).collect();
        Self { loaded, diagnostics }
    }

    /// The round's edits by file, each real file once, however many paths name it, and none of a `kept` one. A file is
    /// foreign by the path shown or by the one its links end at. Any `vendor/` counts, since a file named inside one
    /// makes its own directory the project root.
    fn fixes(&self, layout: &Layout, root: &Path, held: &HeldFiles, kept: &BTreeSet<PathBuf>) -> Vec<Fix> {
        let database = &self.loaded.database;
        let (std, named) = (held.key(&layout.std), held.key(root));
        let foreign = |path: &Path| {
            [&layout.std, &std].iter().any(|std| path.starts_with(std))
                || path.iter().any(|part| part == VENDOR_DIRECTORY)
        };
        let mut seen = BTreeSet::new();
        let mut fixes = Vec::new();
        for (&file, diagnostics) in database.files().iter().zip(&self.diagnostics) {
            let shown = database.path(file);
            let edits = edits_select(diagnostics);
            if edits.is_empty() {
                continue;
            }
            let path = held.key(shown);
            if path != named && (foreign(shown) || foreign(&path)) {
                continue;
            }
            if kept.contains(&path) || !seen.insert(path.clone()) {
                continue;
            }
            let before = database.text(file).bytes().to_vec();
            let after = edits_apply(&before, &edits);
            fixes.push(Fix { path, before, after, edits: edits.len() as u64 });
        }
        fixes
    }

    fn has_errors(&self) -> bool {
        self.diagnostics.iter().flatten().any(is_error)
    }

    /// The files with more syntax errors than in `before`.
    fn worse(&self, before: &Round) -> Vec<PathBuf> {
        let faults = |round: &Round, path: &Path| {
            let database = &round.loaded.database;
            let file = database.file(path);
            file.map_or(0, |file| database.file_diagnostics(file).iter().filter(|fault| is_error(fault)).count())
        };
        let database = &before.loaded.database;
        let paths = database.files().iter().map(|&file| database.path(file));
        paths.filter(|path| faults(self, path) > faults(before, path)).map(Path::to_path_buf).collect()
    }
}

fn is_error(diagnostic: &Diagnostic) -> bool {
    diagnostic.severity == Severity::Error
}

/// The certain edits of one round over a file's diagnostics, in position order. A diagnostic's certain edits are one
/// fix, taken whole or not at all; one that touches a fix taken before it, by the position of its first edit, waits
/// for the next round, since the text it was written for changes under it. Two edits touch when they share a byte or
/// an end, so two insertions never meet at one place in an order nobody chose.
fn edits_select(diagnostics: &[Diagnostic]) -> Vec<&Edit> {
    let touch = |left: &Edit, right: &Edit| left.span.start <= right.span.end && right.span.start <= left.span.end;
    let mut fixes: Vec<Vec<&Edit>> = diagnostics
        .iter()
        .map(|diagnostic| {
            let certain = diagnostic.edits.iter().filter(|edit| edit.applicability == Applicability::Certain);
            let mut edits: Vec<&Edit> = certain.collect();
            assert!(edits.iter().all(|edit| edit.span.file == FileId(0)), "an edit is of its diagnostic's own file");
            edits.sort_by_key(|edit| (edit.span.start, edit.span.end));
            edits
        })
        .filter(|edits| !edits.is_empty() && !edits.windows(2).any(|pair| pair[0].span.end > pair[1].span.start))
        .collect();
    fixes.sort_by_key(|edits| edits[0].span.start);
    let mut taken: Vec<&Edit> = Vec::new();
    for edits in fixes {
        if !edits.iter().any(|edit| taken.iter().any(|earlier| touch(earlier, edit))) {
            taken.extend(edits);
        }
    }
    taken.sort_by_key(|edit| (edit.span.start, edit.span.end));
    taken
}

/// The source with edits applied that lie in position order and apart.
fn edits_apply(source: &[u8], edits: &[&Edit]) -> Vec<u8> {
    let mut text = Vec::with_capacity(source.len());
    let mut copied = 0;
    for edit in edits {
        text.extend_from_slice(&source[copied..edit.span.start as usize]);
        text.extend_from_slice(edit.text.as_bytes());
        copied = edit.span.end as usize;
    }
    text.extend_from_slice(&source[copied..]);
    text
}

/// The files with every read kept, a failed one too, so all rounds check one state of the disk, and the edited ones
/// held in memory. A load only reads, so nothing passes a write on.
struct HeldFiles {
    files: Arc<dyn FileSystem>,
    texts: Mutex<BTreeMap<PathBuf, Result<Vec<u8>, ReadFault>>>,
}

/// A failed read's error, which `io::Error` does not copy.
#[derive(Clone)]
struct ReadFault {
    kind: io::ErrorKind,
    code: Option<i32>,
    message: String,
}

impl From<io::Error> for ReadFault {
    fn from(error: io::Error) -> Self {
        Self { kind: error.kind(), code: error.raw_os_error(), message: error.to_string() }
    }
}

impl From<ReadFault> for io::Error {
    fn from(fault: ReadFault) -> Self {
        fault.code.map_or_else(|| Self::new(fault.kind, fault.message), Self::from_raw_os_error)
    }
}

impl HeldFiles {
    /// The one path of a file that several may name through symbolic links.
    fn key(&self, path: &Path) -> PathBuf {
        self.files.canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    fn hold(&self, path: &Path, text: Vec<u8>) {
        self.texts.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_path_buf(), Ok(text));
    }

    /// The text of an edited file, which is held.
    fn text(&self, path: &Path) -> Vec<u8> {
        let texts = self.texts.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(Ok(text)) = texts.get(path) else { panic!("`{}` was edited and is not held", path.display()) };
        text.clone()
    }

    fn refused(path: &Path) -> io::Error {
        io::Error::new(io::ErrorKind::ReadOnlyFilesystem, format!("{}: a check writes no file", path.display()))
    }
}

impl FileSystem for HeldFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let key = self.key(path);
        if let Some(held) = self.texts.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return held.clone().map_err(io::Error::from);
        }
        let read = self.files.read(path).map_err(ReadFault::from);
        // Two paths of one file may be read at once, and the first to finish is the one all rounds see.
        let mut texts = self.texts.lock().unwrap_or_else(PoisonError::into_inner);
        texts.entry(key).or_insert(read).clone().map_err(io::Error::from)
    }

    fn write(&self, path: &Path, _bytes: &[u8]) -> io::Result<()> {
        Err(Self::refused(path))
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        self.files.read_dir(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.files.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        Err(Self::refused(path))
    }

    fn rename(&self, from: &Path, _to: &Path) -> io::Result<()> {
        Err(Self::refused(from))
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.files.canonicalize(path)
    }

    fn is_symlink(&self, path: &Path) -> bool {
        self.files.is_symlink(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(edits: &[(Applicability, u32, u32, &str)]) -> Diagnostic {
        let mut diagnostic = Diagnostic::error(Code::ImportUnresolved, "an error");
        diagnostic.edits = edits
            .iter()
            .map(|&(applicability, start, end, text)| Edit {
                applicability,
                span: Span::new(FileId(0), start, end),
                text: text.to_owned(),
            })
            .collect();
        diagnostic
    }

    fn fixed(source: &str, diagnostics: &[Diagnostic]) -> String {
        String::from_utf8(edits_apply(source.as_bytes(), &edits_select(diagnostics))).expect("the edits are text")
    }

    use Applicability::{Certain, Suggested};

    #[test]
    fn certain_edits_apply_in_position_order_and_suggested_ones_never() {
        let diagnostics = [
            diagnostic(&[(Certain, 6, 7, "G"), (Suggested, 3, 4, "D")]),
            diagnostic(&[(Suggested, 0, 1, "A")]),
            diagnostic(&[(Certain, 1, 2, "")]),
        ];
        assert_eq!(fixed("abcdefgh", &diagnostics), "acdefGh");
    }

    #[test]
    fn a_fix_that_touches_an_earlier_one_waits_whole() {
        let moved = diagnostic(&[(Certain, 0, 2, ""), (Certain, 6, 6, "ab")]);
        let inside = diagnostic(&[(Certain, 1, 3, "x"), (Certain, 4, 5, "y")]);
        let same_place = diagnostic(&[(Certain, 6, 6, "z")]);
        let beside = diagnostic(&[(Certain, 2, 3, "c")]);
        let clear = diagnostic(&[(Certain, 7, 8, "H")]);
        let diagnostics = [same_place, inside, beside, clear, moved];
        assert_eq!(fixed("abcdefgh", &diagnostics), "cdefabgH", "only the fix clear of the first is taken with it");
    }

    #[test]
    fn edits_that_cancel_out_count_for_nothing() {
        let files = harness::sim::SimulatedFileSystem::new(harness::sim::Seed(0), harness::sim::Faults::NONE);
        let held = HeldFiles { files: Arc::new(files), texts: Mutex::default() };
        let mut originals = BTreeMap::new();
        for (path, text, edits) in [("/a.nl", "same", 2), ("/b.nl", "old", 3)] {
            held.hold(Path::new(path), if path == "/a.nl" { b"same".to_vec() } else { b"new".to_vec() });
            originals.insert(PathBuf::from(path), Original { text: text.as_bytes().to_vec(), edits });
        }
        let (replacements, edits) = replacements_find(originals, &held);
        let paths: Vec<&Path> = replacements.iter().map(|replacement| replacement.path.as_path()).collect();
        assert_eq!((paths, edits), (vec![Path::new("/b.nl")], 3));
    }

    #[test]
    fn a_fix_that_overlaps_itself_is_not_applied() {
        assert_eq!(fixed("abcd", &[diagnostic(&[(Certain, 0, 3, "x"), (Certain, 2, 4, "y")])]), "abcd");
    }
}
