//! Loading, COMPILER_SPEC, Packages and the loader: a fixpoint over the database. It sets the root file as an input,
//! reads each new file's `file_summary` for its imports, adds each file they name, and repeats until no import is new,
//! so each file parses once, in `file_parse`, and the loader parses nothing itself. A round reads its new files
//! through `FileSystem` and summarizes them through `jobs::map`, one job per file over its own database clone, results
//! in path order whatever thread ran them, in batches of one file per thread with the trees past `file_parse`'s LRU
//! dropped after each, so a load holds at most twice the threads' trees. An import resolves under the toolchain's
//! `std/` or the project root, R-021; git paths and directories arrive at P5.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::crash::{PanicRecord, panic_resume};
use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::sim::{FileSystem, Platform};

use crate::database::{Database, FileSummary, Import, SourceFile, SourceText};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};

/// The variable that names the toolchain's `std/` for tests, over both other places.
pub const STD_VARIABLE: &str = "NYA_STD";
pub const STD_DIRECTORY: &str = "std";
pub const VENDOR_DIRECTORY: &str = "vendor";
pub const SOURCE_EXTENSION: &str = "nl";

/// Where imports resolve: the toolchain's `std/` and the project root, which holds `vendor/` and `out/`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Layout {
    pub std: PathBuf,
    pub project: PathBuf,
}

/// The toolchain's `std/`, PROJECT_SPEC, Week 4: `NYA_STD` when set, else `<directory of the nya executable>/../std`
/// when present, else the `std/` of the checkout the executable was built from, `checkout`.
pub fn std_directory(platform: &Platform, checkout: &Path) -> PathBuf {
    if let Some(path) = platform.environment.variable(STD_VARIABLE).filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    let beside = platform
        .environment
        .executable_path()
        .ok()
        .and_then(|executable| Some(executable.parent()?.parent()?.join(STD_DIRECTORY)));
    match beside {
        Some(beside) if platform.files.exists(&beside) => beside,
        _ => checkout.to_path_buf(),
    }
}

/// A single file's project root, its directory joined onto `current`, so it is absolute whenever `current` is, and the
/// file's path from that root, the one form an import naming the file resolves to, so a cycle back to it loads it once.
pub fn project_root(file: &Path, current: &Path) -> (PathBuf, PathBuf) {
    let project = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => current.join(parent),
        _ => current.to_path_buf(),
    };
    let root = match file.file_name() {
        Some(name) => project.join(name),
        None => current.join(file),
    };
    (project, root)
}

/// Why an import names no file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ImportProblem {
    /// A path with an empty, `.` or `..` segment, which names nothing from the project root.
    NotAPath,
    /// The file the path names does not exist.
    Missing(PathBuf),
}

/// The file an import's path names, from its text alone: under `std/` for a first segment `std`, else from the project
/// root, its last segment with `.nl`. Whether the file exists is its read's to say, so a read that fails for another
/// reason carries its OS error, R-380. A git path, whose first segment holds a dot, R-286, and a directory's scope,
/// R-021, `scope "std"` among them, are P5's.
pub fn import_resolve(layout: &Layout, text: &str) -> Result<PathBuf, ImportProblem> {
    let segments: Vec<&str> = text.split('/').collect();
    if segments.iter().any(|segment| segment.is_empty() || *segment == "." || *segment == "..") {
        return Err(ImportProblem::NotAPath);
    }
    let (directory, rest) = match segments[0] {
        STD_DIRECTORY => (&layout.std, &segments[1..]),
        first if first.contains('.') => harness::not_supported("P5"),
        _ => (&layout.project, &segments[..]),
    };
    let Some((last, _)) = rest.split_last() else { harness::not_supported("P5") };
    let base = rest.iter().fold(directory.clone(), |path, segment| path.join(segment));
    Ok(base.with_file_name(format!("{last}.{SOURCE_EXTENSION}")))
}

