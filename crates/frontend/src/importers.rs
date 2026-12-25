//! The files outside a program that could use a name of it, which a rename asks for before it edits anything, R-005.
//!
//! 1. `CanonicalFiles` tells which paths are one file. It follows the links of each directory once, and looks at a file
//!    itself only to see whether it is a link.
//! 2. `file_named_twice` finds a file that the program has under two paths.
//! 3. `import_roots` finds the directories that imports of a file can resolve from. `RootWalk::around_add` goes up from
//!    the file, and `RootWalk::trees_walk` down through each project there and through the directories that its links
//!    lead to. `RootWalk::link_add` ends the search at a link that leads to an edited file.
//! 4. `importer_find` finds a file that holds the name and leads to a file that declares it, in rounds over an
//!    `ImportGraph` for each of the directories. `files_scan` reads the files of a round on all threads, each worker
//!    with buffers of its own, and `Scan::file_add` takes from each whether it holds the name and the paths it imports.
//!    `imports_resolve` finds the files of each path once, which the next round reads.
//! 5. `importers_of` follows the imports back from the declaring files, and `ImportGraph::importer_among` takes the
//!    first file that a rename would leave behind.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use harness::jobs::{Executor, map};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::sim::{DirectoryEntry, EntryKind, FileSystem, Platform, READ_ERROR_CODE};

use crate::lang;
use crate::loader::{self, Layout, import_files_read, import_resolve, is_absent, is_package_path};
use crate::project::{FileKind, Projects, file_kind};
use crate::query;
use crate::syntax::{TokenIndex, TokenKind, Tokens, tokens_scan_into};

// ------------------------------------------------------------------------------------------------------ canonical files

/// A file by the directory it stands in, a place in `CanonicalFiles::directories`, and its name there, the same for
/// every path that leads to it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct CanonicalFile<'path> {
    directory: u32,
    name: Cow<'path, OsStr>,
}

const _: () = assert!(size_of::<CanonicalFile<'static>>() == 32);

/// Finds the file each path leads to. `directories` holds each directory without links, and `written` its place there
/// by each path that was written for it.
pub struct CanonicalFiles<'files> {
    files: &'files dyn FileSystem,
    written: BTreeMap<PathBuf, u32>,
    directories: Vec<PathBuf>,
}

impl<'files> CanonicalFiles<'files> {
    pub fn new(files: &'files dyn FileSystem) -> Self {
        Self { files, written: BTreeMap::new(), directories: Vec::new() }
    }

    /// The file at the absolute `path`; one that is not there stands where its directory is.
    pub fn file<'path>(&mut self, path: &'path Path) -> CanonicalFile<'path> {
        if self.files.is_symlink(path)
            && let Ok(target) = self.files.canonicalize(path)
        {
            let directory = self.directory(target.parent().unwrap_or(&target));
            let name = Cow::Owned(target.file_name().unwrap_or_default().to_owned());
            return CanonicalFile { directory, name };
        }
        let directory = self.directory(path.parent().unwrap_or(path));
        CanonicalFile { directory, name: Cow::Borrowed(path.file_name().unwrap_or_default()) }
    }

    /// `file` for a path on which no link stands.
    pub fn file_unlinked<'path>(&mut self, path: &'path Path) -> CanonicalFile<'path> {
        let directory = path.parent().unwrap_or(path);
        let directory = match self.written.get(directory) {
            Some(&known) => known,
            None => self.directory_add(directory, directory.to_path_buf()),
        };
        CanonicalFile { directory, name: Cow::Borrowed(path.file_name().unwrap_or_default()) }
    }

    /// The path of the file that `written` leads to, itself where no link stands on it.
    pub fn path_from<'path>(&self, written: &'path Path, file: &CanonicalFile<'_>) -> Cow<'path, Path> {
        let is_unlinked = written.parent() == Some(self.directory_of(file)) && written.file_name() == Some(&file.name);
        if is_unlinked { Cow::Borrowed(written) } else { Cow::Owned(self.path(file)) }
    }

    /// The path of `file` without links.
    pub fn path(&self, file: &CanonicalFile<'_>) -> PathBuf {
        self.directory_of(file).join(&file.name)
    }

    /// The directory `file` stands in, without links.
    pub fn directory_of(&self, file: &CanonicalFile<'_>) -> &Path {
        &self.directories[file.directory as usize]
    }

    fn directory(&mut self, written: &Path) -> u32 {
        if let Some(&known) = self.written.get(written) {
            return known;
        }
        let canonical = canonical_or_written(self.files, written);
        self.directory_add(written, canonical)
    }

    fn directory_add(&mut self, written: &Path, canonical: PathBuf) -> u32 {
        let next = number_next(self.directories.len());
        let place = *self.written.entry(canonical.clone()).or_insert(next);
        if place == next {
            self.directories.push(canonical);
        }
        self.written.insert(written.to_path_buf(), place);
        place
    }
}

