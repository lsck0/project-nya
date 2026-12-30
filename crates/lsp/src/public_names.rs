//! The index of public names, R-438: what the files of a project and of the toolchain offer to a file that does not
//! import them yet, by file, so that a completion parses next to nothing.
//!
//! 1. `PublicNames::directories_list` lists the files of a request's directories once, all of them unread.
//! 2. `PublicNames::files_read` reads unread files, as many as a request has time for, those of the last request's
//!    directories first; `Filling` reads the rest in the background.
//! 3. `PublicNames::paths` gives every file listed and `PublicNames::scopes` the names read so far.
//! 4. `PublicNames::files_changed` marks files whose text changed as unread; their old names stand until then.
//!    `PublicNames::directories_forget` has the directories listed again once their projects moved, R-442.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use frontend::completion::OutsideScope;
use frontend::loader::file_read;
use frontend::project::{self, Projects, ScopeRange};
use harness::jobs::{Spawner, lock};
use harness::sim::FileSystem;

/// The source a request reads itself before it answers: a small project's whole, some milliseconds of a large one's. A
/// larger file is read by a request that reads nothing else.
pub const REQUEST_BYTES_MAX: usize = 256 * 1024;

/// The source one background job reads before it lets another run.
const FILLING_BYTES_MAX: usize = 1024 * 1024;

#[derive(Default)]
pub struct PublicNames {
    files: Mutex<IndexedFiles>,
    /// Whether a background job is reading.
    is_filling: AtomicBool,
    is_closed: AtomicBool,
}

/// The files of every directory listed, each once however many of them hold it: this repository, opened as a project,
/// holds the toolchain's directories.
#[derive(Default)]
struct IndexedFiles {
    listed: BTreeMap<PathBuf, ScopeRange>,
    listed_outdated: BTreeSet<PathBuf>,
    /// The directories of the last request, whose files are read first and in this order.
    asked: Vec<PathBuf>,
    scopes: BTreeMap<PathBuf, Arc<OutsideScope>>,
    /// The files whose names are not read yet, or not since they changed, each with the change that made it so.
    unread: BTreeMap<PathBuf, u64>,
    changes: u64,
}

impl IndexedFiles {
    fn unread_add(&mut self, path: PathBuf) {
        self.changes += 1;
        self.unread.insert(path, self.changes);
    }

    /// Where the file at `path` stands in the order of reading: by the last directory asked for that holds it, since a
    /// project may hold the toolchain, and after them all where none does.
    fn reading_place(&self, path: &Path) -> usize {
        let holding = self.asked.iter().rposition(|directory| self.is_listed(directory, path));
        holding.unwrap_or(self.asked.len())
    }

    /// Whether `directory` is to be listed now. It is outdated no more from here on, so that a project that moves
    /// during the listing outdates it again.
    fn listing_begin(&mut self, directory: &Path) -> bool {
        self.listed_outdated.remove(directory) || !self.listed.contains_key(directory)
    }

    /// Whether `directory`, which is listed, lists the file at `path`.
    fn is_listed(&self, directory: &Path, path: &Path) -> bool {
        self.listed.get(directory).is_some_and(|range| range.holds(path))
    }
}

/// An unread file taken for reading.
struct Unread {
    path: PathBuf,
    change: u64,
}
const _: () = assert!(size_of::<Unread>() == 32);

/// A listing under way. One that unwinds, refused memory, leaves its directory to be listed again.
struct Listing<'names> {
    names: &'names PublicNames,
    directory: &'names Path,
}

impl Drop for Listing<'_> {
    fn drop(&mut self) {
        self.names.lock().listed_outdated.insert(self.directory.to_path_buf());
    }
}

