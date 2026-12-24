//! The examples' golden tests over the CLI, PROJECT_SPEC, Week 4: until P5 an example directory's root is its
//! `main.nl` and its expected output `main.expected`; `nya run` of every `examples/*/main.nl` prints exactly it, but
//! for those of `WAITING` and `OPENING_A_WINDOW`, each of which a gate test starts, and `DRAWING_EXAMPLE`;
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
const REQUIREMENTS_FILE: &str = "tests/requirements.toml";
const TODO_FILE: &str = "docs/TODO.md";
const BANNER_PATH: &str = "assets/logos/nya.txt";

/// An example that `every_example_prints_its_expected_output` does not run, and the gate test that starts it.
#[derive(Clone, Copy)]
struct GatedExample {
    name: &'static str,
    gate_test: &'static str,
}

/// The examples that wait for the phase of their gate test. Once it has passed the row goes, and the example runs with
/// the others.
const WAITING: &[GatedExample] =
    &[GatedExample { name: "hello_cli", gate_test: "tests/examples.rs::r178_hello_cli_greets_whom_its_flag_names" }];

/// The examples that open a window. `tests/shipped/` starts them for good, where no window reaches the desktop:
/// `hello_sdl` on an offscreen driver, `hello_raylib` without a display, where it draws nothing.
const OPENING_A_WINDOW: &[GatedExample] = &[
    GatedExample {
        name: "hello_raylib",
        gate_test: "tests/shipped/main.rs::r403_hello_raylib_holds_its_font_and_ends_with_an_error_without_a_display",
    },
    GatedExample {
        name: "hello_sdl",
        gate_test: "tests/shipped/main.rs::r093_hello_sdl_draws_its_shaders_until_it_is_told_to_quit",
    },
];

/// The example that draws in a window in every phase, which no gate test holds: `tests/shipped/main.rs` runs it on an
/// offscreen driver.
const DRAWING_EXAMPLE: &str = "triangle";

/// Embeds one of the repository's assets from beside `assets/` and writes its bytes.
const EMBEDDING_PROGRAM: &str = r#"scope main;

const file := scope "std/file";

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const BANNER := file.embed("assets/logos/nya.txt");

const main := fn() {
    write(1, BANNER.start, BANNER.count);
};
"#;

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

/// The name of an example's directory, given its root file.
fn example_name(root: &Path) -> &str {
    root.parent().and_then(Path::file_name).and_then(|name| name.to_str()).expect("an example's directory has a name")
}

/// The file an example embeds, as a path from the repository's root.
fn example_asset(name: &str) -> Option<&'static str> {
    (name == "hello_cli").then_some(BANNER_PATH)
}

/// `nya run` of an example copied into `directory`: its exit code and what it prints. One that embeds an asset stands
/// there in a project with the asset at the same place, since a file embeds only what its project holds, R-105.
fn example_run(root: &Path, directory: &Path, program_arguments: &[&str]) -> (u8, String) {
    let name = example_name(root);
    let Some(asset) = example_asset(name) else {
        let copy = directory.join(ROOT_FILE);
        file_copy(root, &copy);
        return program_run(&copy, program_arguments);
    };
    file_copy(root, &directory.join(root));
    file_copy(Path::new(asset), &directory.join(asset));
    let build = format!(
        "scope build;\n\nconst build := scope \"std/build\";\n\nconst main := fn(builder: *mut build.Builder) {{\n    \
         build.add_executable(builder, .{{ name = \"{name}\", root = \"{}\" }});\n    \
         build.grant_all(builder);\n}};\n",
        root.display()
    );
    RealFileSystem::new().write(&directory.join("build.nl"), build.as_bytes()).expect("build.nl writes");
    program_run(directory, program_arguments)
}

fn file_copy(from: &Path, to: &Path) {
    let files = RealFileSystem::new();
    let bytes = files.read(from).unwrap_or_else(|error| panic!("{} reads: {error}", from.display()));
    files.write(to, &bytes).unwrap_or_else(|error| panic!("{} writes: {error}", to.display()));
}

/// `nya run` of a file or a project on the real platform, `program_arguments` handed to the program: its exit code and
/// the text of its `stdout` events.
fn program_run(path: &Path, program_arguments: &[&str]) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let path = path.to_string_lossy();
    let command = [&["run", &path, "-format", "json", "--"], program_arguments].concat();
    let code = cli::run(&arguments(&command), &platform);
    let output: String = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    (code, output)
}