/// The one diagnostic of an import that names no file, at its path literal, R-143.
fn import_diagnostic(problem: &ImportProblem, text: &str, import: &Import) -> Diagnostic {
    let span = Span::new(FileId(0), import.span[0], import.span[1]);
    match problem {
        ImportProblem::NotAPath => {
            Diagnostic::error(Code::ImportUnresolved, format!("`{text}` is no path from the project root or `std/`"))
                .with_primary(span, "imported here")
                .with_note("a path's segments are names, none empty, `.` or `..`")
        }
        ImportProblem::Missing(path) => Diagnostic::error(
            Code::ImportUnresolved,
            format!("`{text}` names no file: `{}` does not exist", path.display()),
        )
        .with_primary(span, "imported here"),
    }
}

/// A file of the load and the round that added it, 0 for a root.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LoadedFile {
    pub file: SourceFile,
    pub round: u32,
}

const _: () = assert!(size_of::<LoadedFile>() == 12);

/// The loaded program: the database, its files in load order, by round and then by path, and each import that names
/// no file as a diagnostic in its importing file, once per path.
pub struct Loaded {
    pub database: Database,
    pub files: Vec<LoadedFile>,
    pub import_diagnostics: Vec<(SourceFile, Diagnostic)>,
}

impl Loaded {
    /// A file's diagnostics, its own and its imports', in position order.
    pub fn diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let mut diagnostics: Vec<Diagnostic> = self.database.file_diagnostics(file).as_ref().clone();
        diagnostics.extend(
            self.import_diagnostics
                .iter()
                .filter(|(importer, _)| *importer == file)
                .map(|(_, diagnostic)| diagnostic.clone()),
        );
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        diagnostics
    }

    /// The files that imports reach from a file directly in the project root, that file among them: a program whose
    /// imports all resolve from there.
    fn files_rooted(&self) -> BTreeSet<&Path> {
        let database = &self.database;
        let layout = database.layout();
        let mut pending: Vec<SourceFile> = database.files().to_vec();
        pending.retain(|&file| database.path(file).parent() == Some(layout.project.as_path()));
        let mut rooted: BTreeSet<&Path> = pending.iter().map(|&file| database.path(file)).collect();
        while let Some(file) = pending.pop() {
            let summary = database.file_summary(file);
            for import in &summary.imports {
                let resolved = import_resolve(layout, summary.import_path(import)).ok();
                if let Some(imported) = resolved.and_then(|path| database.file(&path))
                    && rooted.insert(database.path(imported))
                {
                    pending.push(imported);
                }
            }
        }
        rooted
    }

    /// Each import that names one file from the project root and another from its importer's directory, the root of
    /// that file alone, as a diagnostic in its importing file. One of `files_rooted` means the first.
    pub fn imports_ambiguous(&self, files: &dyn FileSystem) -> Vec<(SourceFile, Diagnostic)> {
        let database = &self.database;
        let layout = database.layout();
        let rooted = self.files_rooted();
        let mut found = Vec::new();
        for &file in database.files().iter().filter(|&&file| !rooted.contains(database.path(file))) {
            let Some(directory) = database.path(file).parent() else { continue };
            let beside = Layout { project: directory.to_path_buf(), ..layout.clone() };
            let summary = database.file_summary(file);
            for import in &summary.imports {
                let text = summary.import_path(import);
                let (Ok(taken), Ok(other)) = (import_resolve(layout, text), import_resolve(&beside, text)) else {
                    continue;
                };
                let differ = match (files.canonicalize(&taken), files.canonicalize(&other)) {
                    (Ok(taken), Ok(other)) => taken != other,
                    _ => false,
                };
                if differ {
                    let (taken, other) = (taken.display(), other.display());
                    let diagnostic = Diagnostic::error(
                        Code::ImportUnresolved,
                        format!("`{text}` names two files: `{taken}` and `{other}`"),
                    )
                    .with_primary(Span::new(FileId(0), import.span[0], import.span[1]), "imported here")
                    .with_note("the first is from the project root, the second from this file's directory");
                    found.push((file, diagnostic));
                }
            }
        }
        found
    }
}

/// The first import that named a pending file: its importing file, the import and its text.
type Importer = (SourceFile, Import, String);

