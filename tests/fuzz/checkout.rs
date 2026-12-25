//! The checkout's `std/` as `crates/fuzz/src/checkout.rs` gives it, held to the loader.

use std::path::{Path, PathBuf};

use frontend::diagnostic::Code;
use frontend::loader::{Layout, Library, load};
use fuzz::checkout::{std_reached, std_write};
use harness::jobs::ThreadExecutor;
use harness::sim::{Faults, Platform, Seed};

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const ROOT_PATH: &str = "/project/main.nl";

/// The paths under `std/` the loader reads for `source` over the whole of `std/`, sorted, and the codes of its
/// imports' diagnostics.
fn loaded_files(source: &str) -> (Vec<PathBuf>, Vec<Code>) {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform.files.write(Path::new(ROOT_PATH), source.as_bytes()).expect("the simulated file system writes");
    let layout =
        Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: PathBuf::from("/project") };
    let loaded = load(&platform, &ThreadExecutor::new(1), layout, Path::new(ROOT_PATH), backend::lower::spirv_compile);
    let paths = loaded.files.iter().map(|loaded_file| loaded.database.path(loaded_file.file));
    let mut paths: Vec<PathBuf> =
        paths.filter_map(|path| path.strip_prefix(LIBRARY_PATH).ok().map(Path::to_path_buf)).collect();
    paths.sort();
    (paths, loaded.imports_reported().iter().map(|import| import.diagnostic.code).collect())
}

#[test]
fn std_reached_is_what_the_loader_reads() {
    let unresolved = vec![Code::ImportUnresolved];
    let cases = [
        ("scope main;\n", Vec::new()),
        ("scope main;\n\nconst io := scope \"std/io\";\n", Vec::new()),
        ("scope main;\n\nconst meta := scope \"std/meta\";\n", Vec::new()),
        ("scope main;\n\nconst missing := scope \"std/no_such_file\";\n", unresolved.clone()),
        ("scope main;\n\nconst io := scope \"std//io\";\n", unresolved.clone()),
        ("scope main;\n\nconst io := scope \"std/./io\";\n", unresolved.clone()),
        ("scope main;\n\nconst io := scope \"std/io.old\";\n", unresolved),
    ];
    for (source, codes) in cases {
        let reached: Vec<PathBuf> =
            std_reached(&[source.as_bytes()]).iter().map(|(path, _)| path.to_path_buf()).collect();
        assert_eq!((reached, codes), loaded_files(source), "{source}");
    }
}
