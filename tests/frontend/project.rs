//! Projects over generated directories, R-442: a project's walk finds the files whose search upward ends at it, but for
//! those below what no walk enters, so no file is among the files of two projects.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use frontend::importers::{RootsAsked, import_roots};
use frontend::loader::{Layout, Library, import_files, import_resolve};
use frontend::project::{Projects, scope_files};
use harness::sim::{Faults, Platform, Random, Seed};

const SEEDS: u64 = 500;
const FILES_MAX: u64 = 14;
const NAMES: &[&str] = &["a", "b", "vendor", "out", ".hidden"];
const FILE_NAMES: &[&str] = &["one.nl", "main.nl", "build.nl", "notes.txt"];

/// Files below `/home` with the `build.nl` of projects among them.
fn platform_generated(random: &mut Random) -> (Platform, BTreeSet<PathBuf>) {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let mut written = BTreeSet::new();
    for _ in 0..=random.below(FILES_MAX) {
        let mut path = PathBuf::from("/home");
        for _ in 0..random.below(5) {
            path.push(NAMES[random.below(NAMES.len() as u64) as usize]);
        }
        path.push(FILE_NAMES[random.below(FILE_NAMES.len() as u64) as usize]);
        platform.files.write(&path, b"scope one;\n").expect("the file writes");
        written.insert(path);
    }
    (platform, written)
}

/// Whether a walk may reach the file from `directory`: no entry on the way is hidden, `vendor/` or `out/`.
fn is_reachable(file: &Path, directory: &Path) -> bool {
    let below = file.strip_prefix(directory).expect("a file lies below its project");
    let is_open = |name: &str| !name.starts_with('.') && name != "vendor" && name != "out";
    below.iter().all(|name| is_open(&name.to_string_lossy()))
}

#[test]
fn r442_a_file_is_among_the_files_of_its_own_project_alone() {
    for seed in 0..SEEDS {
        let (platform, written) = platform_generated(&mut Random::from_seed(Seed(seed)));
        let projects = Projects::new(platform.files.as_ref(), Path::new("/toolchain"));
        let sources: Vec<&PathBuf> =
            written.iter().filter(|path| path.extension().is_some_and(|extension| extension == "nl")).collect();
        let directories: BTreeSet<&Path> = written.iter().flat_map(|path| path.ancestors().skip(1)).collect();
        for directory in directories {
            let walked: BTreeSet<PathBuf> =
                projects.sources(directory, directory).expect("every directory lists").into_iter().collect();
            let is_own = |file: &&PathBuf| {
                let place = projects.file_place(file, Path::new("/"));
                place.is_in_project && place.directory == directory && is_reachable(file, directory)
            };
            let own: BTreeSet<PathBuf> = sources.iter().copied().filter(is_own).cloned().collect();
            assert_eq!(walked, own, "seed {seed}, {}: {written:?}", directory.display());
            // The index's range says of each file what its listing did.
            let scopes = scope_files(projects, directory);
            for file in &sources {
                assert_eq!(scopes.range.holds(file), scopes.files.contains(file), "seed {seed}, {}", file.display());
            }
        }
    }
}

/// A repository is no border: its files belong to the `build.nl` above it, whose walk finds them.
#[test]
fn r442_a_repository_alone_makes_no_project() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for file in ["build.nl", "main.nl", "tools/.git/HEAD", "tools/one.nl"] {
        platform.files.write(&Path::new("/project").join(file), b"scope one;\n").expect("the file writes");
    }
    let projects = Projects::new(platform.files.as_ref(), Path::new("/toolchain"));
    let place = projects.file_place(Path::new("/project/tools/one.nl"), Path::new("/"));
    assert!(place.is_in_project);
    assert_eq!(place.directory, Path::new("/project"));
    let sources = projects.sources(Path::new("/project"), Path::new("/project")).expect("the project lists");
    assert_eq!(sources, ["/project/build.nl", "/project/main.nl", "/project/tools/one.nl"].map(PathBuf::from));
}

