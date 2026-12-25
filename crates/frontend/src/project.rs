//! Which files belong to a project, R-442: the one answer that `nya check`, `nya query` and the language server share.
//!
//! 1. `Projects::file_place` gives a file its absolute path and the directory its imports resolve from: its project's,
//!    which `Projects::project_above` finds, or its own where it is in none.
//! 2. `Projects::sources` lists the files of a project, and none for a directory that is no project's;
//!    `Projects::sources_everywhere` lists those in `out/`, `vendor/` and hidden directories too.
//! 3. `SourceWalk` lists the files below a directory. It enters no `out/`, no `vendor/`, no hidden entry and no
//!    symbolic link, and a project's walk no other project either.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use harness::sim::{DirectoryEntry, EntryKind, FileSystem};

use crate::loader::{self, SOURCE_EXTENSION, VENDOR_DIRECTORY, is_absent, path_normalize};

/// The file that makes its directory a project, R-008.
pub const BUILD_FILE: &str = "build.nl";
/// The directories no walk enters, R-228's layout: what `nya` generates and the dependencies' own checkouts.
const DIRECTORIES_SKIPPED: &[&str] = &["out", VENDOR_DIRECTORY];
/// What no walk enters, not even `Projects::sources_everywhere`: git's own files, among which no source is.
const GIT_DIRECTORY: &str = ".git";
/// The file kinds of LANGUAGE_SPEC, The nya command, that a later phase brings, R-086, R-410 and R-408.
const EXTENSIONS_LATER: &[(&str, &str)] = &[("ni", "P5"), ("nc", "P8"), ("ns", "P8")];

/// A file and the directory its imports resolve from: its project's, or its own where it is in no project. The file's
/// path is absolute whenever the current directory is, in the one form an import naming the file resolves to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FilePlace {
    pub directory: PathBuf,
    pub file: PathBuf,
    pub is_in_project: bool,
}

/// Finds projects on one file system, whose toolchain has its `lib/` at `library`.
#[derive(Clone, Copy)]
pub struct Projects<'files> {
    pub(crate) files: &'files dyn FileSystem,
    library: &'files Path,
}

impl<'files> Projects<'files> {
    pub fn new(files: &'files dyn FileSystem, library: &'files Path) -> Self {
        Self { files, library }
    }

    /// The place of the file a user names, from the `current` directory.
    pub fn file_place(&self, file: &Path, current: &Path) -> FilePlace {
        let file = path_normalize(self.files, current, file);
        let own = file.parent().unwrap_or(&file);
        match self.project_above(own) {
            Some(directory) => FilePlace { directory, file, is_in_project: true },
            None => FilePlace { directory: own.to_path_buf(), file, is_in_project: false },
        }
    }

    /// The project a file in `directory` belongs to: the nearest directory, itself or above it, with a `build.nl`.
    pub fn project_above(&self, directory: &Path) -> Option<PathBuf> {
        let mut above = directory.to_path_buf();
        loop {
            if self.is_project(&mut above) {
                return Some(above);
            }
            if !self.directory_go_up(&mut above) {
                return None;
            }
        }
    }

    /// Makes `directory` the one above it, and says whether there is one. Above a symbolic link stands the parent of
    /// the directory it leads to, as `..` has it in `path_normalize`, so the way up is the one from inside the
    /// directory.
    fn directory_go_up(&self, directory: &mut PathBuf) -> bool {
        if self.files.is_symlink(directory)
            && let Ok(target) = self.files.canonicalize(directory)
        {
            *directory = target;
        }
        directory.pop()
    }

    /// `directory` and those above it up to `last`, or to the topmost where `last` is not among them: where the files
    /// stand that may import one in `directory` which is in no project, since an import names nothing above its root.
    pub fn directories_up(&self, directory: &Path, last: Option<&Path>) -> Vec<PathBuf> {
        let mut above = directory.to_path_buf();
        let mut found = vec![above.clone()];
        while last != Some(&above) && self.directory_go_up(&mut above) {
            found.push(above.clone());
        }
        found
    }

    /// Whether `directory`, which is the same when it returns, is a project's: a folder of the toolchain's `lib/` by
    /// its place, any other by its `build.nl`.
    pub fn is_project(&self, directory: &mut PathBuf) -> bool {
        is_library_folder(self.library, directory) || has_build_file(self.files, directory)
    }