/// Loads the program of one root file, `load_roots` with that file alone.
pub fn load(platform: &Platform, executor: &dyn Executor, layout: Layout, root: &Path) -> Loaded {
    load_roots(platform, executor, layout, &[root.to_path_buf()])
}

/// Loads the program of `roots`, which no import names, and the prelude, `std/core.nl`, R-258: the fixpoint of
/// COMPILER_SPEC, Packages and the loader. A prelude that does not exist loads nothing, nor one that vanishes before
/// its read, and a name it would declare is the checker's to miss. An imported file whose read finds nothing is the
/// import's diagnostic, `N0007`, unless a directory stands there, P5's; any other failed read is the file's own
/// diagnostic, carrying its OS error, R-380. A job that crashed ends the load once its round's other jobs finished,
/// through the crash funnel, which keeps the job's own panic.
pub fn load_roots(platform: &Platform, executor: &dyn Executor, layout: Layout, roots: &[PathBuf]) -> Loaded {
    let _span = harness::probe!("load");
    let prelude = layout.std.join(crate::check::PRELUDE_FILE);
    let mut database = Database::new(layout, executor.thread_count());
    let mut files = Vec::new();
    let mut import_diagnostics = Vec::new();
    let mut known: BTreeSet<PathBuf> = roots.iter().cloned().collect();
    let mut refused: BTreeSet<String> = BTreeSet::new();
    let mut pending: BTreeMap<PathBuf, Option<Importer>> = roots.iter().map(|root| (root.clone(), None)).collect();
    if platform.files.exists(&prelude) && known.insert(prelude.clone()) {
        pending.insert(prelude.clone(), None);
    }
    let mut round: u32 = 0;
    while !pending.is_empty() {
        let _round = harness::probe!("load.round", u64::from(round));
        harness::log!(Level::Debug, "load.round", u64::from(round), pending.len() as u64);
        let reads = sources_read(platform, executor, pending.keys().cloned().collect());
        let mut paths = Vec::with_capacity(reads.len());
        let mut texts = Vec::with_capacity(reads.len());
        for ((path, importer), read) in pending.into_iter().zip(reads) {
            match (read, importer) {
                (Err(error), None) if path == prelude && error.kind() == io::ErrorKind::NotFound => {
                    harness::log!(Level::Debug, "load.prelude_missing", text = &path.to_string_lossy());
                }
                (Err(error), Some((file, import, text))) if error.kind() == io::ErrorKind::NotFound => {
                    if platform.files.read_dir(&path.with_extension("")).is_ok() {
                        harness::not_supported("P5");
                    }
                    import_diagnostics.push((file, import_diagnostic(&ImportProblem::Missing(path), &text, &import)));
                }
                (read, _) => {
                    paths.push(path);
                    texts.push(match read {
                        Ok(bytes) => SourceText::read(bytes),
                        Err(error) => SourceText::Failed(error.to_string()),
                    });
                }
            }
        }
        let edit = database.apply_edit(&paths, texts);
        let summaries = files_summarize(&mut database, executor, &edit.added);
        let mut next = BTreeMap::new();
        for (&file, summary) in edit.added.iter().zip(summaries) {
            files.push(LoadedFile { file, round });
            for import in &summary.imports {
                let text = summary.import_path(import);
                match import_resolve(database.layout(), text) {
                    Ok(path) => {
                        if known.insert(path.clone()) {
                            next.insert(path, Some((file, *import, text.to_owned())));
                        }
                    }
                    Err(problem) => {
                        if refused.insert(text.to_owned()) {
                            import_diagnostics.push((file, import_diagnostic(&problem, text, import)));
                        }
                    }
                }
            }
        }
        pending = next;
        round += 1;
    }
    let peak = database.trees_peak();
    harness::counter!("load.rounds", u64::from(round));
    harness::counter!("load.cache_hits", database.cache_hits());
    harness::counter!("load.trees_peak", peak.trees);
    harness::counter!("load.tree_bytes_peak", peak.bytes);
    Loaded { database, files, import_diagnostics }
}

