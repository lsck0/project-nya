//! Loading, COMPILER_SPEC, Packages and the loader: a fixpoint over the database. It sets the root file as an input,
//! reads each new file's `file_summary` for its imports, adds each file they name, and repeats until no import is new,
//! so each file parses once, in `file_parse`, and the loader parses nothing itself. A round reads its new files
//! through `FileSystem` and summarizes them through `jobs::map`, one job per file over its own database clone, results
//! in path order whatever thread ran them, in batches of one file per thread with the trees past `file_parse`'s LRU
//! dropped after each, so a load holds at most twice the threads' trees. `Library::listed` lists the folders of the
//! toolchain's `lib/` once before a load, and an import resolves under one of them, the project root or, by one name
//! alone, `lib/bindings/`, R-021, to a file or, where none stands there, to a directory, whose `index.nl` or whose
//! files and directories the load then adds; git paths arrive at P5.
//! Once no import is new, `embeds_read` reads the files that `file.embed` names, R-105, each once, and refuses those
//! the calling file's repository does not own.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use harness::crash::{NotSupported, PanicRecord, panic_resume};
use harness::invariant::MEMORY_LAWS;
use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::sim::{FileSystem, Platform};

use crate::database::{CheckRun, Database, EmbedContent, EmbedKey, FileHead, ShaderCompiler, SourceFile, SourceText};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::laws::FrontendState;

/// The variable that names the toolchain's `lib/` for tests, over both other places.
pub const LIBRARY_VARIABLE: &str = "NYA_LIB";
/// The toolchain's folder of all its nya code, R-021.
pub const LIBRARY_DIRECTORY: &str = "lib";
/// The standard library's folder in `lib/`, which holds the prelude, R-258.
pub const STD_DIRECTORY: &str = "std";
pub const VENDOR_DIRECTORY: &str = "vendor";
pub const SOURCE_EXTENSION: &str = "nl";
/// The folder in `lib/` of the shipped C libraries' bindings, R-403, each a scope by its own name, and their extension.
pub const BINDINGS_DIRECTORY: &str = "bindings";
pub const INTERFACE_EXTENSION: &str = "ni";
/// The file that is its directory's scope where the directory has one, R-021.
pub const INDEX_FILE: &str = "index.nl";

/// The toolchain's `lib/`, which holds all its nya code, and the names of the scopes in it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Library {
    pub root: PathBuf,
    /// The folders of `lib/` that are scopes, each by its name, R-021. `bindings/` is none: its files have names of
    /// their own.
    pub scopes: Vec<String>,
    /// What of `lib/` did not list, R-380; a folder that is not there lists as empty.
    pub unread: Option<UnreadFolder>,
}

/// A folder that did not list, with its OS error.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct UnreadFolder {
    pub path: PathBuf,
    pub error: String,
}

impl Library {
    /// `lib/` at `root` with the scopes it holds, by its listing alone: no file of it is read.
    pub fn listed(files: &dyn FileSystem, root: PathBuf) -> Self {
        let (scopes, unread) = match library_scopes(files, &root) {
            Ok(scopes) => (scopes, None),
            Err(unread) => (Vec::new(), Some(unread)),
        };
        Self { root, scopes, unread }
    }

    /// `lib/` at `root` with these scopes, for a program that is not read from a disk.
    pub fn of_scopes(root: impl Into<PathBuf>, scopes: &[&str]) -> Self {
        Self { root: root.into(), scopes: scopes.iter().map(|&name| name.to_owned()).collect(), unread: None }
    }

    /// Whether an import whose first segment is `name` names a file of `lib/`. `std` always does, so that a toolchain
    /// without it is told what is missing.
    fn holds(&self, name: &str) -> bool {
        name == STD_DIRECTORY || self.scopes.iter().any(|scope| scope == name)
    }

    pub fn std(&self) -> PathBuf {
        self.root.join(STD_DIRECTORY)
    }

    /// A file of `std/` by its path there, in one allocation, since the queries of every body ask for some.
    pub fn std_file(&self, name: &str) -> PathBuf {
        let mut path = PathBuf::with_capacity(self.root.as_os_str().len() + STD_DIRECTORY.len() + name.len() + 2);
        path.push(&self.root);
        path.push(STD_DIRECTORY);
        path.push(name);
        path
    }

    pub fn bindings(&self) -> PathBuf {
        self.root.join(BINDINGS_DIRECTORY)
    }

    /// Whether a file is one of `std/`, which has rules of its own: the prelude, the intrinsics and the outlines.
    pub fn is_std(&self, path: &Path) -> bool {
        // The bytes answer for a file of `std/`, without a walk over the components of both paths.
        let below = path.as_os_str().as_encoded_bytes().strip_prefix(self.root.as_os_str().as_encoded_bytes());
        below.is_some_and(|below| below.starts_with(b"/std/"))
            || path.strip_prefix(&self.root).is_ok_and(|below| below.starts_with(STD_DIRECTORY))
    }

    /// Whether a file is the binding of a shipped C library, R-403.
    pub fn is_binding(&self, path: &Path) -> bool {
        binding_name(path).is_some() && path.parent().is_some_and(|directory| directory == self.bindings())
    }

    /// The scope of `lib/` that `path` lies in and the path from there; `None` for one outside and for a binding.
    pub fn scope_path<'path>(&self, path: &'path Path) -> Option<LibraryPath<'path>> {
        let mut below = path.strip_prefix(&self.root).ok()?.components();
        let scope = below.next()?.as_os_str().to_str().filter(|name| self.holds(name))?;
        Some(LibraryPath { scope, relative: below.as_path() })
    }
}