    /// `is_project` for a directory whose entries are listed.
    pub(crate) fn is_listed_project(&self, directory: &mut PathBuf, entries: &[DirectoryEntry]) -> bool {
        is_library_folder(self.library, directory) || lists_build_file(self.files, directory, entries)
    }

    /// Every source file of the project in `directory`, in path order, and none where it is no project's: what a query
    /// of the whole program and the language server's references read. `asked`, a file or a directory in the project,
    /// may lie where no walk goes, in `vendor/` or `out/`: then every file below that entry is among them too. The
    /// error names the path that does not list. An interface file's declarations are its own, R-086, a later phase's.
    pub fn sources(&self, directory: &Path, asked: &Path) -> Result<Vec<PathBuf>, SourcesUnread> {
        if !self.is_project(&mut directory.to_path_buf()) {
            return Ok(Vec::new());
        }
        let mut walk = SourceWalk::of_project(*self);
        walk.path_add(directory, Path::new(""))?;
        for entry in entries_asked(directory, asked) {
            // The file asked about may be gone.
            if self.files.exists(&entry) {
                walk.path_add(&entry, &entry)?;
            }
        }
        walk.sources_found()
    }

    /// Every source file below a directory that is no project's, in path order, but for those of the projects below it.
    pub fn sources_below(&self, directory: &Path) -> Result<Vec<PathBuf>, SourcesUnread> {
        let mut walk = SourceWalk::of_project(*self);
        walk.path_add(directory, Path::new(""))?;
        walk.sources_found()
    }

    /// Every file of one of nya's kinds whose imports resolve from the project in `directory`: its sources and those
    /// in `out/`, `vendor/` and hidden directories, which `nya check` of such a file reads though they are no part of
    /// the project; in path order.
    pub fn sources_everywhere(&self, directory: &Path) -> Result<Vec<PathBuf>, (PathBuf, io::Error)> {
        let mut walk = SourceWalk { is_everywhere: true, ..SourceWalk::of_project(*self) };
        walk.path_add(directory, Path::new(""))?;
        let mut found: Vec<PathBuf> = walk.sources.into_keys().collect();
        found.extend(walk.later.into_iter().map(|(path, _)| directory.join(path)));
        found.sort();
        Ok(found)
    }

