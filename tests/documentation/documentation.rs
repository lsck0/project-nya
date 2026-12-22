//! P2's gate for `nya doc`, R-006: a declaration's signature, `///` comment and examples as text, and one HTML page
//! per module from the `///` comments on exported declarations.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole, SimulatedEnvironment};

const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
const MAIN_PATH: &str = "/project/main.nl";
const GEOMETRY_PATH: &str = "/project/geometry.nl";
const DOC_DIRECTORY: &str = "/project/out/doc";
/// `add` documented with prose and a code block, `subtract` with its own comment.
const COUNTS: &str = "scope main;

/// Adds two counts.
/// Neither count may pass a million.
///
/// ```
/// let sum := add(1, 2);
/// ```
pub const add := fn(left: u32, right: u32) -> u32 {
    return left + right;
};

/// Subtracts the right count from the left.
pub const subtract := fn(left: u32, right: u32) -> u32 {
    return left - right;
};
";
const ADD_SIGNATURE: &str = "fn(left: u32, right: u32) -> u32";
const ADD_COMMENT: &[&str] = &["Adds two counts.", "Neither count may pass a million."];
const ADD_EXAMPLE: &str = "let sum := add(1, 2);";
const SUBTRACT_COMMENT: &str = "Subtracts the right count from the left.";
/// Two modules, each with an exported and a module-private documented declaration.
const MAIN: &str = "scope main;

const geometry := scope \"geometry\";

/// The area of the unit square.
pub const unit_area := fn() -> u32 {
    return geometry.area(1, 1);
};

/// Kept inside main.
const twice := fn() -> u32 {
    return unit_area() + unit_area();
};
";
const GEOMETRY: &str = "scope geometry;

/// The area of a rectangle.
pub const area := fn(width: u32, height: u32) -> u32 {
    return width * height;
};

/// Kept inside geometry.
const half := fn(value: u32) -> u32 {
    return value / 2;
};
";
const MAIN_EXPORTED_COMMENT: &str = "The area of the unit square.";
const GEOMETRY_EXPORTED_COMMENT: &str = "The area of a rectangle.";
const PRIVATE_COMMENT: &str = "Kept inside";

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names, and `sources`.
fn platform_with(sources: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    let files = RealFileSystem::new();
    for path in files.read_dir(Path::new(STD_SOURCE_DIRECTORY)).expect("std/ lists") {
        let name = path.file_name().expect("a std file has a name");
        let bytes = files.read(&path).expect("a std file reads");
        platform.files.write(&Path::new(STD_PATH).join(name), &bytes).expect("the simulated file system writes");
    }
    for (path, source) in sources {
        platform.files.write(Path::new(path), source.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

/// `nya <words>` from `/project`: the exit code and standard output.
fn doc_run(platform: &Platform, words: &[&str]) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let code = cli::run(&arguments, &platform);
    (code, String::from_utf8(console.output()).expect("the output is UTF-8"))
}

/// Every `.html` file under `directory`, with its text.
fn pages(files: &dyn FileSystem, directory: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in files.read_dir(&directory).unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()))
        {
            if files.read_dir(&entry).is_ok() {
                pending.push(entry);
            } else if entry.extension().is_some_and(|extension| extension == "html") {
                let text = String::from_utf8(files.read(&entry).expect("a page reads")).expect("a page is UTF-8");
                found.push((entry, text));
            }
        }
    }
    found
}

fn offset_of(output: &str, text: &str) -> usize {
    output.find(text).unwrap_or_else(|| panic!("`{text}` is printed:\n{output}"))
}

#[test]
fn r006_doc_prints_signature_comment_and_examples() {
    let platform = platform_with(&[(MAIN_PATH, COUNTS)]);
    let (code, output) = doc_run(&platform, &["doc", "main.add", "-format", "human"]);
    assert_eq!(code, 0, "nya doc main.add succeeds:\n{output}");
    let signature = offset_of(&output, ADD_SIGNATURE);
    let comment: Vec<usize> = ADD_COMMENT.iter().map(|line| offset_of(&output, line)).collect();
    let example = offset_of(&output, ADD_EXAMPLE);
    assert!(signature < comment[0] && comment[0] < comment[1] && comment[1] < example, "signature, comment, example");
    assert!(!output.contains(SUBTRACT_COMMENT), "only `add`'s comment:\n{output}");
}

#[test]
fn r006_doc_html_writes_one_page_per_module_of_exported_comments() {
    let platform = platform_with(&[(MAIN_PATH, MAIN), (GEOMETRY_PATH, GEOMETRY)]);
    let (code, output) = doc_run(&platform, &["doc", "+html"]);
    assert_eq!(code, 0, "nya doc +html succeeds:\n{output}");
    let pages = pages(platform.files.as_ref(), Path::new(DOC_DIRECTORY));
    let holding = |comment: &str| -> Vec<&PathBuf> {
        pages.iter().filter(|(_, text)| text.contains(comment)).map(|(path, _)| path).collect()
    };
    let main_pages = holding(MAIN_EXPORTED_COMMENT);
    let geometry_pages = holding(GEOMETRY_EXPORTED_COMMENT);
    assert_eq!(main_pages.len(), 1, "one page documents `main`: {main_pages:?}");
    assert_eq!(geometry_pages.len(), 1, "one page documents `geometry`: {geometry_pages:?}");
    assert_ne!(main_pages[0], geometry_pages[0], "each module has its own page");
    assert_eq!(holding(PRIVATE_COMMENT), Vec::<&PathBuf>::new(), "no page shows a declaration that is not `pub`");
}
