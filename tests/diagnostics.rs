//! One `.nl` and one `.expected` per diagnostic code under `tests/diagnostics/`, rendered `-format human` without
//! colour, R-145. `NYA_BLESS=1 cargo test --test diagnostics` rewrites every `.expected` from the current output.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole};

const GOLDEN_DIRECTORY: &str = "tests/diagnostics";
const FIRST_CODE: &str = "N0001";

fn golden_render(path: &Path, source: &[u8]) -> Vec<u8> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::simulated(Seed(0), Faults::NONE) };
    platform.files.write(path, source).expect("the simulated file system writes");
    let path_text = path.to_string_lossy().into_owned();
    cli::run(&["check".to_owned(), path_text, "-format".to_owned(), "human".to_owned()], &platform);
    console.output()
}

#[test]
fn r145_runner_reads_every_golden() {
    let platform = Platform::real();
    let bless = platform.environment.variable("NYA_BLESS").is_some_and(|value| value == "1");
    let files = RealFileSystem::new();
    let sources: Vec<PathBuf> = files
        .read_dir(Path::new(GOLDEN_DIRECTORY))
        .expect("tests/diagnostics lists")
        .into_iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "nl"))
        .collect();
    assert!(
        sources.iter().any(|path| path.file_stem().is_some_and(|stem| stem == FIRST_CODE)),
        "{FIRST_CODE}, the missing scope line, has its golden"
    );
    let mut differences = Vec::new();
    for source_path in &sources {
        let source = files.read(source_path).expect("the golden source reads");
        let rendered = golden_render(source_path, &source);
        assert!(!rendered.is_empty(), "{} renders a diagnostic", source_path.display());
        let expected_path = source_path.with_extension("expected");
        if bless {
            files.write(&expected_path, &rendered).expect("the expected output writes");
            continue;
        }
        let expected = files.read(&expected_path).unwrap_or_default();
        if expected != rendered {
            differences.push(format!(
                "{}:\n--- expected\n{}--- rendered\n{}",
                source_path.display(),
                String::from_utf8_lossy(&expected),
                String::from_utf8_lossy(&rendered)
            ));
        }
    }
    assert!(differences.is_empty(), "goldens differ:\n{}", differences.join("\n"));
}