/// Where a path leads, or the path itself where nothing is there.
pub fn canonical_or_written(files: &dyn FileSystem, path: &Path) -> PathBuf {
    files.canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Two paths of a file that a program has twice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NamedTwice<'path> {
    pub first: &'path Path,
    pub second: &'path Path,
}

const _: () = assert!(size_of::<NamedTwice<'static>>() == 32);

/// The first of the sorted `targets` that two of the `paths` lead to, each to the file of `program` at its place.
pub fn file_named_twice<'path>(
    paths: &'path [PathBuf],
    program: &[CanonicalFile<'_>],
    targets: &[CanonicalFile<'_>],
) -> Option<NamedTwice<'path>> {
    let mut named: Vec<Option<&Path>> = vec![None; targets.len()];
    for (second, file) in paths.iter().zip(program) {
        let Ok(target) = targets.binary_search(file) else { continue };
        if let Some(first) = named[target].replace(second) {
            return Some(NamedTwice { first, second });
        }
    }
    None
}

// -------------------------------------------------------------------------------------------------------- import roots

/// Whether a search is to end without an answer, asked between its batches on every thread. Once it is, it stays so.
pub type StopCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// Why a search has no answer: it was stopped, what is there and cannot be read could hold one, or a link brings an
/// edited file to a second place, whose uses no search finds for certain.
#[derive(Debug)]
pub enum SearchEnd {
    Stopped,
    Unread(UnreadPlace),
    Linked(LinkFollowed),
}

/// A file or a directory that is there and cannot be read, and the link that led out of the project to it.
#[derive(Debug)]
pub struct UnreadPlace {
    pub path: PathBuf,
    pub link: Option<PathBuf>,
    pub error: io::Error,
}

/// A symbolic link and where it leads, without links.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LinkFollowed {
    pub link: PathBuf,
    pub target: PathBuf,
}

impl From<(PathBuf, io::Error)> for SearchEnd {
    fn from((path, error): (PathBuf, io::Error)) -> Self {
        Self::Unread(UnreadPlace { path, link: None, error })
    }
}

/// What no walk for importers enters: git's own files, among which no source is.
const GIT_DIRECTORY: &str = ".git";

/// The files `edited`, for which `import_roots` asks who could import them, and the directories `declaring` that they
/// stand in or are written to stand in. No link stands on any of the paths here, those of `projects` among them. `home`
/// is the last directory around them that counts, and `folders` are the toolchain's where one of the files is the
/// toolchain's.
pub struct RootsAsked<'asked> {
    pub projects: Projects<'asked>,
    pub edited: BTreeSet<Cow<'asked, Path>>,
    pub declaring: BTreeSet<PathBuf>,
    pub home: Option<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub is_stopped: StopCheck,
}

/// A directory that imports resolve from, and the files whose own imports do, sorted: those of the project there, in
/// `out/`, `vendor/` and hidden directories too, or those that stand directly in it where it is in none.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImportRoot {
    pub directory: PathBuf,
    pub starts: Vec<PathBuf>,
}

const _: () = assert!(size_of::<ImportRoot>() == 48);

/// The directories from which an import could lead to a file in one of `declaring`, the last by path first: those around
/// it, and `folders`. From any other directory only a symbolic link leads there, and the search ends at one that leads to
/// an edited file or to a directory that holds one. It looks at each link of the projects around, in `out/`, `vendor/`,
/// hidden directories and nested projects too, and of what those links lead to.
pub fn import_roots(asked: &RootsAsked<'_>) -> Result<Vec<ImportRoot>, SearchEnd> {
    let mut walk = RootWalk { asked, roots: Vec::new(), tops: BTreeSet::new(), trees: Vec::new(), links: Vec::new() };
    walk.around_add()?;
    for folder in &asked.folders {
        walk.project_add(folder.clone());
    }
    walk.trees_walk()?;
    let mut roots = walk.roots;
    roots.retain(|root| !root.starts.is_empty());
    roots.iter_mut().for_each(|root| root.starts.sort());
    roots.sort_by(|left, right| right.directory.cmp(&left.directory));
    Ok(roots)
}

