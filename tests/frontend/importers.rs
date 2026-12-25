//! `importers.rs` over files alone: which paths are one file, and which file outside a program leads to one of it by
//! its imports, R-005.

use std::path::{Path, PathBuf};

use frontend::importers::{
    CanonicalFile, CanonicalFiles, ImporterSearch, NamedTwice, file_named_twice, importer_find, importers_possible,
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
        let projects = Projects::new(platform.files.as_ref(), Path::new("/toolchain"));
        let starts = importers_possible(projects, &layout.project).expect("the directory lists");
        assert_eq!(starts.len(), count);
        let mut canonical = CanonicalFiles::new(platform.files.as_ref());
        let program = [canonical.file(Path::new("/project/file_00.nl"))];
        let search = ImporterSearch {
            layout: &layout,
            starts,
            program: &program,
            targets: &program,
            name: "wanted",
            canonical: &mut canonical,
        };
        let executor = SimulatedExecutor::new(Seed(seed));
        let found = importer_find(&platform, &executor, search).expect("every file reads");
        let expected = expected.map(|file| PathBuf::from(format!("/project/{}.nl", name(file))));
        assert_eq!(found, expected, "seed {seed}: {imports:?} {holds:?}");
    }
}
