//! The files outside a program that could use a name of it, which a rename asks for before it edits anything, R-005.
//!
//! 1. `CanonicalFiles` tells which paths are one file. It follows the links of each directory once, and looks at a file
//!    itself only to see whether it is a link.
//! 2. `file_named_twice` finds a file that the program has under two paths.
//! 3. `importer_find` finds a file that holds the name and leads to a file that declares it, in rounds over an
//!    `ImportGraph`. `files_scan` reads the files of a round on all threads, each worker with buffers of its own, and
//!    `Scan::file_add` takes from each whether it holds the name and the paths it imports. `imports_resolve` finds the
//!    files of each path once, which the next round reads.
//! 4. `files_leading_to` follows the imports back from the declaring files.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use harness::jobs::{Executor, map};
use harness::meter::{Owner, owner_enter};
use harness::sim::{EntryKind, FileSystem, Platform};

use crate::loader::{self, Layout, SOURCE_EXTENSION, import_files_read, import_resolve, is_absent, is_package_path};
use crate::project::Projects;
use crate::query;
use crate::syntax::{TokenKind, Tokens, tokens_scan_into};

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
        let canonical = self.files.canonicalize(written).unwrap_or_else(|_| written.to_path_buf());
        let next = number_next(self.directories.len());
        let place = *self.written.entry(canonical.clone()).or_insert(next);
        if place == next {
            self.directories.push(canonical);
        }
        self.written.insert(written.to_path_buf(), place);
        place
    }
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

// ----------------------------------------------------------------------------------------------------------- importers

/// The files whose imports resolve from `directory`, in path order: those of the project there, in `out/`, `vendor/`
/// and hidden directories too, and those that stand directly in it where it is in none.
pub fn importers_possible(projects: Projects<'_>, directory: &Path) -> Result<Vec<PathBuf>, (PathBuf, io::Error)> {
    match projects.project_above(directory) {
        Some(project) if project == directory => projects.sources_everywhere(directory),
        // Its files are those of the project above.
        Some(_) => Ok(Vec::new()),
        None => {
            let mut found = match projects.files.read_dir(directory) {
                Ok(entries) => entries,
                Err(error) if is_absent(&error) => Vec::new(),
                Err(error) => return Err((directory.to_path_buf(), error)),
            };
            found.retain(|path| path.extension().is_some_and(|extension| extension == SOURCE_EXTENSION));
            Ok(found)
        }
    }
}

/// What `importer_find` looks for, from the files `starts`, whose imports resolve in `layout`: a use of `name` as one
/// of the files `targets` declares it. The files of the `program` are known already and no answer. `starts`, `program`
/// and `targets` are sorted, each once.
pub struct ImporterSearch<'search, 'files> {
    pub layout: &'search Layout,
    pub starts: Vec<PathBuf>,
    pub program: &'search [CanonicalFile<'search>],
    pub targets: &'search [CanonicalFile<'search>],
    pub name: &'search str,
    pub canonical: &'search mut CanonicalFiles<'files>,
}

/// The first file outside the program that holds the name and whose imports, or those of what it imports,
/// lead to one of the targets. It reads the imports alone and follows none to a package, which cannot name a file here,
/// nor into the toolchain, unless a target is there. The error names a file or a directory that is there and cannot be
/// read.
pub fn importer_find(
    platform: &Platform,
    executor: &dyn Executor,
    search: ImporterSearch<'_, '_>,
) -> Result<Option<PathBuf>, (PathBuf, io::Error)> {
    let _owner = owner_enter(Owner::Load);
    let _span = harness::probe!("load.importer");
    let ImporterSearch { layout, starts, program, targets, name, canonical } = search;
    let files = platform.files.as_ref();
    let library = &layout.library.root;
    let shipped = files.canonicalize(library).unwrap_or_else(|_| library.clone());
    let is_target_shipped = targets.iter().any(|target| canonical.directory_of(target).starts_with(&shipped));
    let library_unread = (!is_target_shipped).then_some(library.as_path());
    let mut graph = ImportGraph::from_starts(starts, name);
    while graph.scanned < graph.paths.len() {
        let scans = files_scan(platform, executor, &graph)?;
        graph.scans_add(scans);
        graph.imports_resolve(files, layout, library_unread)?;
    }
    harness::counter!("load.importers_read", graph.paths.len() as u64);
    let declaring = graph.files_among(canonical, targets);
    let leads = graph.files_leading_to(declaring);
    let leading = graph.holders.iter().filter(|&&file| leads[file as usize]);
    let mut holders: Vec<&PathBuf> = leading.map(|&file| &graph.paths[file as usize]).collect();
    holders.sort();
    let outside = holders.into_iter().find(|path| program.binary_search(&canonical.file(path)).is_err());
    Ok(outside.cloned())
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

    /// For each file whether it is one of `declaring` or its imports lead to one.
    fn files_leading_to(&self, declaring: Vec<u32>) -> Vec<bool> {
        let importers = EdgesInto::from_edges(&self.imports, self.imported.len());
        let naming = EdgesInto::from_edges(&self.named, self.paths.len());
        let mut leads = vec![false; self.paths.len()];
        let mut is_followed = vec![false; self.imported.len()];
        let mut waiting = declaring;
        for &file in &waiting {
            leads[file as usize] = true;
        }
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
}

/// Reads the files of `graph` that are not read yet, in batches that the workers take one after the other. The error
/// is that of the first file that cannot be read, whatever worker met it.
fn files_scan(
    platform: &Platform,
    executor: &dyn Executor,
    graph: &ImportGraph,
) -> Result<Vec<Scan>, (PathBuf, io::Error)> {
    let batch_next = Arc::new(AtomicUsize::new(graph.scanned));
    let scanned = ScannedFiles { files: platform.files.clone(), paths: graph.paths.clone(), name: graph.name.clone() };
    let scan = move |_worker: usize| {
        let mut buffers = ScanBuffers::default();
        let mut scan = Scan::default();
        loop {
            let start = batch_next.fetch_add(FILES_PER_BATCH, Ordering::Relaxed);
            if start >= scanned.paths.len() || scan.unread.is_some() {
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
    let unread = scans.iter_mut().filter_map(|scan| scan.unread.take()).min_by_key(|unread| unread.file);
    match unread {
        Some(UnreadFile { file, error }) => Err((graph.paths[file as usize].clone(), error)),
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

    /// Adds the path of each `scope "..."` in a file's text. Its tokens alone say so, so a file that does not parse
    /// has its imports too.
    fn imports_add(&mut self, file: u32, buffers: &mut ScanBuffers) {
        let ScanBuffers { text, tokens } = buffers;
        tokens_scan_into(text, tokens);
        let mut follows_scope = false;
        for (index, &kind) in tokens.kinds.iter().enumerate() {
            if kind.is_trivia() {
                continue;
            }
            if follows_scope && kind == TokenKind::String {
                let string = tokens.starts[index] as usize + 1..tokens.starts[index + 1] as usize - 1;
                // One that nothing ends is shorter than its quotes.
                if let Some(Ok(path)) = text.get(string).map(str::from_utf8) {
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