/// A walk down from the directories `tops`, of which `trees` still wait: it enters no directory twice, since it follows
/// a link only to a tree that is new and stops where another one starts. `links` are those it followed to a directory.
struct RootWalk<'walk, 'asked> {
    asked: &'walk RootsAsked<'asked>,
    roots: Vec<ImportRoot>,
    tops: BTreeSet<PathBuf>,
    trees: Vec<EnteredDirectory>,
    links: Vec<PathBuf>,
}

/// A directory that a walk has met and not listed yet, or a file or a link in it.
struct EnteredDirectory {
    path: PathBuf,
    place: WalkedPlace,
}

const _: () = assert!(size_of::<EnteredDirectory>() == 48);

/// Where a walk is. `root` is where the imports of the files there resolve from, none where only a link can lead from
/// them to an edited file. `link` is the one of `RootWalk::links` that led there.
#[derive(Clone, Copy)]
struct WalkedPlace {
    root: Option<u32>,
    link: Option<u32>,
    is_in_project: bool,
}

const _: () = assert!(size_of::<WalkedPlace>() == 20);

/// A directory on the way up from a declaring file.
struct AroundDirectory {
    path: PathBuf,
    is_project: bool,
}

const _: () = assert!(size_of::<AroundDirectory>() == 32);

impl RootWalk<'_, '_> {
    /// Adds each directory around the declaring files: a project as a tree, and one in no project with the files that
    /// stand directly in it. Each is asked for once, whatever lies below it.
    fn around_add(&mut self) -> Result<(), SearchEnd> {
        let projects = self.asked.projects;
        // By each directory met, whether it is in a project.
        let mut met: BTreeMap<PathBuf, bool> = BTreeMap::new();
        for declaring in &self.asked.declaring {
            let mut above = declaring.clone();
            let mut unmet = Vec::new();
            let mut is_in_project = loop {
                if let Some(&known) = met.get(&above) {
                    break known;
                }
                let is_project = projects.is_project(&mut above);
                unmet.push(AroundDirectory { path: above.clone(), is_project });
                let is_last = self.asked.home.as_ref() == Some(&above);
                if !above.pop() {
                    break false;
                }
                if is_last {
                    break projects.project_above(&above).is_some();
                }
            };
            while let Some(AroundDirectory { path, is_project }) = unmet.pop() {
                is_in_project |= is_project;
                if is_project {
                    self.project_add(path.clone());
                } else if !is_in_project {
                    self.loose_add(&path)?;
                }
                met.insert(path, is_in_project);
            }
        }
        Ok(())
    }

    /// Adds a directory of no project with the files that stand directly in it. What a link there to a directory holds is
    /// not walked.
    fn loose_add(&mut self, directory: &Path) -> Result<(), SearchEnd> {
        let entries = match self.asked.projects.files.entries(directory) {
            Ok(entries) => entries,
            Err(error) if is_absent(&error) => Vec::new(),
            Err(error) => return Err((directory.to_path_buf(), error).into()),
        };
        let place =
            WalkedPlace { root: Some(self.root_add(directory.to_path_buf())), link: None, is_in_project: false };
        for DirectoryEntry { path, kind } in entries {
            match kind {
                EntryKind::File => self.file_add(path, place),
                EntryKind::Symlink => drop(self.link_add(path, place)?),
                EntryKind::Directory | EntryKind::Special => {}
            }
        }
        Ok(())
    }

    /// Adds a project as a tree to walk, unless it is one already.
    fn project_add(&mut self, directory: PathBuf) {
        if self.tops.insert(directory.clone()) {
            let root = Some(self.root_add(directory.clone()));
            let place = WalkedPlace { root, link: None, is_in_project: true };
            self.trees.push(EnteredDirectory { path: directory, place });
        }
    }

    fn root_add(&mut self, directory: PathBuf) -> u32 {
        let next = number_next(self.roots.len());
        self.roots.push(ImportRoot { directory, starts: Vec::new() });
        next
    }