/// The toolchain's folders are projects by their place, with a `build.nl` or without one, so a checkout around them that
/// is a project leaves their files out, of its walk and of a scope it imports.
#[test]
fn r442_a_folder_of_the_toolchain_is_a_project_by_its_place() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let files =
        ["lib/std/build.nl", "lib/std/time/clock.nl", "lib/engine/window.nl", "lib/engine/ui/index.nl", "tool.nl"];
    for file in files.into_iter().chain(["build.nl"]) {
        platform.files.write(&Path::new("/checkout").join(file), b"scope one;\n").expect("the file writes");
    }
    let projects = Projects::new(platform.files.as_ref(), Path::new("/checkout/lib"));
    let project = |file: &str| projects.file_place(Path::new(file), Path::new("/checkout")).directory;
    assert_eq!(project("lib/std/time/clock.nl"), Path::new("/checkout/lib/std"));
    assert_eq!(project("lib/engine/ui/index.nl"), Path::new("/checkout/lib/engine"));
    assert_eq!(project("tool.nl"), Path::new("/checkout"));
    let sources = |directory: &str| {
        let directory = Path::new("/checkout").join(directory);
        projects.sources(&directory, &directory).expect("the directory lists")
    };
    let paths =
        |files: &[&str]| -> Vec<PathBuf> { files.iter().map(|file| Path::new("/checkout").join(file)).collect() };
    assert_eq!(sources(""), paths(&["build.nl", "tool.nl"]));
    assert_eq!(sources("lib/std"), paths(&["lib/std/build.nl", "lib/std/time/clock.nl"]));
    assert_eq!(sources("lib/engine"), paths(&["lib/engine/ui/index.nl", "lib/engine/window.nl"]));
    assert_eq!(projects.sources_below(Path::new("/checkout")).expect("it lists"), paths(&["build.nl", "tool.nl"]));
    assert_eq!(scope_files(projects, Path::new("/checkout")).files, paths(&["build.nl", "tool.nl"]));

    let library = Library::of_scopes("/checkout/lib", &["engine", "std"]);
    let layout = Layout { library, project: "/checkout".into() };
    let import = import_resolve(&layout, "lib").expect("a path of the project");
    assert_eq!(import_files(projects, import), Vec::<PathBuf>::new());
}

/// What a rename looks into: every source whose imports resolve from a project around the file, wherever it lies below
/// it.
#[test]
fn the_files_everywhere_in_a_project_are_those_whose_imports_resolve_from_it() {
    for seed in 0..SEEDS {
        let (platform, written) = platform_generated(&mut Random::from_seed(Seed(seed)));
        let projects = Projects::new(platform.files.as_ref(), Path::new("/toolchain"));
        let place = |file: &Path| projects.file_place(file, Path::new("/"));
        for build in written.iter().filter(|path| path.ends_with("build.nl")) {
            let directory = build.parent().expect("a file stands in a directory");
            let is_own = |file: &&PathBuf| {
                file.extension().is_some_and(|extension| extension == "nl") && place(file).directory == directory
            };
            let own: Vec<PathBuf> = written.iter().filter(is_own).cloned().collect();
            let asked = RootsAsked {
                projects,
                edited: BTreeSet::new(),
                declaring: BTreeSet::from([directory.to_path_buf()]),
                home: None,
                folders: Vec::new(),
                is_stopped: Arc::new(|| false),
            };
            let roots = import_roots(&asked).expect("every directory lists");
            let found = roots.iter().find(|root| root.directory == directory).expect("it is a project");
            assert_eq!(found.starts, own, "seed {seed}, {}: {written:?}", directory.display());
            assert!(roots.iter().all(|root| directory.starts_with(&root.directory)), "no link leads from another");
        }
    }
}

/// How deep directories nest is the input's to say, so it may use up no stack.
#[test]
fn a_walk_goes_down_any_number_of_directories() {
    const DEPTH: usize = 12_000;
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let deep = Path::new("/home").join("a/".repeat(DEPTH)).join("one.nl");
    platform.files.write(&deep, b"scope one;\n").expect("the file writes");
    let projects = Projects::new(platform.files.as_ref(), Path::new("/toolchain"));
    assert_eq!(projects.sources_below(Path::new("/home")).expect("every directory lists"), [deep]);
}