    /// Where the file at `path` stands when a symbolic link on the way to it hides that from its project in
    /// `directory`, whose walk finds it there alone.
    pub fn place_behind_link(&self, directory: &Path, path: &Path) -> Option<PathBuf> {
        let mut entry = directory.to_path_buf();
        let is_linked = match path.strip_prefix(directory) {
            Ok(below) => below.iter().any(|name| {
                entry.push(name);
                self.files.is_symlink(&entry)
            }),
            Err(_) => true,
        };
        is_linked.then(|| self.files.canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
    }
}

/// Why the files of a project are not known: a directory does not list, or a file is of a kind that a later phase
/// brings.
#[derive(Debug)]
pub enum SourcesUnread {
    Unlisted(PathBuf, io::Error),
    Later(PathBuf, &'static str),
}

impl From<(PathBuf, io::Error)> for SourcesUnread {
    fn from((path, error): (PathBuf, io::Error)) -> Self {
        Self::Unlisted(path, error)
    }
}

/// The entries on the way from a project's `directory` to `asked` that no walk enters.
fn entries_asked(directory: &Path, asked: &Path) -> impl Iterator<Item = PathBuf> {
    let mut entry = directory.to_path_buf();
    let names = asked.strip_prefix(directory).unwrap_or(Path::new("")).iter();
    names.filter_map(move |name| {
        entry.push(name);
        (!walk_enters(name)).then(|| entry.clone())
    })
}

/// Whether `directory` is a folder of the toolchain's `lib/`. It is a project by its place: `lib/std/build.nl` is a
/// module of `std` and no project's.
fn is_library_folder(library: &Path, directory: &Path) -> bool {
    directory.parent() == Some(library) && !library.as_os_str().is_empty()
}

/// Whether a file `build.nl` stands in `directory`, which is the same when it returns; a directory of that name makes
/// no project.
fn has_build_file(files: &dyn FileSystem, directory: &mut PathBuf) -> bool {
    directory.push(BUILD_FILE);
    // A document never saved is a file too, though the disk has none there to list.
    let is_file = files.exists(directory) && files.read_dir(directory).is_err();
    directory.pop();
    is_file
}

/// `has_build_file` for a directory whose entries are listed, which is asked for no more than where a link leads.
fn lists_build_file(files: &dyn FileSystem, directory: &mut PathBuf, entries: &[DirectoryEntry]) -> bool {
    let mark = entries.iter().find(|entry| entry.path.ends_with(BUILD_FILE));
    match mark.map(|entry| entry.kind) {
        Some(EntryKind::File | EntryKind::Special) => true,
        Some(EntryKind::Symlink) => has_build_file(files, directory),
        Some(EntryKind::Directory) | None => false,
    }
}

/// Whether a file at `path` makes a directory a project, so that its coming or going moves the files around it.
pub fn is_project_mark(path: &Path) -> bool {
    path.ends_with(BUILD_FILE)
}

/// The files of a walk, in path order, each once, by its canonical path, with the path that reached it first, which
/// messages show and whose stem and extension count.
pub type Sources = BTreeMap<PathBuf, PathBuf>;

/// What a file is by its path's extension: a source, one of nya's kinds that its phase brings, or none of them.
pub enum FileKind {
    Source,
    Later(&'static str),
    Other,
}

pub fn file_kind(path: &Path) -> FileKind {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    match EXTENSIONS_LATER.iter().find(|(known, _)| *known == extension) {
        Some((_, phase)) => FileKind::Later(phase),
        None if extension == SOURCE_EXTENSION => FileKind::Source,
        None => FileKind::Other,
    }
}

/// Whether a walk enters an entry of this name.
fn walk_enters(name: &OsStr) -> bool {
    let text = name.to_string_lossy();
    !text.starts_with('.') && !DIRECTORIES_SKIPPED.contains(&text.as_ref())
}

/// A walk over the files and directories a command names, though a path given names what no walk enters. `projects`
/// finds the projects below its start, for a walk that leaves them out and gathers them in `others`; a lenient one
/// leaves out what does not list, which is no error; one that goes everywhere enters all but `GIT_DIRECTORY`; `later`
/// holds each file of a kind a later phase brings, with the phase.
pub struct SourceWalk<'files> {
    files: &'files dyn FileSystem,
    projects: Option<Projects<'files>>,
    is_lenient: bool,
    is_everywhere: bool,
    pub sources: Sources,
    pub later: Vec<(PathBuf, &'static str)>,
    others: Vec<PathBuf>,
}

impl<'files> SourceWalk<'files> {
    /// A walk that enters the projects below its start too, `nya format`'s.
    pub fn whole(files: &'files dyn FileSystem) -> Self {
        Self {
            files,
            projects: None,
            is_lenient: false,
            is_everywhere: false,
            sources: Sources::new(),
            later: Vec::new(),
            others: Vec::new(),
        }
    }

    /// A walk that leaves the projects below its start out.
    fn of_project(projects: Projects<'files>) -> Self {
        Self { projects: Some(projects), ..Self::whole(projects.files) }
    }

    /// The files of a query or a request, which no file of a later phase may be among.
    fn sources_found(self) -> Result<Vec<PathBuf>, SourcesUnread> {
        if let Some((path, phase)) = self.later.into_iter().next() {
            return Err(SourcesUnread::Later(path, phase));
        }
        Ok(self.sources.into_keys().collect())
    }

    /// Adds the file at the canonical `path`, or each one below it; `false` for a file of no kind of nya's.
    pub fn path_add(&mut self, path: &Path, shown: &Path) -> Result<bool, (PathBuf, io::Error)> {
        match self.files.entries(path) {
            Ok(entries) => self.directories_add(entries, shown).map(|()| true),
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
                Ok(self.file_add(path.to_path_buf(), shown.to_path_buf()))
            }
            Err(error) => Err((shown.to_path_buf(), error)),
        }
    }

    fn file_add(&mut self, path: PathBuf, shown: PathBuf) -> bool {
        match file_kind(&shown) {
            FileKind::Source => {
                self.sources.entry(path).or_insert(shown);
            }
            FileKind::Later(phase) => self.later.push((shown, phase)),
            FileKind::Other => return false,
        }
        true
    }