    /// Lists each directory of the trees, and of those that links on the way add.
    fn trees_walk(&mut self) -> Result<(), SearchEnd> {
        let projects = self.asked.projects;
        while let Some(EnteredDirectory { mut path, mut place }) = self.trees.pop() {
            if (self.asked.is_stopped)() {
                return Err(SearchEnd::Stopped);
            }
            let entries = match projects.files.entries(&path) {
                Ok(entries) => entries,
                // One removed since its own directory was listed holds nothing.
                Err(error) if is_absent(&error) => continue,
                Err(error) => {
                    self.unread_check(EnteredDirectory { path, place }, error)?;
                    continue;
                }
            };
            let is_root = place.root.is_some_and(|root| self.roots[root as usize].directory == path);
            if !is_root && projects.is_listed_project(&mut path, &entries) {
                // The imports of its files resolve from it, and one around a declaring file is a tree of its own.
                place = WalkedPlace { root: None, is_in_project: true, ..place };
            }
            for DirectoryEntry { path, kind } in entries {
                match kind {
                    EntryKind::File => self.file_add(path, place),
                    EntryKind::Directory if !path.ends_with(GIT_DIRECTORY) && !self.tops.contains(&path) => {
                        self.trees.push(EnteredDirectory { path, place });
                    }
                    EntryKind::Symlink if !path.ends_with(GIT_DIRECTORY) => {
                        if let Some(followed) = self.link_add(path, place)? {
                            self.linked_directory_add(followed);
                        }
                    }
                    // The read of a pipe may never end.
                    EntryKind::Directory | EntryKind::Symlink | EntryKind::Special => {}
                }
            }
        }
        Ok(())
    }

    /// Refuses what cannot be read, but for a place that only a link leads to and that is in no project.
    fn unread_check(
        &self,
        EnteredDirectory { path, place }: EnteredDirectory,
        error: io::Error,
    ) -> Result<(), SearchEnd> {
        if place.link.is_some() && !place.is_in_project {
            harness::log!(Level::Debug, "load.link_unread", text = &path.to_string_lossy());
            return Ok(());
        }
        let link = place.link.map(|link| self.links[link as usize].clone());
        Err(SearchEnd::Unread(UnreadPlace { path, link, error }))
    }

    fn file_add(&mut self, path: PathBuf, place: WalkedPlace) {
        if let Some(root) = place.root
            && is_of_nya(&path)
        {
            self.roots[root as usize].starts.push(path);
        }
    }

    /// Adds the source file that a link leads to, under the link's own path, and gives the directory it stands in, or the
    /// one the link leads to. No rename follows a link to an edited file or to a directory that holds one, so the search
    /// ends there.
    fn link_add(&mut self, link: PathBuf, place: WalkedPlace) -> Result<Option<LinkFollowed>, SearchEnd> {
        let files = self.asked.projects.files;
        let target = match files.canonicalize(&link) {
            Ok(target) => target,
            Err(error) if is_link_unread(&error) => {
                return self.unread_check(EnteredDirectory { path: link, place }, error).map(|()| None);
            }
            // It leads to nothing, or back to itself.
            Err(_) => return Ok(None),
        };
        if holds_any(&self.asked.edited, &target) {
            return Err(SearchEnd::Linked(LinkFollowed { link, target }));
        }
        match files.entry_kind(&target) {
            Some(EntryKind::File) => {
                self.file_add(link.clone(), place);
                // Where it stands, it and the files beside it may reach an edited file through a link there.
                let directory = target.parent().filter(|_| is_of_nya(&link)).map(Path::to_path_buf);
                return Ok(directory.map(|target| LinkFollowed { link, target }));
            }
            Some(EntryKind::Directory) => return Ok(Some(LinkFollowed { link, target })),
            Some(EntryKind::Symlink | EntryKind::Special) | None => {}
        }
        Ok(None)
    }

    /// Adds the project that a linked directory is in, or the directory itself outside one, for the links in it.
    fn linked_directory_add(&mut self, LinkFollowed { link, target }: LinkFollowed) {
        let project = self.asked.projects.project_above(&target);
        let is_in_project = project.is_some();
        let top = project.unwrap_or(target);
        if self.is_walked(&top) {
            return;
        }
        let place = WalkedPlace { root: None, link: Some(number_next(self.links.len())), is_in_project };
        self.links.push(link);
        self.tops.insert(top.clone());
        self.trees.push(EnteredDirectory { path: top, place });
    }

