//! The checkout's `std/` and `language/` for the tests, the benches and the fuzz targets, read from the disk once a
//! process. The library holds files that wait for later phases, so what is loaded of it is what a program reaches: a
//! platform gets every file, as a toolchain ships them, and its loader reads the reached ones; a database built by
//! hand, a counted bench and a fuzz input get `std_reached` alone. Beside it `SHADER_COMPILER`, what their databases
//! are made with.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use frontend::check::PRELUDE_FILE;
use frontend::database::{Database, ShaderCompiler, SourceText};
use frontend::loader::{
    LANGUAGE_DIRECTORY, Layout, Library, SOURCE_EXTENSION, STD_DIRECTORY, import_files, import_resolve,
};
use frontend::project::Projects;
use harness::sim::{FileSystem, RealFileSystem, directory_files};

/// What the shaders of a fuzzed or generated program compile with, R-093: the back end, where the build links it.
#[cfg(feature = "backend")]
pub const SHADER_COMPILER: ShaderCompiler = backend::lower::spirv_compile;
#[cfg(not(feature = "backend"))]
pub const SHADER_COMPILER: ShaderCompiler = frontend::database::shaders_refused;

/// The checkout's `lib/` on the disk.
fn library_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib")
}

/// The path in `lib/` of a file a test names alone: the prelude's in `language/`, any other's in `std/`.
pub fn library_path(name: &str) -> PathBuf {
    Path::new(if name == PRELUDE_FILE { LANGUAGE_DIRECTORY } else { STD_DIRECTORY }).join(name)
}

/// A file of `std/` or `language/` and, once asked, the files its imports name.
struct StdFile {
    bytes: Vec<u8>,
    imported: OnceLock<Vec<&'static Path>>,
}

/// The files of `std/` and `language/` by their path under `lib/`.
fn std_files() -> &'static BTreeMap<PathBuf, StdFile> {
    static FILES: OnceLock<BTreeMap<PathBuf, StdFile>> = OnceLock::new();
    FILES.get_or_init(|| {
        let files = RealFileSystem::new();
        let root = library_root();
        let paths = [STD_DIRECTORY, LANGUAGE_DIRECTORY].into_iter().flat_map(|scope| {
            let directory = root.join(scope);
            directory_files(&files, &directory).unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        });
        paths
            .map(|path| {
                let bytes = files.read(&path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
                let relative = path.strip_prefix(&root).expect("a listed file stands under its directory").to_owned();
                (relative, StdFile { bytes, imported: OnceLock::new() })
            })
            .collect()
    })
}

/// Every file of the checkout's `std/` and `language/` in nya, by its path under `lib/` in its order, and its bytes.
pub fn std_sources() -> impl Iterator<Item = (&'static Path, &'static [u8])> {
    let sources = std_files().iter().filter(|(path, _)| path.extension().is_some_and(|end| end == SOURCE_EXTENSION));
    sources.map(|(path, file)| (path.as_path(), file.bytes.as_slice()))
}

/// Writes every file of the checkout's `std/` under `directory` of `files`, a `std/` too, and `language/` beside it.
pub fn std_write(files: &dyn FileSystem, directory: &Path) {
    assert!(directory.ends_with(STD_DIRECTORY), "{} is a `std/`", directory.display());
    let library = directory.with_file_name("");
    for (path, file) in std_files() {
        let path = library.join(path);
        files.write(&path, &file.bytes).unwrap_or_else(|error| panic!("{} writes: {error}", path.display()));
    }
}

/// The files of the checkout's `std/` and `language/` a program of `sources` loads, by their path under `lib/` in its
/// order: the prelude and what the imports reach. An import that names nothing there is the load's to report.
pub fn std_reached(sources: &[&[u8]]) -> Vec<(&'static Path, &'static [u8])> {
    let files = std_files();
    let mut reached = BTreeMap::new();
    let (prelude, _) = files.get_key_value(&library_path(PRELUDE_FILE)).expect("language/ holds the prelude, R-258");
    let mut pending = vec![prelude.as_path()];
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

/// The files of `std/` and `language/` the imports of `source` name, as the loader takes them.
fn std_imported(source: &[u8]) -> Vec<&'static Path> {
    let layout =
        Layout { library: Library::of_scopes(library_root(), &[STD_DIRECTORY]), project: PathBuf::from("/project") };
    let path = layout.project.join("main.nl");
    let mut database = Database::new(layout.clone(), 1, SHADER_COMPILER);
    database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(source.to_vec())]);
    let summary = database.file_summary(database.file(&path).expect("the edit added the file"));
    let paths = summary.imports.iter().filter_map(|import| import_resolve(&layout, summary.import_path(import)).ok());
    let disk = RealFileSystem::new();
    let projects = Projects::new(&disk, &layout.library.root);
    let files = paths.flat_map(|path| import_files(projects, path));
    files
        .filter_map(|file| Some(std_files().get_key_value(file.strip_prefix(&layout.library.root).ok()?)?.0.as_path()))
        .collect()
}