/// The names of the folders at `root` that an import can name, sorted.
fn library_scopes(files: &dyn FileSystem, root: &Path) -> Result<Vec<String>, UnreadFolder> {
    let mut scopes = Vec::new();
    for entry in library_folder_list(files, root)?.unwrap_or_default() {
        let Some(name) = entry.file_name().and_then(|name| name.to_str()) else { continue };
        if name.contains('.') || name == BINDINGS_DIRECTORY {
            continue;
        }
        if library_folder_list(files, &entry)?.is_some() {
            scopes.push(name.to_owned());
        }
    }
    scopes.sort();
    Ok(scopes)
}

/// What the folder at `path` holds; `None` where no folder is.
fn library_folder_list(files: &dyn FileSystem, path: &Path) -> Result<Option<Vec<PathBuf>>, UnreadFolder> {
    match files.read_dir(path) {
        Ok(held) => Ok(Some(held)),
        Err(error) if is_absent(&error) => Ok(None),
        Err(error) => Err(UnreadFolder { path: path.to_path_buf(), error: error.to_string() }),
    }
}

/// A path in a scope of the toolchain's `lib/`.
pub struct LibraryPath<'path> {
    pub scope: &'path str,
    pub relative: &'path Path,
}

/// Where imports resolve: the toolchain's `lib/` and the project root, which holds `vendor/` and `out/`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Layout {
    pub library: Library,
    pub project: PathBuf,
}

/// `path` joined onto `current` without `.` and `..`, so two spellings of one file are one path. A `..` takes back the
/// name before it, but after a symbolic link it is the parent of the directory the link leads to, the file the operating
/// system opens; any other link stays as written, so an error names the path the user knows.
fn path_normalize(files: &dyn FileSystem, current: &Path, path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for component in current.join(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if files.is_symlink(&normal)
                    && let Ok(target) = files.canonicalize(&normal)
                {
                    normal = target;
                }
                normal.pop();
            }
            _ => normal.push(component),
        }
    }
    normal
}

/// The toolchain's `lib/`: `NYA_LIB` when set, else `<directory of the nya executable>/../lib` when `std/` stands in
/// it, since a system has a `lib/` of its own there, else the `lib/` of the checkout the executable was built from,
/// `checkout`. It is normalized onto the current directory as `project_root` is, so a file of it given as the root is
/// the one file an import of it names.
pub fn library_directory(platform: &Platform, checkout: &Path) -> PathBuf {
    toolchain_directory(platform, LIBRARY_VARIABLE, LIBRARY_DIRECTORY, Some(STD_DIRECTORY), checkout)
}

/// The toolchain's directory `name`: what `variable` names, else the one beside the executable's directory, where it
/// exists and holds `held`, else `checkout`.
pub fn toolchain_directory(
    platform: &Platform,
    variable: &str,
    name: &str,
    held: Option<&str>,
    checkout: &Path,
) -> PathBuf {
    let environment = &platform.environment;
    let beside = || {
        let beside = environment.executable_path().ok()?.parent()?.parent()?.join(name);
        let shown_by = held.map_or_else(|| beside.clone(), |held| beside.join(held));
        platform.files.exists(&shown_by).then_some(beside)
    };
    let named = environment.variable(variable).filter(|path| !path.is_empty()).map(PathBuf::from);
    let directory = named.or_else(beside).unwrap_or_else(|| checkout.to_path_buf());
    let current = environment.current_directory().unwrap_or_default();
    path_normalize(platform.files.as_ref(), &current, &directory)
}

/// A single file's project root, its directory normalized onto `current`, so it is absolute whenever `current` is, and
/// the file's path from that root, the one form an import naming the file resolves to, so a cycle back to it loads it
/// once.
pub fn project_root(files: &dyn FileSystem, file: &Path, current: &Path) -> (PathBuf, PathBuf) {
    let root = path_normalize(files, current, file);
    (root.parent().unwrap_or(&root).to_path_buf(), root)
}

/// Why an import names no file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ImportProblem {
    /// A path with an empty, `.` or `..` segment, a zero byte or of one dotted name, which names nothing from the
    /// project root.
    NotAPath,
    /// The file the path names does not exist.
    Missing(PathBuf),
    /// One name both the toolchain, by a shipped binding or a scope of its `lib/`, and a file or directory of the
    /// project have, R-021: the toolchain's and the other.
    Twice(PathBuf, PathBuf),
    /// The directory the path names, or one in it, does not list, with its OS error, R-380.
    Unreadable(PathBuf, String),
}

/// The places an import's path may name: a file, the directory whose scope it is when no file stands there, and, for
/// one name alone, the binding of a shipped C library. A path into a scope of the toolchain's `lib/` but `std` holds
/// where the project may have a scope of that name, which is an error.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ImportPath {
    pub file: PathBuf,
    pub directory: PathBuf,
    pub binding: Option<PathBuf>,
    pub shipped: Option<ShippedPlaces>,
}

/// A scope of the toolchain's `lib/` and the place at the project's root under its name.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ShippedPlaces {
    pub shipped: PathBuf,
    pub own: PathBuf,
}