    /// Whether a directory lies in one of the trees, and not in a part that no walk enters.
    fn is_walked(&self, directory: &Path) -> bool {
        for around in directory.ancestors() {
            if self.tops.contains(around) {
                return true;
            }
            if around.ends_with(GIT_DIRECTORY) {
                return false;
            }
        }
        false
    }
}

/// Whether one of the paths is `top` or lies below it: they stand right behind it in path order.
fn holds_any(paths: &BTreeSet<Cow<'_, Path>>, top: &Path) -> bool {
    let from_top = (Bound::Included(top), Bound::Unbounded);
    paths.range::<Path, _>(from_top).next().is_some_and(|path| path.starts_with(top))
}

/// Whether a path is of one of nya's files.
fn is_of_nya(path: &Path) -> bool {
    !matches!(file_kind(path), FileKind::Other)
}

/// Whether a link that leads nowhere may lead somewhere all the same.
fn is_link_unread(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(READ_ERROR_CODE)
}

// ----------------------------------------------------------------------------------------------------------- importers

/// What `importer_find` looks for, from the files `starts`, whose imports resolve in `layout`: a use of `name` as one
/// of the files `targets` has it, those that a rename edits, of which `origin` declares it. The files of the `program`
/// are known already and no answer where their imports resolve in this layout too, `is_own`; from another directory
/// they may lead elsewhere. `starts`, `program` and `targets` are sorted, each once.
pub struct ImporterSearch<'search, 'files> {
    pub layout: &'search Layout,
    pub starts: Vec<PathBuf>,
    pub program: &'search [CanonicalFile<'search>],
    pub targets: &'search [CanonicalFile<'search>],
    pub origin: &'search CanonicalFile<'search>,
    pub is_own: bool,
    pub name: &'search str,
    pub canonical: &'search mut CanonicalFiles<'files>,
    pub is_stopped: StopCheck,
}

/// A file that a rename would leave behind: one outside the program that could use the name, or one `of_program`
/// whose name could mean something else to the imports that resolve from the directory looked at.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Importer {
    pub path: PathBuf,
    pub of_program: bool,
}

/// The first file that holds the name and whose imports, or those of what it imports, lead to one of the targets, but
/// for those a rename changes rightly. It reads the imports alone and follows none to a package, which cannot name a
/// file here, nor into the toolchain, unless a target is there. The error names a file or a directory that is there and
/// cannot be read.
pub fn importer_find(
    platform: &Platform,
    executor: &dyn Executor,
    search: ImporterSearch<'_, '_>,
) -> Result<Option<Importer>, SearchEnd> {
    let _owner = owner_enter(Owner::Load);
    let _span = harness::probe!("load.importer");
    let ImporterSearch { layout, starts, program, targets, origin, is_own, name, canonical, is_stopped } = search;
    let files = platform.files.as_ref();
    let library = &layout.library.root;
    let shipped = canonical_or_written(files, library);
    let is_target_shipped = targets.iter().any(|target| canonical.directory_of(target).starts_with(&shipped));
    let library_unread = (!is_target_shipped).then_some(library.as_path());
    let mut graph = ImportGraph::from_starts(starts, name);
    while graph.scanned < graph.paths.len() {
        let scans = files_scan(platform, executor, UnscannedFiles { graph: &graph, is_stopped: &is_stopped })?;
        graph.scans_add(scans);
        graph.imports_resolve(files, layout, library_unread)?;
    }
    harness::counter!("load.importers_read", graph.paths.len() as u64);
    Ok(graph.importer_among(canonical, RenamedProgram { program, targets, origin, is_own }))
}

/// The files that a rename knows, `ImporterSearch`'s.
#[derive(Clone, Copy)]
struct RenamedProgram<'search> {
    program: &'search [CanonicalFile<'search>],
    targets: &'search [CanonicalFile<'search>],
    origin: &'search CanonicalFile<'search>,
    is_own: bool,
}

/// That a file imports a path or that a path names a file, each by its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Edge {
    from: u32,
    to: u32,
}

const _: () = assert!(size_of::<Edge>() == 8);

