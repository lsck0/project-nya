//! `importers.rs` over files alone: which paths are one file, and which file outside a program leads to one of it by
//! its imports, R-005.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use frontend::importers::{
    CanonicalFile, CanonicalFiles, ImportRoot, Importer, ImporterSearch, NamedTwice, RootsAsked, SearchEnd, StopCheck,
    file_named_twice, import_roots, importer_find,
};
use frontend::loader::{Layout, Library};
use frontend::project::Projects;
use harness::jobs::SimulatedExecutor;
use harness::sim::{Faults, Platform, Random, Seed};

const SEEDS: u64 = 300;
const FILES_MAX: u64 = 60;

fn platform(files: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the file writes");
    }
    platform
}

#[test]
fn paths_through_links_lead_to_one_file() {
    let platform = platform(&[("/project/shapes.nl", ""), ("/project/other.nl", "")]);
    for (target, link) in [("/project/shapes.nl", "/project/again.nl"), ("/project", "/link")] {
        platform.files.symlink(Path::new(target), Path::new(link)).expect("the link is made");
    }
    let mut canonical = CanonicalFiles::new(platform.files.as_ref());
    let shapes = canonical.file(Path::new("/project/shapes.nl"));
    for path in ["/project/again.nl", "/link/shapes.nl", "/link/again.nl"] {
        let file = canonical.file(Path::new(path));
        assert_eq!(file, shapes, "{path}");
        assert_eq!(canonical.path(&file), Path::new("/project/shapes.nl"));
    }
    assert_ne!(canonical.file(Path::new("/link/other.nl")), shapes);

    let paths = ["/link/other.nl", "/project/again.nl", "/project/other.nl", "/project/shapes.nl"].map(PathBuf::from);
    let program: Vec<CanonicalFile<'_>> = paths.iter().map(|path| canonical.file(path)).collect();
    let named = file_named_twice(&paths, &program, std::slice::from_ref(&shapes));
    assert_eq!(named, Some(NamedTwice { first: &paths[1], second: &paths[3] }), "the other file is no target");
}

/// The roots of what could import a file in `/project`, searched until `is_stopped`.
fn roots_found(platform: &Platform, is_stopped: StopCheck) -> Result<Vec<ImportRoot>, SearchEnd> {
    let asked = RootsAsked {
        projects: Projects::new(platform.files.as_ref(), Path::new("/toolchain")),
        declaring: BTreeSet::from([PathBuf::from("/project")]),
        home: None,
        folders: Vec::new(),
        is_stopped,
    };
    import_roots(&asked)
}

#[test]
fn a_file_that_several_links_lead_to_is_among_the_files_of_a_root_once() {
    let platform = platform(&[("/project/build.nl", ""), ("/project/a.nl", ""), ("/other/b.nl", ""), ("/other/c", "")]);
    let links = [
        ("/project/a.nl", "/project/again.nl"),
        ("/other/b.nl", "/project/out/one.nl"),
        ("/other/b.nl", "/project/out/two.nl"),
        ("/other/c", "/project/out/note"),
        ("/nowhere.nl", "/project/out/gone.nl"),
        ("/project/out/round.nl", "/project/out/round.nl"),
        ("/project", "/project/out/round"),
        ("/", "/project/out/top"),
        ("/other", "/project/other"),
        ("/project", "/other/project"),
    ];
    for (target, link) in links {
        platform.files.symlink(Path::new(target), Path::new(link)).expect("the link is made");
    }
    let root = |directory: &str, starts: &[&str]| ImportRoot {
        directory: directory.into(),
        starts: starts.iter().map(PathBuf::from).collect(),
    };
    let own = ["/project/a.nl", "/project/build.nl", "/project/out/one.nl"];
    let found = roots_found(&platform, Arc::new(|| false)).expect("every directory lists");
    assert_eq!(found, [root("/project", &own), root("/other", &["/other/b.nl"])]);
}