/// What an import's path names, from its literal's text alone: in the toolchain's `lib/` where the first segment is a
/// scope there, else from the project root, a file by its last segment with `.nl`; `std` alone, or another scope of
/// `lib/`, is that directory by its `index.nl`. Whether either exists is its read's to say, so a read that fails for
/// another reason carries its OS error, R-380. A git path, whose first segment holds a dot, R-286, is P5's. One name
/// alone may be a shipped binding's, R-403.
pub fn import_resolve(layout: &Layout, text: &str) -> Result<ImportPath, ImportProblem> {
    let segments: Vec<&str> = text.split('/').collect();
    if segments.iter().any(|segment| matches!(*segment, "" | "." | "..") || segment.contains('\0')) {
        return Err(ImportProblem::NotAPath);
    }
    let library = &layout.library;
    let (root, rest) = match segments[0] {
        first if library.holds(first) => (library.root.join(first), &segments[1..]),
        // A package's path holds its host and its repository, so one dotted name is none: a file with its extension.
        first if first.contains('.') && segments.len() == 1 => return Err(ImportProblem::NotAPath),
        first if first.contains('.') => harness::not_supported("P5"),
        _ => (layout.project.clone(), &segments[..]),
    };
    // Which scopes `lib/` has is not known, so what the name means is not.
    if let Some(unread) = library.unread.as_ref().filter(|_| segments[0] != STD_DIRECTORY) {
        return Err(ImportProblem::Unreadable(unread.path.clone(), unread.error.clone()));
    }
    let directory = rest.iter().fold(root, |path, segment| path.join(segment));
    let file = match rest.split_last() {
        Some((last, _)) => directory.with_file_name(format!("{last}.{SOURCE_EXTENSION}")),
        None => directory.join(INDEX_FILE),
    };
    let binding = match segments[..] {
        [name] if !library.holds(name) => Some(library.bindings().join(format!("{name}.{INTERFACE_EXTENSION}"))),
        _ => None,
    };
    // `std` is left out: nearly every file imports from it, and each look at the project's root costs system calls. So
    // a project's own `std` is not refused as R-021 wants, docs/TODO.md.
    let is_shipped = segments[0] != STD_DIRECTORY && library.holds(segments[0]);
    let shipped = is_shipped
        .then(|| ShippedPlaces { shipped: library.root.join(segments[0]), own: layout.project.join(segments[0]) });
    Ok(ImportPath { file, directory, binding, shipped })
}

/// What the project's root has at `directory`, a path without an extension: the file of that name, else the directory
/// where it holds a file.
fn project_scope_find(files: &dyn FileSystem, file: &Path, directory: &Path) -> Option<PathBuf> {
    if files.exists(file) {
        return Some(file.to_path_buf());
    }
    let holds_files = directory_list(files, directory).is_ok_and(|held| !held.files.is_empty());
    holds_files.then(|| directory.to_path_buf())
}

/// Refuses a path into a scope of the toolchain's `lib/` where the project's root has one of that name, R-021. In a
/// project whose root is `lib/` itself both are one directory and so one scope.
fn shipped_check(files: &dyn FileSystem, path: &ImportPath) -> Result<(), ImportProblem> {
    let Some(ShippedPlaces { shipped, own }) = &path.shipped else { return Ok(()) };
    let is_one = |own: &Path| files.canonicalize(own).is_ok_and(|own| files.canonicalize(shipped).ok() == Some(own));
    if shipped == own || is_one(own) {
        return Ok(());
    }
    match project_scope_find(files, &own.with_extension(SOURCE_EXTENSION), own) {
        Some(other) => Err(ImportProblem::Twice(shipped.clone(), other)),
        None => Ok(()),
    }
}

/// The binding an import names, `None` where it names something else. A name the project's root has too is refused,
/// R-021: a file, or a directory holding one.
fn binding_find(files: &dyn FileSystem, path: &ImportPath) -> Result<Option<PathBuf>, ImportProblem> {
    let Some(binding) = path.binding.as_ref().filter(|binding| files.exists(binding)) else { return Ok(None) };
    match project_scope_find(files, &path.file, &path.directory) {
        Some(other) => Err(ImportProblem::Twice(binding.clone(), other)),
        None => Ok(Some(binding.clone())),
    }
}

/// What a directory's scope is made of, R-021: the directory and those in it, each with the files and directories its
/// scope holds, and their files to load.
#[derive(Default)]
struct DirectoryFiles {
    directories: Vec<(PathBuf, Vec<PathBuf>)>,
    files: Vec<PathBuf>,
}

/// Whether a path's last name starts with a dot, so no directory's scope holds it.
fn is_hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