/// The files a search has met and the paths they import, flat, each file and each import's path by its number.
///
/// - `paths` holds the files: first the `starts_count` ones the search starts from, sorted, then those that imports
///   name, whose numbers are in `reached`. The first `scanned` of all are read.
/// - `holders` are the files that hold `name`, `links` those whose path is a link.
/// - `imported` numbers each import's path as written, and `unresolved` are those whose files are not found yet.
/// - `imports` leads from a file to what it imports, `named` from an import's path to each file it names.
struct ImportGraph {
    name: Arc<str>,
    paths: Arc<Vec<PathBuf>>,
    starts_count: usize,
    scanned: usize,
    reached: BTreeMap<PathBuf, u32>,
    holders: Vec<u32>,
    links: Vec<u32>,
    imported: BTreeMap<String, u32>,
    unresolved: Vec<String>,
    imports: Vec<Edge>,
    named: Vec<Edge>,
}

/// The number that the next of `count` files, paths or directories gets.
fn number_next(count: usize) -> u32 {
    u32::try_from(count).expect("no file system holds four billion files")
}

impl ImportGraph {
    fn from_starts(starts: Vec<PathBuf>, name: &str) -> Self {
        Self {
            name: Arc::from(name),
            starts_count: starts.len(),
            paths: Arc::new(starts),
            scanned: 0,
            reached: BTreeMap::new(),
            holders: Vec::new(),
            links: Vec::new(),
            imported: BTreeMap::new(),
            unresolved: Vec::new(),
            imports: Vec::new(),
            named: Vec::new(),
        }
    }

    /// Joins what the workers found, whose import paths have numbers of each worker's own.
    fn scans_add(&mut self, scans: Vec<Scan>) {
        self.scanned = self.paths.len();
        for scan in scans {
            self.holders.extend(scan.holders);
            self.links.extend(scan.links);
            let mut numbers = vec![0; scan.imported.len()];
            for (path, number) in scan.imported {
                let next = number_next(self.imported.len());
                numbers[number as usize] = *self.imported.entry(path).or_insert_with_key(|path| {
                    self.unresolved.push(path.clone());
                    next
                });
            }
            self.imports.extend(scan.imports.iter().map(|import| Edge { to: numbers[import.to as usize], ..*import }));
        }
    }

    /// Finds the files of each new import, none for one of a package or in `library_unread`.
    fn imports_resolve(
        &mut self,
        files: &dyn FileSystem,
        layout: &Layout,
        library_unread: Option<&Path>,
    ) -> Result<(), (PathBuf, io::Error)> {
        let projects = Projects::new(files, &layout.library.root);
        for written in std::mem::take(&mut self.unresolved) {
            if is_package_path(&written) {
                continue;
            }
            let Ok(import) = import_resolve(layout, &written) else { continue };
            let from = self.imported[&written];
            for path in import_files_read(projects, import)? {
                if library_unread.is_none_or(|library| !path.starts_with(library)) {
                    let to = self.file_number(path);
                    self.named.push(Edge { from, to });
                }
            }
        }
        Ok(())
    }

    fn file_number(&mut self, path: PathBuf) -> u32 {
        if let Ok(start) = self.paths[..self.starts_count].binary_search(&path) {
            return number_next(start);
        }
        let paths = &mut self.paths;
        *self.reached.entry(path).or_insert_with_key(|path| {
            let next = number_next(paths.len());
            Arc::make_mut(paths).push(path.clone());
            next
        })
    }