impl PublicNames {
    fn lock(&self) -> MutexGuard<'_, IndexedFiles> {
        lock(&self.files)
    }

    /// Lists the files of `directories` unless they are listed, and has them read before any other's. A directory that
    /// does not list has no names.
    pub fn directories_list(&self, projects: Projects<'_>, directories: &[&Path]) {
        for &directory in directories {
            if !self.lock().listing_begin(directory) {
                continue;
            }
            let listing = Listing { names: self, directory };
            let found = project::scope_files(projects, directory);
            std::mem::forget(listing);
            let mut indexed = self.lock();
            indexed.listed.insert(directory.to_path_buf(), found.range);
            for path in found.files {
                if !indexed.scopes.contains_key(&path) && !indexed.unread.contains_key(&path) {
                    indexed.unread_add(path);
                }
            }
        }
        self.lock().asked = directories.iter().map(|directory| directory.to_path_buf()).collect();
    }

    /// Has every directory listed again when it is next asked for, since a project below it came or went. The names
    /// read stay.
    pub fn directories_forget(&self) {
        let mut indexed = self.lock();
        indexed.listed_outdated = indexed.listed.keys().cloned().collect();
    }

    /// Marks files as unread, a new one among them. One that no directory would list, as in `out/`, stays out.
    pub fn files_changed(&self, paths: &BTreeSet<PathBuf>) {
        let mut indexed = self.lock();
        for path in paths {
            if indexed.listed.values().any(|range| range.holds(path)) {
                indexed.unread_add(path.clone());
            }
        }
    }

    /// Reads unread files, `scope_read` giving a file's names, until `bytes_max` of source are read. One that is gone has
    /// none, and one whose memory the machine refuses stays unread for the next request. Says whether it came to the
    /// end of them.
    pub fn files_read(
        &self,
        files: &dyn FileSystem,
        scope_read: impl Fn(&Path, Vec<u8>) -> Option<OutsideScope>,
        bytes_max: usize,
    ) -> bool {
        let mut bytes_read = 0;
        for unread in self.unread_files() {
            if bytes_read >= bytes_max || self.is_closed.load(Ordering::Acquire) {
                return false;
            }
            let text = match file_read(files, &unread.path) {
                Err(error) if error.kind() == io::ErrorKind::OutOfMemory => continue,
                read => read.ok(),
            };
            let bytes = text.as_ref().map_or(0, Vec::len);
            if bytes_read > 0 && bytes_read + bytes > bytes_max {
                return false;
            }
            bytes_read += bytes;
            match text.map(|text| scope_read(&unread.path, text)) {
                Some(None) => {}
                scope => self.scope_set(&unread, scope.flatten()),
            }
        }
        true
    }

    /// The unread files in the order of reading.
    fn unread_files(&self) -> Vec<Unread> {
        let indexed = self.lock();
        let unread = indexed.unread.iter();
        let mut found: Vec<Unread> = unread.map(|(path, &change)| Unread { path: path.clone(), change }).collect();
        found.sort_by_cached_key(|unread| indexed.reading_place(&unread.path));
        found
    }

    /// Takes the names read of a file, which stays unread when it changed meanwhile.
    fn scope_set(&self, read: &Unread, scope: Option<OutsideScope>) {
        let mut indexed = self.lock();
        if indexed.unread.get(&read.path) == Some(&read.change) {
            indexed.unread.remove(&read.path);
        }
        match scope {
            Some(scope) => indexed.scopes.insert(read.path.clone(), Arc::new(scope)),
            None => indexed.scopes.remove(&read.path),
        };
    }

    /// The files in `directories`, read or not.
    pub fn paths(&self, directories: &[&Path]) -> Vec<PathBuf> {
        let indexed = self.lock();
        let held: BTreeSet<&PathBuf> = indexed.scopes.keys().chain(indexed.unread.keys()).collect();
        let is_asked = |path: &&PathBuf| directories.iter().any(|directory| indexed.is_listed(directory, path));
        held.into_iter().filter(is_asked).cloned().collect()
    }

    /// The names read of the files in `directories`.
    pub fn scopes(&self, directories: &[&Path]) -> Vec<Arc<OutsideScope>> {
        let indexed = self.lock();
        let is_asked = |path: &Path| directories.iter().any(|directory| indexed.is_listed(directory, path));
        let held = indexed.scopes.iter().filter(|(path, _)| is_asked(path));
        held.map(|(_, scope)| scope.clone()).collect()
    }

    /// Ends the background reading, before the server waits for its jobs.
    pub fn close(&self) {
        self.is_closed.store(true, Ordering::Release);
    }
}

/// The background job that reads what a request left unread, a part at a time so that a request goes between.
pub struct Filling<Read> {
    pub names: Arc<PublicNames>,
    pub files: Arc<dyn FileSystem>,
    pub scope_read: Read,
}

impl<Read> Filling<Read>
where
    Read: Fn(&Path, Vec<u8>) -> Option<OutsideScope> + Send + 'static,
{
    /// Starts it unless one runs.
    pub fn start(self, spawner: &Spawner) {
        if !self.names.is_filling.swap(true, Ordering::AcqRel) {
            spawner.spawn_background(Box::new(move |spawner| self.part_read(spawner)));
        }
    }

    fn part_read(self, spawner: &Spawner) {
        let _span = harness::probe!("lsp.public_names");
        let is_done = self.names.files_read(self.files.as_ref(), &self.scope_read, FILLING_BYTES_MAX);
        if is_done || self.names.is_closed.load(Ordering::Acquire) {
            self.names.is_filling.store(false, Ordering::Release);
            return;
        }
        spawner.spawn_background(Box::new(move |spawner| self.part_read(spawner)));
    }
}
