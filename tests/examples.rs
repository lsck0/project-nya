//! The glyphs prototype's five golden tests, a reference only: not a test target until week 4 rewrites this
//! file over the new CLI and declares it in Cargo.toml, PROJECT_SPEC, What is reused.

use std::path::Path;
use std::process::Command;

const NYA: &str = env!("CARGO_BIN_EXE_nya");
const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const SOURCE_DIRECTORIES: &[&str] = &["std", "examples"];

fn nya(arguments: &[&str]) -> std::process::Output {
    Command::new(NYA).args(arguments).current_dir(ROOT).output().expect("nya runs")
}

fn source_files(directory: &Path, files: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).expect("directory reads").flatten() {
        let path = entry.path();
        if path.is_dir() && path.file_name().is_some_and(|name| name != "out") {
            source_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "nl") {
            files.push(path.to_string_lossy().into_owned());
        }
    }
}

#[test]
fn r001_r002_hello_runs() {
    let output = nya(&["run", "examples/hello"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hello, world\n");
}

#[test]
fn r004_format_is_stable() {
    let output = nya(&["format", "--check", "std", "examples"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn r006_documentation_writes_pages() {
    let output = nya(&["doc", "examples/hello"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let page =
        std::fs::read_to_string(Path::new(ROOT).join("examples/hello/out/doc/std.io.html")).expect("page exists");
    assert!(page.contains("Writes `text` to standard output."));
}

#[test]
fn r007_tree_sitter_parses() {
    let mut files = Vec::new();
    for directory in SOURCE_DIRECTORIES {
        source_files(&Path::new(ROOT).join(directory), &mut files);
    }
    let grammar = Path::new(ROOT).join("editor/tree-sitter-nya");
    let Ok(generated) = Command::new("tree-sitter").arg("generate").current_dir(&grammar).status() else {
        eprintln!("tree-sitter is not on PATH, skipped");
        return;
    };
    assert!(generated.success());
    let parsed = Command::new("tree-sitter").args(["parse", "--quiet"]).args(&files).current_dir(&grammar).output();
    let parsed = parsed.expect("tree-sitter parse runs");
    assert!(parsed.status.success(), "{}", String::from_utf8_lossy(&parsed.stdout));
}

#[test]
fn check_names_file_line_column() {
    let directory = std::env::temp_dir().join(format!("nya-test-check-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("directory created");
    let source = "const io := scope \"std/io\";\n\nconst main := fn() {\n    io.missing(\"x\");\n};\n";
    std::fs::write(directory.join("main.nl"), source).expect("source written");
    let output = nya(&["check", directory.to_str().expect("utf-8 path")]);
    std::fs::remove_dir_all(&directory).expect("directory removed");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("main.nl:4:5: error: `io` has no function `missing`"));
}