    /// The files that are one of `targets`. Only a link and a file of a target's name may be one.
    fn files_among(&self, canonical: &mut CanonicalFiles<'_>, targets: &[CanonicalFile<'_>]) -> Vec<u32> {
        let names: BTreeSet<&OsStr> = targets.iter().map(|target| &*target.name).collect();
        let has_target_name = |path: &PathBuf| path.file_name().is_some_and(|name| names.contains(name));
        let named = (0..number_next(self.paths.len())).filter(|&file| has_target_name(&self.paths[file as usize]));
        let mut found: Vec<u32> = named.chain(self.links.iter().copied()).collect();
        found.retain(|&file| targets.binary_search(&canonical.file(&self.paths[file as usize])).is_ok());
        found
    }

    /// For each file whether its imports, or those of what it imports, lead to one of `sources`.
    fn importers_of(&self, sources: &[u32]) -> Vec<bool> {
        let importers = EdgesInto::from_edges(&self.imports, self.imported.len());
        let naming = EdgesInto::from_edges(&self.named, self.paths.len());
        let mut leads = vec![false; self.paths.len()];
        let mut is_followed = vec![false; self.imported.len()];
        let mut waiting = sources.to_vec();
        while let Some(file) = waiting.pop() {
            for &import in naming.sources(file) {
                if std::mem::replace(&mut is_followed[import as usize], true) {
                    continue;
                }
                for &importer in importers.sources(import) {
                    if !std::mem::replace(&mut leads[importer as usize], true) {
                        waiting.push(importer);
                    }
                }
            }
        }
        leads
    }

    /// The first file in path order that holds the name and that the rename leaves behind.
    ///
    /// - One outside the program, where it is one of the targets or its imports lead to one.
    /// - One of the program that the rename does not change, where its imports lead to a target from here.
    /// - One that it changes, where its imports lead from here to another file with the name than the declaration's,
    ///   which its use could mean.
    fn importer_among(&self, canonical: &mut CanonicalFiles<'_>, known: RenamedProgram<'_>) -> Option<Importer> {
        let mut declaring = self.files_among(canonical, known.targets);
        declaring.sort_unstable();
        let of_target = self.importers_of(&declaring);
        // What a file of the program means from its own directory was checked with it.
        let of_other = if known.is_own {
            Vec::new()
        } else {
            let origins = self.files_among(canonical, std::slice::from_ref(known.origin));
            let others: Vec<u32> = self.holders.iter().copied().filter(|holder| !origins.contains(holder)).collect();
            self.importers_of(&others)
        };
        let mut holders = self.holders.clone();
        holders.sort_by(|&left, &right| self.paths[left as usize].cmp(&self.paths[right as usize]));
        for holder in holders {
            let path = &self.paths[holder as usize];
            let place = holder as usize;
            let is_target = declaring.binary_search(&holder).is_ok();
            if !is_target && !of_target[place] {
                continue;
            }
            let file = canonical.file(path);
            let of_program = known.program.binary_search(&file).is_ok();
            if of_program && (known.is_own || is_target && !of_other[place]) {
                continue;
            }
            return Some(Importer { path: path.clone(), of_program });
        }
        None
    }
}

/// Edges by where they lead: the sources of those into `target` are `from[starts[target]..starts[target + 1]]`.
struct EdgesInto {
    starts: Vec<u32>,
    from: Vec<u32>,
}

impl EdgesInto {
    fn from_edges(edges: &[Edge], target_count: usize) -> Self {
        let mut starts = vec![0; target_count + 1];
        for edge in edges {
            starts[edge.to as usize + 1] += 1;
        }
        for target in 0..target_count {
            starts[target + 1] += starts[target];
        }
        let mut free = starts.clone();
        let mut from = vec![0; edges.len()];
        for edge in edges {
            let place = &mut free[edge.to as usize];
            from[*place as usize] = edge.from;
            *place += 1;
        }
        Self { starts, from }
    }

    fn sources(&self, target: u32) -> &[u32] {
        let target = target as usize;
        &self.from[self.starts[target] as usize..self.starts[target + 1] as usize]
    }
}

// ------------------------------------------------------------------------------------------------------------- reading

/// How many files a worker takes at once.
const FILES_PER_BATCH: usize = 16;

/// What one worker found in the files it read: those that hold the name, those whose path is a link, and the imports,
/// whose paths `imported` numbers for this worker alone. `unread` is the first file that is there and cannot be read.
#[derive(Default)]
struct Scan {
    holders: Vec<u32>,
    links: Vec<u32>,
    imported: BTreeMap<String, u32>,
    imports: Vec<Edge>,
    unread: Option<UnreadFile>,
}

const _: () = assert!(size_of::<Scan>() == 112);

struct UnreadFile {
    file: u32,
    error: io::Error,
}

/// The files a round reads, by number, and the name it looks for in them.
struct ScannedFiles {
    files: Arc<dyn FileSystem>,
    paths: Arc<Vec<PathBuf>>,
    name: Arc<str>,
}

/// What a worker keeps from one file to the next.
#[derive(Default)]
struct ScanBuffers {
    text: Vec<u8>,
    tokens: Tokens,
    imported: Vec<u8>,
}