/// Each file's summary, in the files' order, through `jobs::map` in batches of one file per thread, the trees past
/// `file_parse`'s LRU dropped after each batch. The files go largest first, so a batch's files are of like size and
/// its threads finish together at the barrier the eviction needs.
fn files_summarize(database: &mut Database, executor: &dyn Executor, files: &[SourceFile]) -> Vec<Arc<FileSummary>> {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(database.text(files[index]).bytes().len()));
    let mut summaries: Vec<Option<Arc<FileSummary>>> = vec![None; files.len()];
    for batch in order.chunks(executor.thread_count().max(1)) {
        let jobs: Vec<(Database, SourceFile)> = batch.iter().map(|&index| (database.clone(), files[index])).collect();
        let batch_summaries = results(map(executor, jobs, Arc::new(|(database, file)| file_load(&database, file))));
        for (&index, summary) in batch.iter().zip(batch_summaries) {
            summaries[index] = Some(summary);
        }
        database.trees_evict();
    }
    summaries.into_iter().flatten().collect()
}

/// One file's job: its summary, its diagnostics and each declaration's copies, so its tree is read while it is the
/// thread's one cached tree and evicting it later costs no second parse.
fn file_load(database: &Database, file: SourceFile) -> Arc<FileSummary> {
    let summary = database.file_summary(file);
    database.file_diagnostics(file);
    for &declaration in &summary.declarations {
        database.signature_syntax(declaration);
    }
    let declarations = summary.declarations.len() as u64;
    harness::log!(Level::Debug, "load.file", database.text(file).bytes().len() as u64, declarations);
    harness::counter!("load.declarations", declarations);
    summary
}

/// Each path's bytes, read through `FileSystem`, one job per path.
fn sources_read(platform: &Platform, executor: &dyn Executor, paths: Vec<PathBuf>) -> Vec<io::Result<Vec<u8>>> {
    let files = platform.files.clone();
    results(map(executor, paths, Arc::new(move |path: PathBuf| source_read(files.as_ref(), &path))))
}

/// A file's bytes, or the OS error its read failed with, R-380.
fn source_read(files: &dyn FileSystem, path: &Path) -> io::Result<Vec<u8>> {
    let _span = harness::probe!("load.read");
    match files.read(path) {
        Ok(bytes) => {
            harness::counter!("load.files", 1);
            harness::counter!("load.bytes", bytes.len() as u64);
            Ok(bytes)
        }
        Err(error) => {
            harness::log!(Level::Warn, "load.read_failed", text = &format!("{}: {error}", path.display()));
            Err(error)
        }
    }
}

/// The jobs' outputs; a crashed job resumes its panic here, with its record, past the hook that made it.
fn results<Output>(outputs: Vec<Result<Output, PanicRecord>>) -> Vec<Output> {
    outputs
        .into_iter()
        .map(|output| match output {
            Ok(output) => output,
            Err(record) => panic_resume(record),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout { std: PathBuf::from("/toolchain/std"), project: PathBuf::from("/project") }
    }

    #[test]
    fn imports_resolve_under_std_and_the_project_root() {
        let not_supported = |text: &str| {
            let payload = std::panic::catch_unwind(|| import_resolve(&layout(), text));
            payload.err().and_then(|payload| payload.downcast_ref::<harness::NotSupported>().copied())
        };
        assert_eq!(import_resolve(&layout(), "std/io"), Ok(PathBuf::from("/toolchain/std/io.nl")));
        assert_eq!(import_resolve(&layout(), "game/world"), Ok(PathBuf::from("/project/game/world.nl")));
        assert_eq!(import_resolve(&layout(), "a/b.c"), Ok(PathBuf::from("/project/a/b.c.nl")));
        for text in ["", "/etc/passwd", "../outside", "a//b", "a/./b", "std/"] {
            assert_eq!(import_resolve(&layout(), text), Err(ImportProblem::NotAPath), "{text:?}");
        }
        assert_eq!(not_supported("std"), Some(harness::NotSupported("P5")), "the std directory's scope is P5's");
        assert_eq!(not_supported("github.com/a/b"), Some(harness::NotSupported("P5")), "a git path is P5's");
    }
}