    /// Adds the files among `entries`, those of the directory it starts at, and those of each directory below, one
    /// after the other in path order. No link is entered, so each directory is met once, and none is deeper than the
    /// longest path the system opens: past that a directory does not list, which is an error.
    fn directories_add(&mut self, entries: Vec<DirectoryEntry>, shown: &Path) -> Result<(), (PathBuf, io::Error)> {
        let mut waiting: Vec<WaitingDirectory> = Vec::new();
        self.entries_add(entries, shown, &mut waiting);
        while let Some(WaitingDirectory { mut path, shown }) = waiting.pop() {
            let entries = match self.files.entries(&path) {
                Ok(entries) => entries,
                // One removed since its own directory was listed is no part of the walk.
                Err(error) if is_absent(&error) || self.is_lenient => continue,
                Err(error) => return Err((shown, error)),
            };
            if self.projects.is_some_and(|projects| projects.is_listed_project(&mut path, &entries)) {
                self.others.push(path);
                continue;
            }
            self.entries_add(entries, &shown, &mut waiting);
        }
        Ok(())
    }

    /// Adds the files among the entries of one directory, and the directories to `waiting`, the first of them last.
    fn entries_add(&mut self, entries: Vec<DirectoryEntry>, shown: &Path, waiting: &mut Vec<WaitingDirectory>) {
        let already_waiting = waiting.len();
        for DirectoryEntry { path, kind } in entries {
            let Some(name) = path.file_name().filter(|name| self.enters(name)) else { continue };
            match kind {
                EntryKind::File if matches!(file_kind(&path), FileKind::Other) => {}
                EntryKind::File => {
                    let shown = shown.join(name);
                    self.file_add(path, shown);
                }
                EntryKind::Directory => {
                    let shown = shown.join(name);
                    waiting.push(WaitingDirectory { path, shown });
                }
                // A pipe is no file of the walk, since its read may never end.
                EntryKind::Symlink | EntryKind::Special => {}
            }
        }
        waiting[already_waiting..].reverse();
    }

    fn enters(&self, name: &OsStr) -> bool {
        match self.is_everywhere {
            true => name != GIT_DIRECTORY,
            false => walk_enters(name),
        }
    }
}

/// A directory that a walk has met and not listed yet, by its path and as messages show it.
struct WaitingDirectory {
    path: PathBuf,
    shown: PathBuf,
}

const _: () = assert!(size_of::<WaitingDirectory>() == 48);

/// The files of one directory that an import may name a scope by, in path order.
pub struct ScopeFiles {
    pub files: Vec<PathBuf>,
    pub range: ScopeRange,
}

/// Where the scope files of a directory lie, so not in the `others`, the projects below it, to tell a file that comes
/// later without a second walk.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ScopeRange {
    pub directory: PathBuf,
    others: Vec<PathBuf>,
}

impl ScopeRange {
    /// Whether the file at `path` is one of them once it is there, symbolic links aside.
    pub fn holds(&self, path: &Path) -> bool {
        let Ok(below) = path.strip_prefix(&self.directory) else { return false };
        if self.others.iter().any(|other| path.starts_with(other)) {
            return false;
        }
        let is_source = matches!(file_kind(path), FileKind::Source) && below.iter().all(walk_enters);
        is_source || (path.parent() == Some(&self.directory) && loader::binding_name(path).is_some())
    }
}

/// The source files in `directory` and below it, and, as in the toolchain's `bindings/`, the interface files in it. A
/// directory that does not list has none.
pub fn scope_files(projects: Projects<'_>, directory: &Path) -> ScopeFiles {
    let mut walk = SourceWalk { is_lenient: true, ..SourceWalk::of_project(projects) };
    // The one error left is the directory's own.
    let is_listed = walk.path_add(directory, Path::new("")).is_ok();
    let interfaces = if is_listed { projects.files.read_dir(directory).unwrap_or_default() } else { Vec::new() };
    let mut found: Vec<PathBuf> = walk.sources.into_keys().collect();
    found.extend(interfaces.into_iter().filter(|path| loader::binding_name(path).is_some()));
    found.sort();
    ScopeFiles { files: found, range: ScopeRange { directory: directory.to_path_buf(), others: walk.others } }
}
