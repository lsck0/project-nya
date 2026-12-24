//! The examples' golden tests over the CLI, PROJECT_SPEC, Week 4: until P5 an example directory's root is its
//! `main.nl` and its expected output `main.expected`; `nya run` of every `examples/*/main.nl` prints exactly it,
//! `nya format +check` leaves `std/` and `examples/` as written, R-004, and `nya check` names an error's
//! `file:line:column`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{FileSystem, Platform, RealFileSystem, SimulatedConsole};

const EXAMPLES_DIRECTORY: &str = "examples";
const ROOT_FILE: &str = "main.nl";
const EXPECTED_FILE: &str = "main.expected";
/// Where each example is copied to build, so its `out/` is this test's alone and no other test's build of the
/// checkout's `examples/hello` races it.
const BUILD_DIRECTORY: &str = "target/examples";

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// Every example's root file, in path order.
fn example_roots() -> Vec<PathBuf> {
    let files = RealFileSystem::new();
    let mut roots: Vec<PathBuf> = files
        .read_dir(Path::new(EXAMPLES_DIRECTORY))
        .expect("examples/ lists")
        .into_iter()
        .map(|directory| directory.join(ROOT_FILE))
        .filter(|root| files.exists(root))
        .collect();
    roots.sort();
    roots
}

/// `nya run` of the root, copied under `BUILD_DIRECTORY`, on the real platform: its exit code and the text of its
/// `stdout` events.
fn example_run(root: &Path) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let name = root.parent().and_then(Path::file_name).expect("an example's directory has a name");
    let copy = Path::new(BUILD_DIRECTORY).join(name).join(ROOT_FILE);
    let source = platform.files.read(root).expect("the example reads");
    platform.files.write(&copy, &source).expect("the copy writes");
    let root_text = copy.to_string_lossy();
    let code = cli::run(&arguments(&["run", &root_text, "-format", "json"]), &platform);
    let output: String = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    (code, output)
}

#[test]
fn every_example_prints_its_expected_output() {
    let roots = example_roots();
    assert!(!roots.is_empty(), "examples/ holds an example");
    for root in roots {
        let expected_path = root.with_file_name(EXPECTED_FILE);
        let expected = RealFileSystem::new().read(&expected_path).expect("each example has its main.expected");
        let (code, output) = example_run(&root);
        assert_eq!(code, 0, "nya run {} exits 0", root.display());
        assert_eq!(
            output.as_bytes(),
            expected.as_slice(),
            "nya run {} prints {}",
            root.display(),
            expected_path.display()
        );
    }
}

#[test]
fn r004_format_check_leaves_std_and_examples_as_written() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let code = cli::run(&arguments(&["format", "+check", "lib/std", EXAMPLES_DIRECTORY]), &platform);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&console.error()));
}

#[test]
fn check_names_file_line_column() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let root = Path::new(BUILD_DIRECTORY).join("check").join(ROOT_FILE);
    let source = "scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.missing(\"x\");\n};\n";
    platform.files.write(&root, source.as_bytes()).expect("the source writes");
    let code = cli::run(&arguments(&["check", &root.to_string_lossy()]), &platform);
    assert_eq!(code, 1, "an unknown function is an error");
    let errors = String::from_utf8_lossy(&[console.output(), console.error()].concat()).into_owned();
    let place = format!("{}:6:8: error", root.display());
    assert!(errors.contains(&place), "{place} in {errors:?}");
    assert!(errors.contains("no function named `missing`"), "{errors:?}");
}
