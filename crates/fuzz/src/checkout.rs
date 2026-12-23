//! The checkout's `std/` for the tests, the benches and the fuzz targets, read from the disk once a process. The
//! library holds files that wait for later phases, so what is loaded of it is what a program reaches: a platform gets
//! every file, as a toolchain ships them, and its loader reads the reached ones; a database built by hand, a counted
//! bench and a fuzz input get `std_reached` alone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use frontend::check::PRELUDE_FILE;
use frontend::database::{Database, SourceText};
use frontend::loader::{Layout, SOURCE_EXTENSION, STD_DIRECTORY, import_resolve};
use harness::sim::{FileSystem, RealFileSystem, directory_files};

/// The file a directory's scope is, where it has one, R-021.
const DIRECTORY_SCOPE_FILE: &str = "index.nl";

/// A file of `std/` and, once asked, the files its imports name.
struct StdFile {
    bytes: Vec<u8>,
    imported: OnceLock<Vec<&'static Path>>,
}

/// The files by their path under `std/`.
fn std_files() -> &'static BTreeMap<PathBuf, StdFile> {
    static FILES: OnceLock<BTreeMap<PathBuf, StdFile>> = OnceLock::new();
    FILES.get_or_init(|| {
        let files = RealFileSystem::new();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(STD_DIRECTORY);
        let paths = directory_files(&files, &root).unwrap_or_else(|error| panic!("{}: {error}", root.display()));
        paths
            .into_iter()
            .map(|path| {
                let bytes = files.read(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
                let relative = path.strip_prefix(&root).expect("a listed file stands under its directory").to_owned();
                (relative, StdFile { bytes, imported: OnceLock::new() })
            })
            .collect()
    })
}

/// Every file of the checkout's `std/` in nya, by its path under `std/` in its order, and its bytes.
pub fn std_sources() -> impl Iterator<Item = (&'static Path, &'static [u8])> {
    let sources = std_files().iter().filter(|(path, _)| path.extension().is_some_and(|end| end == SOURCE_EXTENSION));
    sources.map(|(path, file)| (path.as_path(), file.bytes.as_slice()))
}

/// Writes every file of the checkout's `std/` under `directory` of `files`.
pub fn std_write(files: &dyn FileSystem, directory: &Path) {
    for (path, file) in std_files() {
        let path = directory.join(path);
        files.write(&path, &file.bytes).unwrap_or_else(|error| panic!("{} writes: {error}", path.display()));
    }
}

/// The files of the checkout's `std/` a program of `sources` loads, by their path under `std/` in its order: the
/// prelude and what the imports reach. An import that names nothing there is the load's to report.
pub fn std_reached(sources: &[&[u8]]) -> Vec<(&'static Path, &'static [u8])> {
    let files = std_files();
    let mut reached = BTreeMap::new();
    assert!(files.contains_key(Path::new(PRELUDE_FILE)), "std/ holds the prelude, R-258");
    let mut pending = vec![Path::new(PRELUDE_FILE)];
    pending.extend(sources.iter().flat_map(|source| std_imported(source)));
    while let Some(path) = pending.pop() {
        if let Some((path, file)) = files.get_key_value(path)
            && reached.insert(path.as_path(), file.bytes.as_slice()).is_none()
        {
            pending.extend(file.imported.get_or_init(|| std_imported(&file.bytes)));
        }
    }
    reached.into_iter().collect()
}

/// The files of `std/` the imports of `source` name.
fn std_imported(source: &[u8]) -> Vec<&'static Path> {
    let layout = Layout { std: PathBuf::from("/std"), project: PathBuf::from("/project") };
    let path = layout.project.join("main.nl");
    let mut database = Database::new(layout.clone(), 1);
    database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(source.to_vec())]);
    let summary = database.file_summary(database.file(&path).expect("the edit added the file"));
    summary.imports.iter().flat_map(|import| import_files(&layout, summary.import_path(import))).collect()
}

/// The files of `std/` an import of `text` names: the loader's file where it stands, else what the loader leaves to
/// P5, a directory's `index.nl`, or every file under it where it has none, R-021.
fn import_files(layout: &Layout, text: &str) -> Vec<&'static Path> {
    let directory = match text.split_once('/') {
        Some((STD_DIRECTORY, directory)) => directory,
        None if text == STD_DIRECTORY => "",
        _ => return Vec::new(),
    };
    if text != STD_DIRECTORY {
        let Ok(path) = import_resolve(layout, text) else { return Vec::new() };
        let path = path.strip_prefix(&layout.std).expect("an import of `std/` resolves under it");
        if let Some((file, _)) = std_files().get_key_value(path) {
            return vec![file];
        }
    }
    match std_files().get_key_value(&Path::new(directory).join(DIRECTORY_SCOPE_FILE)) {
        Some((file, _)) => vec![file],
        None => std_files().keys().map(PathBuf::as_path).filter(|file| file.starts_with(directory)).collect(),
    }
}