/// The files of a graph that are not read yet.
#[derive(Clone, Copy)]
struct UnscannedFiles<'search> {
    graph: &'search ImportGraph,
    is_stopped: &'search StopCheck,
}

/// Reads the files in batches that the workers take one after the other, until the search is stopped. The error is that
/// of the first file that cannot be read, whatever worker met it.
fn files_scan(
    platform: &Platform,
    executor: &dyn Executor,
    UnscannedFiles { graph, is_stopped }: UnscannedFiles<'_>,
) -> Result<Vec<Scan>, SearchEnd> {
    let batch_next = Arc::new(AtomicUsize::new(graph.scanned));
    let scanned = ScannedFiles { files: platform.files.clone(), paths: graph.paths.clone(), name: graph.name.clone() };
    let is_ended = is_stopped.clone();
    let scan = move |_worker: usize| {
        let mut buffers = ScanBuffers::default();
        let mut scan = Scan::default();
        loop {
            let start = batch_next.fetch_add(FILES_PER_BATCH, Ordering::Relaxed);
            if start >= scanned.paths.len() || scan.unread.is_some() || is_ended() {
                return scan;
            }
            for file in start..scanned.paths.len().min(start + FILES_PER_BATCH) {
                scan.file_add(&scanned, number_next(file), &mut buffers);
            }
        }
    };
    let batch_count = (graph.paths.len() - graph.scanned).div_ceil(FILES_PER_BATCH);
    let workers = (0..executor.thread_count().clamp(1, batch_count)).collect();
    let mut scans = loader::results(map(executor, workers, Arc::new(scan)));
    if is_stopped() {
        return Err(SearchEnd::Stopped);
    }
    let unread = scans.iter_mut().filter_map(|scan| scan.unread.take()).min_by_key(|unread| unread.file);
    match unread {
        Some(UnreadFile { file, error }) => Err((graph.paths[file as usize].clone(), error).into()),
        None => Ok(scans),
    }
}

impl Scan {
    /// Reads a file, but for what is no file to read: one removed since it was listed, a directory of such a name, a
    /// pipe.
    fn file_add(&mut self, scanned: &ScannedFiles, file: u32, buffers: &mut ScanBuffers) {
        let (files, path) = (scanned.files.as_ref(), &scanned.paths[file as usize]);
        let kind = files.entry_kind(path);
        if kind == Some(EntryKind::Symlink) {
            self.links.push(file);
        }
        let is_read = match kind {
            Some(EntryKind::File) => true,
            Some(EntryKind::Symlink) => !files.is_special(path),
            Some(EntryKind::Directory | EntryKind::Special) | None => false,
        };
        if !is_read {
            return;
        }
        match files.read_into(path, &mut buffers.text) {
            Ok(()) => {}
            Err(error) if is_absent(&error) || error.kind() == io::ErrorKind::IsADirectory => return,
            Err(error) => {
                self.unread = self.unread.take().or(Some(UnreadFile { file, error }));
                return;
            }
        }
        if query::holds(&buffers.text, &scanned.name) {
            self.holders.push(file);
        }
        self.imports_add(file, buffers);
    }

    /// Adds the path of each `scope "..."` in a file's text, decoded as the loader's `string_text` does. Its tokens
    /// alone say so, so a file that does not parse has its imports too.
    fn imports_add(&mut self, file: u32, buffers: &mut ScanBuffers) {
        let ScanBuffers { text, tokens, imported } = buffers;
        tokens_scan_into(text, tokens);
        let mut follows_scope = false;
        for token in (0..tokens.count()).map(TokenIndex) {
            let kind = tokens.kind(token);
            if kind.is_trivia() {
                continue;
            }
            if follows_scope && kind == TokenKind::String {
                imported.clear();
                // One that does not decode names no file.
                let is_decoded = lang::string_decode_into(tokens.text(token, text), imported).is_ok();
                if let Some(path) = str::from_utf8(imported).ok().filter(|_| is_decoded) {
                    let to = self.import_number(path);
                    self.imports.push(Edge { from: file, to });
                }
            }
            follows_scope = kind == TokenKind::Scope;
        }
    }

    fn import_number(&mut self, path: &str) -> u32 {
        if let Some(&known) = self.imported.get(path) {
            return known;
        }
        let next = number_next(self.imported.len());
        self.imported.insert(path.to_owned(), next);
        next
    }
}