/// The searches look before each batch whether they are to end, and take none after.
#[test]
fn a_search_that_is_stopped_ends_with_the_batch_it_is_at() {
    const FILES: u64 = 640;
    let platform = platform(&[("/project/build.nl", "")]);
    for file in 0..FILES {
        let path = format!("/project/vendor/{}/made.nl", file);
        platform.files.write(Path::new(&path), b"scope made;\n").expect("the file writes");
    }
    // Stops at the look of that number, and counts them.
    let stop_at = |last: u64| {
        let looks = Arc::new(AtomicU64::new(0));
        let counted = looks.clone();
        let is_stopped: StopCheck = Arc::new(move || counted.fetch_add(1, Ordering::Relaxed) + 1 >= last);
        (is_stopped, looks)
    };
    let (is_stopped, looks) = stop_at(20);
    assert!(matches!(roots_found(&platform, is_stopped), Err(SearchEnd::Stopped)));
    assert_eq!(looks.load(Ordering::Relaxed), 20, "each directory is a look");

    let layout = Layout { library: Library::of_scopes("/toolchain", &["std"]), project: PathBuf::from("/project") };
    let find = |is_stopped: StopCheck| {
        let [root] = &roots_found(&platform, Arc::new(|| false)).expect("it lists")[..] else { panic!("one root") };
        let mut canonical = CanonicalFiles::new(platform.files.as_ref());
        let program = [canonical.file(Path::new("/project/build.nl"))];
        let search = ImporterSearch {
            layout: &layout,
            starts: root.starts.clone(),
            program: &program,
            targets: &program,
            origin: &program[0],
            is_own: true,
            name: "wanted",
            canonical: &mut canonical,
            is_stopped,
        };
        importer_find(&platform, &SimulatedExecutor::new(Seed(0)), search)
    };
    let (is_stopped, looks) = stop_at(u64::MAX);
    assert!(matches!(find(is_stopped), Ok(None)));
    let whole = looks.load(Ordering::Relaxed);
    let (is_stopped, looks) = stop_at(3);
    assert!(matches!(find(is_stopped), Err(SearchEnd::Stopped)));
    let stopped = looks.load(Ordering::Relaxed);
    assert!(stopped <= whole - 30, "{stopped} looks of {whole}");
}

/// Files with random imports, among them cycles, against the closure over them that a plain search finds.
#[test]
fn an_importer_is_found_exactly_where_imports_lead_from_a_file_with_the_name() {
    for seed in 0..SEEDS {
        let random = &mut Random::from_seed(Seed(seed));
        let count = 1 + random.below(FILES_MAX) as usize;
        let name = |file: usize| format!("file_{file:02}");
        let imports: Vec<Vec<usize>> =
            (0..count).map(|_| (0..random.below(3)).map(|_| random.below(count as u64) as usize).collect()).collect();
        let holds: Vec<bool> = (0..count).map(|_| random.below(8) == 0).collect();
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        for file in 0..count {
            let used = if holds[file] { "wanted" } else { "other" };
            let imported: String =
                imports[file].iter().map(|&to| format!("const a := scope \"{}\";\n", name(to))).collect();
            let text = format!("scope {};\n{imported}const b := {used};\n", name(file));
            let path = format!("/project/{}.nl", name(file));
            platform.files.write(Path::new(&path), text.as_bytes()).expect("the file writes");
        }

        // The first file declares the name, and is the program.
        let mut leads = vec![false; count];
        leads[0] = true;
        while let Some(found) = (0..count).find(|&file| !leads[file] && imports[file].iter().any(|&to| leads[to])) {
            leads[found] = true;
        }
        let expected = (1..count).find(|&file| leads[file] && holds[file]);

        let layout = Layout { library: Library::of_scopes("/toolchain", &["std"]), project: PathBuf::from("/project") };
        let mut roots = roots_found(&platform, Arc::new(|| false)).expect("the directory lists");
        let starts = roots.remove(0).starts;
        assert_eq!(starts.len(), count);
        let mut canonical = CanonicalFiles::new(platform.files.as_ref());
        let program = [canonical.file(Path::new("/project/file_00.nl"))];
        let search = ImporterSearch {
            layout: &layout,
            starts,
            program: &program,
            targets: &program,
            origin: &program[0],
            is_own: true,
            name: "wanted",
            canonical: &mut canonical,
            is_stopped: Arc::new(|| false),
        };
        let executor = SimulatedExecutor::new(Seed(seed));
        let found = importer_find(&platform, &executor, search).expect("every file reads");
        let expected = expected.map(|file| {
            let path = PathBuf::from(format!("/project/{}.nl", name(file)));
            Importer { path, of_program: false }
        });
        assert_eq!(found, expected, "seed {seed}: {imports:?} {holds:?}");
    }
}