/// Whether a read or a listing found nothing at its path, a path through a file among them, rather than what it could
/// not read.
fn is_absent(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Lists a directory's scope, `index.nl` alone where it has one, else its files and, in turn, each directory in it; an
/// entry whose name starts with a dot and a symbolic link are no part of it. The error is the first directory's that
/// did not list.
fn directory_list(files: &dyn FileSystem, directory: &Path) -> Result<DirectoryFiles, (PathBuf, io::Error)> {
    let entries = files.read_dir(directory).map_err(|error| (directory.to_path_buf(), error))?;
    let mut found = DirectoryFiles::default();
    let mut open = vec![(directory.to_path_buf(), entries)];
    while let Some((path, entries)) = open.pop() {
        let index = path.join(INDEX_FILE);
        if entries.contains(&index) && !files.is_symlink(&index) {
            found.directories.push((path, vec![index.clone()]));
            found.files.push(index);
            continue;
        }
        let mut held_here = Vec::new();
        for entry in entries {
            if is_hidden(&entry) || files.is_symlink(&entry) {
                continue;
            }
            match files.read_dir(&entry) {
                Ok(held) => {
                    held_here.push(entry.clone());
                    open.push((entry, held));
                }
                Err(error) if !is_absent(&error) => return Err((entry, error)),
                Err(_) if entry.extension().is_some_and(|extension| extension == SOURCE_EXTENSION) => {
                    held_here.push(entry.clone());
                    found.files.push(entry);
                }
                Err(_) => {}
            }
        }
        held_here.sort();
        found.directories.push((path, held_here));
    }
    Ok(found)
}

/// The files an import's path names, as a load reads them: the file where one stands, a shipped library's binding, else
/// those of the directory's scope, R-021, none where nothing is there.
pub fn import_files(files: &dyn FileSystem, path: ImportPath) -> Vec<PathBuf> {
    if files.exists(&path.file) {
        return vec![path.file];
    }
    if let Ok(Some(binding)) = binding_find(files, &path) {
        return vec![binding];
    }
    directory_list(files, &path.directory).map(|listed| listed.files).unwrap_or_default()
}

/// The name of the scope a file of the toolchain's `bindings/` is, R-403; `None` for one of a single platform,
/// `sdl.x86_64-windows.ni`, which is part of the scope `sdl`, and for any other file.
fn binding_name(path: &Path) -> Option<&str> {
    let is_interface = path.extension()? == INTERFACE_EXTENSION;
    path.file_stem()?.to_str().filter(|name| is_interface && !name.contains('.'))
}

/// The files and directories that the toolchain's `lib/` and the project's root have under one name: an import of
/// either is an error, R-021.
pub fn scopes_clashing(files: &dyn FileSystem, layout: &Layout) -> Vec<PathBuf> {
    let bindings = files.read_dir(&layout.library.bindings()).unwrap_or_default();
    let mut names: Vec<&str> = bindings.iter().filter_map(|path| binding_name(path)).collect();
    names.extend(layout.library.scopes.iter().map(String::as_str));
    let mut clashing = Vec::new();
    for name in names {
        let Ok(path) = import_resolve(layout, name) else { continue };
        let checked = shipped_check(files, &path).and_then(|()| binding_find(files, &path));
        if let Err(ImportProblem::Twice(shipped, own)) = checked {
            clashing.extend([shipped, own]);
        }
    }
    clashing
}

/// The path an import names the file at `path` by, `import_resolve`'s inverse; `None` for a file no import reaches: one
/// outside the project and `lib/`, one of the project's own under the name of a scope there, which that takes, or
/// one below a directory whose name is no segment. An `index.nl` goes by its directory's
/// path, which names nothing else, since a file beside the directory under its name is R-021's error; a shipped
/// library's binding goes by its name alone; the project
/// root's own directory has no path, so its `index.nl` goes by its own.
pub fn import_text(layout: &Layout, path: &Path) -> Option<String> {
    let library = &layout.library;
    if path.parent()? == library.bindings() {
        return binding_name(path).map(str::to_owned);
    }
    if path.extension()? != SOURCE_EXTENSION {
        return None;
    }
    let is_directory_scope = path.file_name()? == INDEX_FILE && path.parent()? != layout.project;
    // `lib/` holds folders alone.
    if !is_directory_scope && path.parent()? == library.root && library.root != layout.project {
        return None;
    }
    let path = if is_directory_scope { path.parent()?.to_path_buf() } else { path.with_extension("") };
    let shipped = library.scope_path(&path);
    let relative = match &shipped {
        Some(shipped) => shipped.relative,
        None => path.strip_prefix(&layout.project).ok()?,
    };
    let mut segments: Vec<&str> = shipped.iter().map(|shipped| shipped.scope).collect();
    for segment in relative {
        segments.push(segment.to_str().filter(|segment| !segment.contains('.'))?);
    }
    let is_no_projects = |segment: &&str| *segment == VENDOR_DIRECTORY || library.holds(segment);
    if shipped.is_none() && segments.first().is_some_and(is_no_projects) {
        return None;
    }
    Some(segments.join("/"))
}

/// The one diagnostic of an import that names no file, at its path literal, R-143.
fn import_diagnostic(problem: &ImportProblem, text: &str, [start, end]: [u32; 2]) -> Diagnostic {
    let span = Span::new(FileId(0), start, end);
    match problem {
        ImportProblem::NotAPath => {
            Diagnostic::error(Code::ImportUnresolved, format!("`{text}` is no path from the project root or `std/`"))
                .with_primary(span, "imported here")
                .with_note("a path's segments are names, none empty, `.` or `..`, none holds a zero byte, and a file's has no extension")
        }
        ImportProblem::Unreadable(path, error) => {
            Diagnostic::error(Code::ImportUnresolved, format!("`{text}` names a directory that does not read"))
                .with_primary(span, "imported here")
                .with_note(format!("`{}`: {error}", path.display()))
        }
        ImportProblem::Twice(binding, other) => {
            let is_scope = binding.extension().is_none();
            let shipped = if is_scope { "the scope" } else { "the C library's binding" };
            Diagnostic::error(Code::NameTaken, format!("`{text}` names two scopes"))
                .with_primary(span, "imported here")
                .with_note(format!("{shipped} `nya` ships, `{}`", binding.display()))
                .with_note(format!("the project's own `{}`, which takes another name", other.display()))
        }
        ImportProblem::Missing(path) => Diagnostic::error(
            Code::ImportUnresolved,
            format!("`{text}` names no file and no directory: `{}` does not exist", path.display()),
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

/// An import whose path names no file, and its error in the importing file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RefusedImport {
    pub file: SourceFile,
    /// The path as written: every import of it is refused, and one of them reports it, `Loaded::imports_reported`.
    pub text: String,
    pub diagnostic: Diagnostic,
}

const _: () = assert!(size_of::<RefusedImport>() == 160);

/// The loaded program: the database, its files in load order, by round and then by path, and every import that names
/// no file, in the order of the files and of their imports. `refresh` follows the imports from `roots` again.
pub struct Loaded {
    pub database: Database,
    pub files: Vec<LoadedFile>,
    pub imports_refused: Vec<RefusedImport>,
    pub roots: Vec<PathBuf>,
}

impl Loaded {
    /// The program of `roots` before its first `refresh`: it holds nothing. `threads` is `Database::new`'s.
    pub fn new(layout: Layout, threads: usize, roots: &[PathBuf], shader_compiler: ShaderCompiler) -> Self {
        let mut database = Database::new(layout, threads, shader_compiler);
        database.roots_set(roots.to_vec());
        Self { database, files: Vec::new(), imports_refused: Vec::new(), roots: roots.to_vec() }
    }

    /// The refused imports that are errors of the program, one for each path: the first in a file that is read whole,
    /// else the first that stands in a declaration of `std/` the program reads. So no import that nothing reads
    /// takes the error from one that is read, whichever the load met first.
    pub fn imports_reported(&self) -> Vec<&RefusedImport> {
        let mut reported = self.imports_reported_whole();
        let mut known: BTreeSet<&str> = reported.iter().map(|import| import.text.as_str()).collect();
        for import in self.imports_refused.iter().filter(|import| self.database.is_outlined(import.file)) {
            if known.contains(import.text.as_str()) {
                continue;
            }
            let start = import.diagnostic.primary().map_or(0, |label| label.span.start);
            if self.database.is_read_at(import.file, start) {
                known.insert(&import.text);
                reported.push(import);
            }
        }
        reported
    }

    /// Those of `imports_reported` in files that are read whole, which ask nothing of what the program reads of `std/`.
    fn imports_reported_whole(&self) -> Vec<&RefusedImport> {
        let mut known: BTreeSet<&str> = BTreeSet::new();
        let whole = self.imports_refused.iter().filter(|import| !self.database.is_outlined(import.file));
        whole.filter(|import| known.insert(&import.text)).collect()
    }

    /// The errors of `imports_reported` that stand in a file.
    pub fn imports_unresolved(&self, file: SourceFile) -> Vec<Diagnostic> {
        let reported = match self.database.is_outlined(file) {
            true => self.imports_reported(),
            false => self.imports_reported_whole(),
        };
        let of_file = reported.into_iter().filter(|import| import.file == file);
        of_file.map(|import| import.diagnostic.clone()).collect()
    }

    /// A file's diagnostics, its own and its imports', in position order.
    pub fn diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let mut diagnostics: Vec<Diagnostic> = self.database.file_diagnostics(file).as_ref().clone();
        diagnostics.extend(self.imports_unresolved(file));
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        diagnostics
    }

    /// A file's diagnostics of the load and the checker's, in position order, beside the first form of a later phase it
    /// holds.
    pub fn file_check(&self, file: SourceFile) -> (Vec<Diagnostic>, Option<NotSupported>) {
        let mut diagnostics = self.diagnostics(file);
        let (checked, form) = self.database.file_check(file);
        diagnostics.extend(checked);
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        (diagnostics, form)
    }

    /// `file_check` in steps, `Database::file_check_by`.
    pub fn file_check_by<Stop>(&self, file: SourceFile, run: CheckRun<'_, Stop>) -> Result<Vec<Diagnostic>, Stop> {
        let own = run(0, &mut |_| self.diagnostics(file).into_iter().collect())?;
        let Some(mut diagnostics) = own.map(|found| found.diagnostics) else { return Ok(Vec::new()) };
        diagnostics.extend(self.database.file_check_by(file, run)?);
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        Ok(diagnostics)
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
                let Ok(path) = import_resolve(layout, summary.import_path(import)) else { continue };
                // The file or the binding, or every file of the directory whose scope the import is.
                let binding = || database.file(path.binding.as_ref()?);
                let imported = match database.file(&path.file).or_else(binding) {
                    Some(file) => vec![file],
                    None => {
                        let within = |file: &SourceFile| database.path(*file).starts_with(&path.directory);
                        database.files().iter().copied().filter(within).collect()
                    }
                };
                pending.extend(imported.into_iter().filter(|&file| rooted.insert(database.path(file))));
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
                // A file, or the directory where none stands there.
                let place = |path: ImportPath| {
                    let file = files.canonicalize(&path.file).map(|whole| (whole, path.file));
                    file.or_else(|_| files.canonicalize(&path.directory).map(|whole| (whole, path.directory))).ok()
                };
                if let (Some((taken_whole, taken)), Some((other_whole, other))) = (place(taken), place(other))
                    && taken_whole != other_whole
                {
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

    /// Follows the imports from the roots and the prelude to their fixpoint, COMPILER_SPEC, Packages and the loader, as
    /// the first load does and again once a file was added, removed or renamed: directories are listed anew, a file the
    /// database holds keeps the text it has there, and one no import leads to any more leaves the program. A prelude
    /// that does not exist loads nothing, nor one that vanishes before its read, unless a file imports it, which reads
    /// it again as any import, or it is a root, whose failed read is its own; a name it would declare is the checker's
    /// to miss. An import whose file's read finds nothing names the directory that stands there, whose files the next
    /// round reads, and without one each import of it is refused, `N0007`; any other failed read is the file's own
    /// diagnostic, carrying its OS error, R-380. A job that crashed ends the load once its round's other jobs finished,
    /// through the crash funnel, which keeps the job's own panic.
    pub fn refresh(&mut self, platform: &Platform, executor: &dyn Executor) {
        let _owner = owner_enter(Owner::Load);
        let _span = harness::probe!("load");
        let database = &mut self.database;
        let prelude = database.layout().library.std_file(crate::check::PRELUDE_FILE);
        let mut files: Vec<LoadedFile> = Vec::new();
        let mut directories: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        // Why each path that names no file does not, by the path as written.
        let mut problems: BTreeMap<String, ImportProblem> = BTreeMap::new();
        let mut known: BTreeSet<PathBuf> = self.roots.iter().cloned().collect();
        let mut pending: BTreeMap<PathBuf, Option<Importer>> =
            self.roots.iter().map(|root| (root.clone(), None)).collect();
        if platform.files.exists(&prelude) && known.insert(prelude.clone()) {
            pending.insert(prelude.clone(), None);
        }
        // `std` and `std/index` name one file and, where none stands there, two directories: the later of two such
        // imports waits for the read of the file.
        let mut waiting: Vec<WaitingImport> = Vec::new();
        let mut absent: BTreeSet<PathBuf> = BTreeSet::new();
        let mut calling_files: Vec<EmbeddingFile> = Vec::new();
        let mut round: u32 = 0;
        while !pending.is_empty() || !waiting.is_empty() {
            let _round = harness::probe!("load.round", u64::from(round));
            harness::log!(Level::Debug, "load.round", u64::from(round), pending.len() as u64);
            // A file held with its text is asked for no more than whether a file still stands at its path.
            let is_held = |path: &Path| {
                let held = database.file(path);
                held.is_some_and(|file| matches!(database.text(file), SourceText::Read(_)))
                    && platform.files.exists(path)
                    && platform.files.read_dir(path).is_err()
            };
            let (held, unread): (BTreeMap<_, _>, BTreeMap<_, _>) =
                pending.into_iter().partition(|(path, _)| is_held(path));
            let reads = sources_read(platform, executor, unread.keys().cloned().collect());
            let mut paths = Vec::with_capacity(reads.len());
            let mut texts = Vec::with_capacity(reads.len());
            let mut next: BTreeMap<PathBuf, Option<Importer>> = BTreeMap::new();
            for ((path, importer), read) in unread.into_iter().zip(reads) {
                match (read, importer) {
                    (Err(error), None)
                        if path == prelude
                            && !self.roots.contains(&path)
                            && error.kind() == io::ErrorKind::NotFound =>
                    {
                        harness::log!(Level::Debug, "load.prelude_missing", text = &path.to_string_lossy());
                        known.remove(&path);
                    }
                    (Err(error), Some(importer)) if is_absent(&error) => {
                        absent.insert(path.clone());
                        waiting.push(WaitingImport { importer, file: path });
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
            // An import whose file is absent names the directory that stands there.
            for WaitingImport { importer, file } in waiting.drain(..) {
                let Importer { text, directory } = importer;
                if !absent.contains(&file) {
                    continue;
                }
                match directory_list(platform.files.as_ref(), &directory) {
                    Ok(listed) => {
                        directories.extend(listed.directories);
                        let added = listed.files.into_iter().filter(|path| known.insert(path.clone()));
                        next.extend(added.map(|path| (path, None)));
                    }
                    Err((_, error)) if is_absent(&error) => {
                        problems.insert(text, ImportProblem::Missing(file));
                    }
                    Err((unread, error)) => {
                        problems.insert(text, ImportProblem::Unreadable(unread, error.to_string()));
                    }
                }
            }
            database.apply_edit(&paths, texts);
            let read: Vec<SourceFile> = paths.iter().filter_map(|path| database.file(path)).collect();
            let heads = files_read(&LoadRun { platform, executor }, database, &read);
            let held = held.keys().filter_map(|path| database.file(path));
            let mut reached: Vec<(SourceFile, FileHead)> =
                held.map(|file| (file, database.file_head(file))).chain(read.into_iter().zip(heads)).collect();
            reached.sort_by(|left, right| database.path(left.0).cmp(database.path(right.0)));
            for (file, head) in reached {
                files.push(LoadedFile { file, round });
                if !head.embeds.is_empty() {
                    calling_files.push(EmbeddingFile { file, paths: head.embeds });
                }
                for (text, _) in &head.imports {
                    let resolved = import_resolve(database.layout(), text).and_then(|path| {
                        shipped_check(platform.files.as_ref(), &path)?;
                        Ok((binding_find(platform.files.as_ref(), &path)?, path))
                    });
                    match resolved {
                        Ok((Some(binding), _)) => {
                            if known.insert(binding.clone()) {
                                next.insert(binding, None);
                            }
                        }
                        Ok((None, path)) => {
                            let is_index = path.file.file_name().is_some_and(|name| name == INDEX_FILE);
                            let names_new_directory = is_index && known.insert(path.directory.clone());
                            let is_new_file = known.insert(path.file.clone());
                            if !is_new_file && !names_new_directory {
                                continue;
                            }
                            let importer = Importer { text: text.clone(), directory: path.directory };
                            if is_new_file {
                                next.insert(path.file, Some(importer));
                            } else {
                                waiting.push(WaitingImport { importer, file: path.file });
                            }
                        }
                        Err(problem) => {
                            problems.insert(text.clone(), problem);
                        }
                    }
                }
            }
            pending = next;
            round += 1;
        }
        database.program_set(files.iter().map(|loaded| loaded.file).collect(), directories);
        embeds_read(platform, executor, database, &calling_files);
        let peak = database.trees_peak();
        harness::counter!("load.rounds", u64::from(round));
        harness::counter!("load.cache_hits", database.cache_hits());
        harness::counter!("load.trees_peak", peak.trees);
        harness::counter!("load.tree_bytes_peak", peak.bytes);
        self.imports_refused = imports_refused(database, &files, &problems);
        self.files = files;
    }
}

/// Every import of a path that `problems` holds.
fn imports_refused(
    database: &Database,
    files: &[LoadedFile],
    problems: &BTreeMap<String, ImportProblem>,
) -> Vec<RefusedImport> {
    let mut refused = Vec::new();
    // Nearly every load refuses none, and looks at no file again.
    if problems.is_empty() {
        return refused;
    }
    for loaded in files {
        for (text, span) in database.file_head(loaded.file).imports {
            let Some(problem) = problems.get(&text) else { continue };
            let diagnostic = import_diagnostic(problem, &text, span);
            refused.push(RefusedImport { file: loaded.file, text, diagnostic });
        }
    }
    refused
}

/// The first import that named a pending file: its path as written, and the directory it names when no such file
/// exists.
struct Importer {
    text: String,
    directory: PathBuf,
}

const _: () = assert!(size_of::<Importer>() == 48);

/// An import that waits for the read of the file it names, which another import asked for.
struct WaitingImport {
    importer: Importer,
    file: PathBuf,
}

const _: () = assert!(size_of::<WaitingImport>() == 72);

/// The directories no walk enters, R-228's layout: what `nya` generates and the dependencies' own checkouts.
const DIRECTORIES_SKIPPED: &[&str] = &["out", VENDOR_DIRECTORY];
/// The file kinds of LANGUAGE_SPEC, The nya command, that a later phase brings, R-086, R-410 and R-408.
const EXTENSIONS_LATER: &[(&str, &str)] = &[("ni", "P5"), ("nc", "P8"), ("ns", "P8")];

/// The files of a walk, in path order, each once, by its canonical path, with the path that reached it first, which
/// messages show and whose stem and extension count.
pub type Sources = BTreeMap<PathBuf, PathBuf>;

/// What a file is by its path's extension.
pub enum FileKind {
    Source,
    /// Of nya's, but not before its phase.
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

/// Adds the source file at the canonical `path`, or each one under it in path order, and to `later` each file of a kind
/// a later phase brings; `false` for a file of no kind of nya's. A walk enters no `out/`, no `vendor/`, no hidden entry
/// and no symbolic link, though a path given names any of them.
pub fn sources_walk(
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
        if !walk_enters(name) || files.is_symlink(&entry) {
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

/// Whether a walk enters an entry of this name.
fn walk_enters(name: &OsStr) -> bool {
    let text = name.to_string_lossy();
    !text.starts_with('.') && !DIRECTORIES_SKIPPED.contains(&text.as_ref())
}

/// Whether `scope_files` of `directory` lists the file at `path` once it is there, symbolic links aside.
pub fn is_scope_file_of(directory: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(directory);
    let is_source = matches!(file_kind(path), FileKind::Source);
    let is_below = relative.is_ok_and(|relative| relative.iter().all(walk_enters));
    (is_source && is_below) || (path.parent() == Some(directory) && binding_name(path).is_some())
}

/// Every file in `directory` that an import may name a scope by, in path order: its source files and those below it,
/// and, as in the toolchain's `bindings/`, the interface files in it.
pub fn scope_files(files: &dyn FileSystem, directory: &Path) -> Result<Vec<PathBuf>, (PathBuf, io::Error)> {
    let mut found = source_files(files, directory)?;
    let entries = files.read_dir(directory).map_err(|error| (directory.to_path_buf(), error))?;
    found.extend(entries.into_iter().filter(|path| binding_name(path).is_some()));
    found.sort();
    Ok(found)
}

/// Every source file in `directory` and below it, in path order, whatever phase builds them.
fn source_files(files: &dyn FileSystem, directory: &Path) -> Result<Vec<PathBuf>, (PathBuf, io::Error)> {
    let mut sources = Sources::new();
    sources_walk(files, directory, Path::new(""), &mut sources, &mut Vec::new())?;
    Ok(sources.into_keys().collect())
}

/// Every source file of the project in `directory`, in path order: what a query of the whole program and the language
/// server's references read. A project with a `build.nl` is what its loop builds, R-008, and an interface file's
/// declarations are its own, R-086, both later phases'. The error names the path that does not list.
pub fn project_sources(files: &dyn FileSystem, directory: &Path) -> Result<Vec<PathBuf>, (PathBuf, io::Error)> {
    let mut sources = Sources::new();
    let mut later = Vec::new();
    sources_walk(files, directory, Path::new(""), &mut sources, &mut later)?;
    if let Some((_, phase)) = later.first() {
        harness::not_supported(phase);
    }
    if files.exists(&directory.join("build.nl")) {
        harness::not_supported("P5");
    }
    Ok(sources.into_keys().collect())
}

/// Loads the program of one root file, `load_roots` with that file alone.
pub fn load(
    platform: &Platform,
    executor: &dyn Executor,
    layout: Layout,
    root: &Path,
    shader_compiler: ShaderCompiler,
) -> Loaded {
    load_roots(platform, executor, layout, &[root.to_path_buf()], shader_compiler)
}

/// Loads the program of `roots`, which no import names, and the prelude, `std/core.nl`, R-258, by `Loaded::refresh`
/// from nothing.
pub fn load_roots(
    platform: &Platform,
    executor: &dyn Executor,
    layout: Layout,
    roots: &[PathBuf],
    shader_compiler: ShaderCompiler,
) -> Loaded {
    let _owner = owner_enter(Owner::Load);
    let mut loaded = Loaded::new(layout, executor.thread_count(), roots, shader_compiler);
    loaded.refresh(platform, executor);
    loaded
}

/// A file that calls `file.embed`, and the path of each call.
struct EmbeddingFile {
    file: SourceFile,
    paths: Vec<String>,
}

const _: () = assert!(size_of::<EmbeddingFile>() == 32);

/// Who owns a file that may be embedded, R-105.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Repository {
    /// A scope of the toolchain's `lib/`, by its place in `RepositoryRoots::shipped`: each embeds from itself alone.
    Shipped(usize),
    Project,
    /// A package's directory under `vendor/`, the nearest one around the file that holds a `.git`, as each submodule's
    /// does, R-286.
    Package(PathBuf),
}

/// The directories repositories are told apart by, their links followed.
struct RepositoryRoots {
    shipped: Vec<PathBuf>,
    project: PathBuf,
    vendor: PathBuf,
}

impl RepositoryRoots {
    fn new(files: &dyn FileSystem, layout: &Layout) -> Self {
        let resolved = |path: &Path| files.canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let library = &layout.library;
        let scopes = library.scopes.iter().map(String::as_str).filter(|&scope| scope != STD_DIRECTORY);
        let scopes = std::iter::once(STD_DIRECTORY).chain(scopes);
        Self {
            shipped: scopes.map(|scope| resolved(&library.root.join(scope))).collect(),
            project: resolved(&layout.project),
            vendor: resolved(&layout.project.join(VENDOR_DIRECTORY)),
        }
    }

    /// The owner of a file whose path has its links followed, `None` for one in no repository of the program.
    fn owner(&self, files: &dyn FileSystem, path: &Path) -> Option<Repository> {
        if let Some(scope) = self.shipped.iter().position(|scope| path.starts_with(scope)) {
            return Some(Repository::Shipped(scope));
        }
        if path.starts_with(&self.vendor) {
            let mut directories = path.ancestors().skip(1).take_while(|&directory| directory != self.vendor);
            let package = directories.find(|directory| files.exists(&directory.join(".git")))?;
            return Some(Repository::Package(package.to_path_buf()));
        }
        path.starts_with(&self.project).then_some(Repository::Project)
    }
}

/// Reads the files that `file.embed` names, R-105, into the database's inputs. A file several calls name is read once,
/// so the program holds one version of it.
fn embeds_read(platform: &Platform, executor: &dyn Executor, database: &mut Database, calling_files: &[EmbeddingFile]) {
    let _span = harness::probe!("load.embeds");
    if calling_files.is_empty() {
        return;
    }
    let files = platform.files.as_ref();
    let mut contents: BTreeMap<EmbedKey, EmbedContent> = BTreeMap::new();
    let mut reached: BTreeMap<PathBuf, Vec<EmbedKey>> = BTreeMap::new();
    let roots = RepositoryRoots::new(files, database.layout());
    for calling_file in calling_files {
        let calling = database.path(calling_file.file);
        let caller = files.canonicalize(calling).ok().and_then(|path| roots.owner(files, &path));
        for path in &calling_file.paths {
            let key = embed_key(calling, path);
            match files.canonicalize(&key.directory.join(path)) {
                Err(error) => {
                    contents.insert(key, EmbedContent::Failed(error.to_string()));
                }
                Ok(target) if caller.is_none() || roots.owner(files, &target) != caller => {
                    contents.insert(key, EmbedContent::Outside(target));
                }
                Ok(target) => reached.entry(target).or_default().push(key),
            }
        }
    }
    let reads = sources_read(platform, executor, reached.keys().cloned().collect());
    for (keys, read) in reached.into_values().zip(reads) {
        let content = match read {
            Ok(bytes) => EmbedContent::Bytes(bytes.into()),
            Err(error) => EmbedContent::Failed(error.to_string()),
        };
        contents.extend(keys.into_iter().map(|key| (key, content.clone())));
    }
    database.embeds_apply(contents);
}

/// What names the file at `path` as the file `calling` writes it.
pub(crate) fn embed_key(calling: &Path, path: &str) -> EmbedKey {
    EmbedKey { directory: calling.parent().unwrap_or(Path::new("")).to_path_buf(), path: path.to_owned() }
}

/// What a load reads its files with.
struct LoadRun<'run> {
    platform: &'run Platform,
    executor: &'run dyn Executor,
}

/// Each file's head, in the files' order, through `jobs::map` in batches of one file per thread, the trees past
/// `file_parse`'s LRU dropped after each batch. The files go largest first, so a batch's files are of like size and
/// its threads finish together at the barrier the eviction needs.
fn files_read(run: &LoadRun<'_>, database: &mut Database, files: &[SourceFile]) -> Vec<FileHead> {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(database.text(files[index]).bytes().len()));
    let mut heads: Vec<Option<FileHead>> = vec![None; files.len()];
    let thread_count = run.executor.thread_count().max(1);
    let mut read = Vec::with_capacity(thread_count.min(files.len()));
    // A program loaded before still holds the trees its readers asked for.
    let mut trees_before = database.trees_held().trees;
    for batch in order.chunks(thread_count) {
        let jobs: Vec<(Database, SourceFile)> = batch.iter().map(|&index| (database.clone(), files[index])).collect();
        let batch_heads = results(map(run.executor, jobs, Arc::new(|(database, file)| file_load(&database, file))));
        for (&index, head) in batch.iter().zip(batch_heads) {
            heads[index] = Some(head);
        }
        read.clear();
        read.extend(batch.iter().map(|&index| files[index]));
        let state = FrontendState { database, files: &read, trees_before, instances: &[] };
        run.platform.invariants.laws_check("load.batch", &state, FrontendState::LAWS);
        run.platform.invariants.laws_check("load.batch", &run.platform.memory.account(), MEMORY_LAWS);
        database.trees_evict();
        trees_before = database.trees_cap();
    }
    heads.into_iter().flatten().collect()
}

/// One file's job: its head, its diagnostics and each declaration's copies, so its tree is read while it is the
/// thread's one cached tree and evicting it later costs no second parse. An outlined file has no tree and its
/// declarations wait for their first use.
fn file_load(database: &Database, file: SourceFile) -> FileHead {
    let declarations = match database.file_outline(file) {
        Some(outline) => outline.entries.len(),
        None => {
            let summary = database.file_summary(file);
            for &declaration in &summary.declarations {
                database.signature_syntax(declaration);
            }
            summary.declarations.len()
        }
    } as u64;
    database.file_diagnostics(file);
    harness::log!(Level::Debug, "load.file", database.text(file).bytes().len() as u64, declarations);
    harness::counter!("load.declarations", declarations);
    database.file_head(file)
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
        Layout { library: Library::of_scopes("/toolchain", &["engine", "std"]), project: PathBuf::from("/project") }
    }

    #[test]
    fn imports_resolve_under_std_and_the_project_root() {
        let not_supported = |text: &str| {
            let payload = std::panic::catch_unwind(|| import_resolve(&layout(), text));
            payload.err().and_then(|payload| payload.downcast_ref::<harness::NotSupported>().copied())
        };
        let named = |text: &str| import_resolve(&layout(), text).map(|path| (path.file, path.directory));
        let paths = |file: &str, directory: &str| Ok((PathBuf::from(file), PathBuf::from(directory)));
        assert_eq!(named("std/io"), paths("/toolchain/std/io.nl", "/toolchain/std/io"));
        assert_eq!(named("game/world"), paths("/project/game/world.nl", "/project/game/world"));
        assert_eq!(named("a/b.c"), paths("/project/a/b.c.nl", "/project/a/b.c"));
        assert_eq!(named("std"), paths("/toolchain/std/index.nl", "/toolchain/std"), "std is a directory's scope");
        for text in ["", "geometry.nl", "/etc/passwd", "../outside", "a//b", "a/./b", "std/", "a\0b"] {
            assert_eq!(import_resolve(&layout(), text), Err(ImportProblem::NotAPath), "{text:?}");
        }
        assert_eq!(not_supported("github.com/a/b"), Some(harness::NotSupported("P5")), "a git path is P5's");
    }
}
