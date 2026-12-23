//! The index of public names, R-438: what the files of a project and of `std` offer to a file that does not import them
//! yet, by file, so that a completion parses next to nothing.
//!
//! 1. `PublicNames::directory_list` lists a directory's files once, all of them unread.
//! 2. `PublicNames::files_read` reads unread files, as many as a request has time for; `Filling` reads the rest in the
//!    background.
//! 3. `PublicNames::paths` gives every file listed and `PublicNames::scopes` the names read so far.
//! 4. `PublicNames::files_changed` marks files whose text changed as unread; their old names stand until then.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use frontend::completion::OutsideScope;
use frontend::loader;
use harness::jobs::Spawner;
use harness::sim::FileSystem;

/// The source a request reads itself before it answers: a small project's whole, some milliseconds of a large one's.
pub const REQUEST_BYTES_MAX: usize = 256 * 1024;

/// The source one background job reads before it lets another run.
const FILLING_BYTES_MAX: usize = 1024 * 1024;

#[derive(Default)]
pub struct PublicNames {
    directories: Mutex<BTreeMap<PathBuf, Directory>>,
    /// Whether a background job is reading.
    is_filling: AtomicBool,
    is_closed: AtomicBool,
}

/// The files of one directory and those below it.
#[derive(Default)]
struct Directory {
    scopes: BTreeMap<PathBuf, Arc<OutsideScope>>,
    /// The files whose names are not read yet, or not since they changed, each with the change that made it so.
    unread: BTreeMap<PathBuf, u64>,
    changes: u64,
}

impl Directory {
    fn unread_add(&mut self, path: PathBuf) {
        self.changes += 1;
        self.unread.insert(path, self.changes);
    }
}

/// An unread file taken for reading.
struct Unread {
    directory: PathBuf,
    path: PathBuf,
    change: u64,
}

impl PublicNames {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Directory>> {
        self.directories.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lists the files of `directory` unless they are listed. One that does not list has no names.
    pub fn directory_list(&self, files: &dyn FileSystem, directory: &Path) {
        if self.lock().contains_key(directory) {
            return;
        }
        let paths = loader::source_files(files, directory).unwrap_or_default();
        let mut directories = self.lock();
        let listed = directories.entry(directory.to_path_buf()).or_default();
        for path in paths {
            if !listed.scopes.contains_key(&path) {
                listed.unread_add(path);
            }
        }
    }

    /// Marks files as unread, a new one among them. One that `directory_list` would not list, as in `out/`, stays out.
    pub fn files_changed(&self, paths: &BTreeSet<PathBuf>) {
        for (root, directory) in self.lock().iter_mut() {
            for path in paths.iter().filter(|path| loader::is_source_file_of(root, path)) {
                directory.unread_add(path.clone());
            }
        }
    }

    /// Reads unread files, `scope_read` giving a file's names and nothing for one that is gone, until `bytes_max` of
    /// source are read. Says whether every file is read.
    pub fn files_read(
        &self,
        files: &dyn FileSystem,
        scope_read: impl Fn(&Path, Vec<u8>) -> OutsideScope,
        bytes_max: usize,
    ) -> bool {
        let mut bytes_read = 0;
        for unread in self.unread_files() {
            if bytes_read >= bytes_max || self.is_closed.load(Ordering::Acquire) {
                return false;
            }
            let scope = files.read(&unread.path).ok().map(|text| {
                bytes_read += text.len();
                scope_read(&unread.path, text)
            });
            self.scope_set(&unread, scope);
        }
        true
    }

    fn unread_files(&self) -> Vec<Unread> {
        let mut found = Vec::new();
        for (root, directory) in self.lock().iter() {
            for (path, &change) in &directory.unread {
                found.push(Unread { directory: root.clone(), path: path.clone(), change });
            }
        }
        found
    }

    /// Takes the names read of a file, which stays unread when it changed meanwhile.
    fn scope_set(&self, read: &Unread, scope: Option<OutsideScope>) {
        let mut directories = self.lock();
        let Some(directory) = directories.get_mut(&read.directory) else { return };
        if directory.unread.get(&read.path) == Some(&read.change) {
            directory.unread.remove(&read.path);
        }
        match scope {
            Some(scope) => directory.scopes.insert(read.path.clone(), Arc::new(scope)),
            None => directory.scopes.remove(&read.path),
        };
    }

    /// The files in `directories`, read or not.
    pub fn paths(&self, directories: &[&Path]) -> Vec<PathBuf> {
        let held = self.lock();
        let mut paths = BTreeSet::new();
        for directory in directories.iter().filter_map(|&directory| held.get(directory)) {
            paths.extend(directory.scopes.keys().chain(directory.unread.keys()).cloned());
        }
        paths.into_iter().collect()
    }

    /// The names read of the files in `directories`.
    pub fn scopes(&self, directories: &[&Path]) -> Vec<Arc<OutsideScope>> {
        let held = self.lock();
        let listed = directories.iter().filter_map(|&directory| held.get(directory));
        listed.flat_map(|directory| directory.scopes.values().cloned()).collect()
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
    Read: Fn(&Path, Vec<u8>) -> OutsideScope + Send + 'static,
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