fn text_read(path: &str) -> String {
    let bytes = RealFileSystem::new().read(Path::new(path)).unwrap_or_else(|error| panic!("{path} reads: {error}"));
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{path} is UTF-8: {error}"))
}

/// The phase in the header of `docs/TODO.md`.
fn current_phase_read() -> String {
    let todo = text_read(TODO_FILE);
    let phase = todo.lines().find_map(|line| line.strip_prefix("phase: ")).expect("the header names the phase");
    phase.to_owned()
}

/// The phase `tests/requirements.toml` lists the test with.
fn listed_phase_read(test: &str) -> String {
    let requirements: toml::Table = text_read(REQUIREMENTS_FILE).parse().expect("the requirements parse");
    let entry = requirements
        .values()
        .filter_map(|requirement| requirement.get("tests")?.as_array())
        .flatten()
        .find(|entry| entry.get("test").and_then(toml::Value::as_str) == Some(test))
        .unwrap_or_else(|| panic!("{REQUIREMENTS_FILE} lists {test}"));
    entry.get("phase").and_then(toml::Value::as_str).expect("a listed test has its phase").to_owned()
}

/// What phases compare by: the number, then the letter of `P1a` and `P1b`.
fn phase_order(phase: &str) -> (u32, &str) {
    let number_and_letter = phase.strip_prefix('P').expect("a phase starts with P");
    let letter = number_and_letter.trim_start_matches(|character: char| character.is_ascii_digit());
    let number = &number_and_letter[..number_and_letter.len() - letter.len()];
    (number.parse().expect("a phase has a number"), letter)
}

#[test]
fn every_example_prints_its_expected_output() {
    let current_phase = current_phase_read();
    for example in WAITING {
        let gate_phase = listed_phase_read(example.gate_test);
        let is_waiting = phase_order(&gate_phase) >= phase_order(&current_phase);
        assert!(is_waiting, "{} waits for {gate_phase}, which passed: its row goes", example.name);
    }
    for example in OPENING_A_WINDOW {
        listed_phase_read(example.gate_test);
    }

    let mut run_elsewhere: Vec<&str> =
        [WAITING, OPENING_A_WINDOW].concat().iter().map(|example| example.name).collect();
    run_elsewhere.push(DRAWING_EXAMPLE);
    let is_run_elsewhere = |root: &PathBuf| run_elsewhere.contains(&example_name(root));
    let (skipped, roots): (Vec<PathBuf>, Vec<PathBuf>) = example_roots().into_iter().partition(is_run_elsewhere);
    assert!(!roots.is_empty(), "examples/ holds an example");
    assert_eq!(
        skipped.len(),
        run_elsewhere.len(),
        "each example run elsewhere is in examples/, one row each: {skipped:?}"
    );
    for root in roots {
        let expected_path = root.with_file_name(EXPECTED_FILE);
        let expected = RealFileSystem::new().read(&expected_path).expect("each example has its main.expected");
        let (code, output) = example_run(&root, &Path::new(BUILD_DIRECTORY).join(example_name(&root)), &[]);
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

/// R-105 over the checkout's own `std/file`: a program of one file bakes an asset beside it into its executable.
#[test]
fn r105_a_program_embeds_an_asset_through_the_checkouts_std_file() {
    let project = Path::new(BUILD_DIRECTORY).join("embedding");
    let root = project.join(ROOT_FILE);
    RealFileSystem::new().write(&root, EMBEDDING_PROGRAM.as_bytes()).expect("the program writes");
    file_copy(Path::new(BANNER_PATH), &project.join(BANNER_PATH));
    let banner = RealFileSystem::new().read(Path::new(BANNER_PATH)).expect("the banner reads");
    let (code, output) = program_run(&root, &[]);
    assert_eq!((code, output.as_bytes()), (0, banner.as_slice()));
}

#[test]
fn r178_hello_cli_greets_whom_its_flag_names() {
    let root = Path::new(EXAMPLES_DIRECTORY).join("hello_cli").join(ROOT_FILE);
    let directory = Path::new(BUILD_DIRECTORY).join("hello_cli_flags");
    let expected = RealFileSystem::new().read(&root.with_file_name(EXPECTED_FILE)).expect("it has its main.expected");
    let greets_all = String::from_utf8(expected).expect("the output is UTF-8");
    let greets_nya = greets_all.replace("hello, world", "hello, nya");
    assert_eq!(example_run(&root, &directory, &[]), (0, greets_all));
    assert_eq!(example_run(&root, &directory, &["-name", "nya"]), (0, greets_nya));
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
