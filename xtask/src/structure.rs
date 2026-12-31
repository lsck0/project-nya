//! `cargo xtask structure`: every file held to the layout, PROJECT_SPEC, File system structure. `structure_run` runs
//! these checks:
//!
//! 1. `layout::layout_check` compares the tracked files with the trees of the specification.
//! 2. `mutant_files_check` finds a file for each pattern of a `[mutants.<crate>]` row.
//! 3. For each Rust file, `test_mirror_check` finds its tests, `disallowed_allow_check` refuses an `allow` of a
//!    disallowed list, and `llvm_names_check` the name of an LLVM crate outside `crates/nya_native`.
//! 4. For each `Cargo.toml`, `manifest_check` asks for exact versions and for LLVM in that one crate.

use std::fs;
use std::path::Path;

use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::Visit;

use crate::{BUDGETS_PATH, Failures, arguments_end, file_read, files_collect, layout, lines, toml_parse};

/// The files that may lift the disallowed lists, each by one file-level `#![allow]`, beside every `build.rs`: the
/// harness's two and the gate benches, whose `main!` gungraun expands, COMPILER_SPEC, Deterministic simulation with
/// seeds and faults.
const DISALLOWED_EXEMPT: &[&str] = &[
    "crates/harness/src/sim.rs",
    "crates/harness/src/jobs.rs",
    "benches/compile_frontend_ir.rs",
    "benches/hot_reload_ir.rs",
];

const DISALLOWED_LINT_PREFIX: &str = "disallowed_";
const DEPENDENCY_TABLES: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];

/// `structure` fails a source of `crates/` without its `tests/<crate>/<part>.rs`, an `allow` of a disallowed list
/// outside the exempt files, a source or `Cargo.toml` naming an LLVM crate outside `crates/nya_native`, and a
/// dependency of any `Cargo.toml` without an exact `=` version.
pub fn structure_run(arguments: &[String]) -> Result<(), Failures> {
    arguments_end("structure", arguments)?;
    let mut files = Vec::new();
    files_collect(Path::new("."), &mut files).map_err(|error| Failures::one("structure", ".", error))?;
    let mut failures = layout::layout_check(Path::new("."))?;
    let mut paths = Vec::new();
    for file in &files {
        paths.push(file.strip_prefix(".").unwrap_or(file).to_string_lossy().replace('\\', "/"));
    }
    if paths.iter().any(|path| path == BUDGETS_PATH) {
        mutant_files_check(&toml_parse(BUDGETS_PATH, &file_read(BUDGETS_PATH)?)?, &paths, &mut failures);
    }
    for path in paths {
        if path.ends_with(".rs") {
            test_mirror_check(&path, &mut failures);
            disallowed_allow_check(&path, &mut failures);
            llvm_names_check(&path, &mut failures);
        } else if path == "Cargo.toml" || path.ends_with("/Cargo.toml") {
            manifest_check(&path, &mut failures);
        }
    }
    failures.into_result()
}

/// Each pattern under `files` in a `[mutants.<crate>]` row matches a file, or the mutation step passes over sources that
/// moved without a word.
fn mutant_files_check(budgets: &toml::Table, paths: &[String], failures: &mut Failures) {
    let Some(rows) = budgets.get("mutants").and_then(toml::Value::as_table) else { return };
    for (name, row) in rows {
        let patterns = row.get("files").and_then(toml::Value::as_array).map(Vec::as_slice).unwrap_or_default();
        if patterns.is_empty() {
            failures.push("structure", BUDGETS_PATH, format!("[mutants.{name}] names no files"));
        }
        for pattern in patterns.iter().filter_map(toml::Value::as_str) {
            if !paths.iter().any(|path| lines::glob_matches(pattern, path)) {
                failures.push("structure", pattern, format!("in [mutants.{name}] of {BUDGETS_PATH} matches no file"));
            }
        }
    }
}

/// A crate whose tests live in another crate's directory, since only that crate calls it, PROJECT_SPEC, File system
/// structure.
pub struct TestDirectoryOwner {
    pub crate_name: &'static str,
    pub owner: &'static str,
}

pub const TEST_DIRECTORY_OWNERS: &[TestDirectoryOwner] =
    &[TestDirectoryOwner { crate_name: "nya_native", owner: "backend" }];

/// A source without a test file of its own name, tested through what calls it, PROJECT_SPEC, File system structure.
struct SourceTestedByCaller {
    source: &'static str,
    tests: &'static str,
}

const SOURCES_TESTED_BY_CALLERS: &[SourceTestedByCaller] = &[
    SourceTestedByCaller { source: "crates/nya_native/src/llvm.rs", tests: "tests/backend/codegen_llvm.rs" },
    SourceTestedByCaller { source: "crates/nya_native/src/signal.rs", tests: "tests/cli/executable.rs" },
];

fn test_mirror_check(path: &str, failures: &mut Failures) {
    if let Some(mirror) = test_mirror(path)
        && !Path::new(&mirror).exists()
    {
        failures.push("structure", path, format!("has no {mirror}"));
    }
}

/// The test file a source of `crates/<crate>/src/` needs, `tests/<crate>/<part>.rs` or its caller's; none for a crate
/// root or a file under `bin/`.
fn test_mirror(path: &str) -> Option<String> {
    let (crate_name, part) = path.strip_prefix("crates/")?.split_once("/src/")?;
    if matches!(part, "lib.rs" | "main.rs") || part.starts_with("bin/") {
        return None;
    }
    if let Some(by_caller) = SOURCES_TESTED_BY_CALLERS.iter().find(|by_caller| by_caller.source == path) {
        return Some(by_caller.tests.to_owned());
    }
    let moved = TEST_DIRECTORY_OWNERS.iter().find(|moved| moved.crate_name == crate_name);
    let directory = moved.map_or(crate_name, |moved| moved.owner);
    Some(format!("tests/{directory}/{part}"))
}

fn disallowed_allow_check(path: &str, failures: &mut Failures) {
    if disallowed_exempt(path) {
        return;
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return failures.push("structure", path, error),
    };
    let lines = match disallowed_allow_lines(&text) {
        Ok(lines) => lines,
        Err(reason) => return failures.push("structure", path, reason),
    };
    for line in lines {
        failures.push(
            "structure",
            format!("{path}:{line}"),
            "lifts a disallowed list outside the exempt files of COMPILER_SPEC, Deterministic simulation",
        );
    }
}

fn disallowed_exempt(path: &str) -> bool {
    DISALLOWED_EXEMPT.contains(&path) || path.ends_with("/build.rs") || path == "build.rs"
}

fn disallowed_allow_lines(text: &str) -> Result<Vec<usize>, String> {
    let file = syn::parse_file(text).map_err(|error| format!("does not parse: {error}"))?;
    let mut allows = DisallowedAllows::default();
    allows.visit_file(&file);
    Ok(allows.lines)
}

/// The lines of the `allow` and `expect` attributes naming a disallowed list.
#[derive(Default)]
struct DisallowedAllows {
    lines: Vec<usize>,
}

impl Visit<'_> for DisallowedAllows {
    fn visit_attribute(&mut self, attribute: &syn::Attribute) {
        if let syn::Meta::List(list) = &attribute.meta {
            let lifts = list.path.is_ident("allow") || list.path.is_ident("expect");
            if lifts && list.tokens.to_string().contains(DISALLOWED_LINT_PREFIX) {
                self.lines.push(attribute.span().start().line);
            }
        }
        syn::visit::visit_attribute(self, attribute);
    }
}

/// The one crate that may name LLVM's crates, so an LLVM upgrade edits it alone, COMPILER_SPEC, Source layout.
const LLVM_CRATE_DIRECTORY: &str = "crates/nya_native/";
const LLVM_CRATES: &[&str] = &["inkwell", "llvm_sys"];

fn llvm_crate(name: &str) -> bool {
    LLVM_CRATES.contains(&name.replace('-', "_").as_str())
}

fn llvm_names_check(path: &str, failures: &mut Failures) {
    if path.starts_with(LLVM_CRATE_DIRECTORY) {
        return;
    }
    let tokens = fs::read_to_string(path)
        .map_err(|error| error.to_string())
        .and_then(|text| text.parse::<TokenStream>().map_err(|error| format!("does not lex: {error}")));
    let mut lines = Vec::new();
    match tokens {
        Ok(tokens) => llvm_lines_collect(tokens, &mut lines),
        Err(reason) => return failures.push("structure", path, reason),
    }
    lines.dedup();
    for line in lines {
        failures.push("structure", format!("{path}:{line}"), "names an LLVM crate outside crates/nya_native");
    }
}

/// The lines of `tokens` naming an LLVM crate, macro bodies included, comments and string literals not.
fn llvm_lines_collect(tokens: TokenStream, lines: &mut Vec<usize>) {
    for token in tokens {
        match token {
            TokenTree::Ident(name) if llvm_crate(&name.to_string()) => lines.push(name.span().start().line),
            TokenTree::Group(group) => llvm_lines_collect(group.stream(), lines),
            _ => {}
        }
    }
}

fn manifest_check(path: &str, failures: &mut Failures) {
    let manifest = match file_read(path).and_then(|text| toml_parse(path, &text)) {
        Ok(manifest) => manifest,
        Err(manifest_failures) => return failures.lines.extend(manifest_failures.lines),
    };
    manifest_dependencies_check(path, &manifest, failures);
}

fn manifest_dependencies_check(path: &str, manifest: &toml::Table, failures: &mut Failures) {
    let workspace = manifest.get("workspace").and_then(toml::Value::as_table);
    // The tables that may hold dependencies: the manifest's own, the workspace's and each platform's.
    let mut owners = vec![manifest];
    owners.extend(workspace);
    if let Some(platforms) = manifest.get("target").and_then(toml::Value::as_table) {
        owners.extend(platforms.values().filter_map(toml::Value::as_table));
    }
    for owner in owners {
        let is_workspace = workspace.is_some_and(|workspace| std::ptr::eq(owner, workspace));
        for key in DEPENDENCY_TABLES {
            let Some(dependencies) = owner.get(*key).and_then(toml::Value::as_table) else { continue };
            dependency_table_check(path, dependencies, failures);
            if path.starts_with(LLVM_CRATE_DIRECTORY) {
                continue;
            }
            for name in llvm_dependencies(dependencies) {
                // The workspace's table only pins a version, but a name it gives an LLVM crate would hide that crate
                // from the check of each `workspace = true` entry and source.
                if !is_workspace || !llvm_crate(name) {
                    failures.push("structure", path, format!("depends on {name}, an LLVM crate of crates/nya_native"));
                }
            }
        }
    }
}

/// The dependencies of `table` on an LLVM crate, by its name or under another through `package`.
fn llvm_dependencies(table: &toml::Table) -> impl Iterator<Item = &str> {
    table
        .iter()
        .filter(|(name, dependency)| {
            llvm_crate(name) || dependency.get("package").and_then(toml::Value::as_str).is_some_and(llvm_crate)
        })
        .map(|(name, _)| name.as_str())
}

fn dependency_table_check(path: &str, table: &toml::Table, failures: &mut Failures) {
    for (name, dependency) in table {
        if !dependency_is_pinned(dependency) {
            failures.push("structure", path, format!("pins {name} without an exact =<major>.<minor>.<patch> version"));
        }
    }
}

/// Whether a dependency names an exact version, or leaves it to the workspace or to a path.
fn dependency_is_pinned(dependency: &toml::Value) -> bool {
    match dependency {
        toml::Value::String(version) => version_is_exact(version),
        toml::Value::Table(fields) => match fields.get("version").and_then(toml::Value::as_str) {
            Some(version) => version_is_exact(version),
            None => {
                let is_inherited = fields.get("workspace").and_then(toml::Value::as_bool) == Some(true);
                is_inherited || fields.contains_key("path")
            }
        },
        _ => false,
    }
}

/// `=<major>.<minor>.<patch>`, a pre-release or build suffix allowed.
fn version_is_exact(version: &str) -> bool {
    let Some(version) = version.strip_prefix('=') else { return false };
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutant_files_check_fails_a_pattern_without_a_file() {
        let rows =
            "[mutants.a]\nfiles = [\"a/check.rs\", \"a/check/*.rs\", \"a/resolve.rs\"]\n[mutants.b]\nsurvivors = 0.0\n";
        let paths = ["a/check.rs", "a/check/uses.rs"].map(str::to_owned);
        let judged = |rows: &str| {
            let mut failures = Failures::default();
            mutant_files_check(&rows.parse().expect("the rows parse"), &paths, &mut failures);
            failures.lines
        };
        let expected = [
            "ci: FAIL structure a/resolve.rs in [mutants.a] of benches/budgets.toml matches no file",
            "ci: FAIL structure benches/budgets.toml [mutants.b] names no files",
        ];
        assert_eq!(judged(rows), expected);
        assert!(judged("[mutants.a]\nfiles = [\"a/check/*.rs\"]\n").is_empty());
    }

    #[test]
    fn test_mirror_names_the_tests_part_of_each_source() {
        assert_eq!(test_mirror("crates/harness/src/sim.rs").as_deref(), Some("tests/harness/sim.rs"));
        assert_eq!(test_mirror("crates/frontend/src/syntax.rs").as_deref(), Some("tests/frontend/syntax.rs"));
        assert_eq!(test_mirror("crates/nya_native/src/facade.rs").as_deref(), Some("tests/backend/facade.rs"));
        assert_eq!(test_mirror("crates/nya_native/src/signal.rs").as_deref(), Some("tests/cli/executable.rs"));
        for skipped in [
            "crates/cli/src/lib.rs",
            "crates/nya/src/main.rs",
            "crates/cli/src/bin/nya-sim.rs",
            "crates/harness/build.rs",
            "benches/inputs.rs",
            "xtask/src/main.rs",
        ] {
            assert_eq!(test_mirror(skipped), None, "{skipped}");
        }
    }

    #[test]
    fn test_mirror_check_fails_a_missing_mirror() {
        let mut failures = Failures::default();
        test_mirror_check("crates/absent/src/part.rs", &mut failures);
        assert_eq!(failures.lines, ["ci: FAIL structure crates/absent/src/part.rs has no tests/absent/part.rs"]);
    }

    #[test]
    fn disallowed_exempt_takes_the_listed_files_and_build_scripts_only() {
        for exempt in [
            "crates/harness/src/sim.rs",
            "crates/harness/src/jobs.rs",
            "benches/compile_frontend_ir.rs",
            "benches/hot_reload_ir.rs",
            "crates/nya_native/build.rs",
            "build.rs",
        ] {
            assert!(disallowed_exempt(exempt), "{exempt}");
        }
        for checked in [
            "crates/harness/src/log.rs",
            "crates/harness/src/trace.rs",
            "crates/cli/src/lib.rs",
            "benches/inputs.rs",
            "rebuild.rs",
        ] {
            assert!(!disallowed_exempt(checked), "{checked}");
        }
    }

    #[test]
    fn disallowed_allow_lines_finds_a_lifted_list() {
        let lines = disallowed_allow_lines("//! A crate.\n\n#![allow(clippy::disallowed_types)]\n\nfn kept() {}\n");
        assert_eq!(lines, Ok(vec![3]));
        assert_eq!(disallowed_allow_lines("#![allow(dead_code)]\nfn kept() {}\n"), Ok(Vec::new()));
        assert!(disallowed_allow_lines("fn broken(").is_err());
    }

    #[test]
    fn llvm_lines_collect_finds_names_in_code_and_macros_only() {
        let text =
            "// inkwell\nuse inkwell::context;\nconst A: &str = \"llvm_sys\";\nfn f() {\n    call!(llvm_sys::x);\n}\n";
        let mut lines = Vec::new();
        llvm_lines_collect(text.parse().expect("the source lexes"), &mut lines);
        assert_eq!(lines, [2, 5]);
    }

    #[test]
    fn manifest_dependencies_check_leaves_llvm_to_nya_native_and_the_workspace_pin() {
        let depends = "[dependencies]\nllvm-sys = \"=1.0.0\"\n";
        let target = "[target.x86_64-unknown-linux-gnu.dev-dependencies]\ninkwell = \"=1.0.0\"\n";
        for (path, text, count) in [
            ("Cargo.toml", "[workspace.dependencies]\ninkwell = \"=1.0.0\"\n", 0),
            ("Cargo.toml", "[workspace.dependencies]\nengine = { package = \"inkwell\", version = \"=1.0.0\" }\n", 1),
            ("Cargo.toml", depends, 1),
            ("crates/nya_native/Cargo.toml", depends, 0),
            ("crates/backend/Cargo.toml", depends, 1),
            ("crates/backend/Cargo.toml", target, 1),
        ] {
            let mut failures = Failures::default();
            manifest_dependencies_check(path, &text.parse().expect("the manifest parses"), &mut failures);
            assert_eq!(failures.lines.len(), count, "{path}: {text}: {:?}", failures.lines);
        }
    }

    #[test]
    fn llvm_dependencies_sees_through_a_rename() {
        let table: toml::Table = "llvm-sys = \"=1.0.0\"\nsyn = \"=1.0.0\"\nengine = { package = \"inkwell\" }\n"
            .parse()
            .expect("the table parses");
        assert_eq!(llvm_dependencies(&table).collect::<Vec<_>>(), ["engine", "llvm-sys"]);
    }

    #[test]
    fn version_is_exact_takes_only_full_equal_pins() {
        for exact in ["=1.2.3", "=0.13.0+sdk-1.4.341.0", "=1.0.0-alpha.1"] {
            assert!(version_is_exact(exact), "{exact}");
        }
        for loose in ["1.2.3", "^1.2.3", "~1.2", "=1.2", "=1.2.x", ">=1.0.0", "=", "*"] {
            assert!(!version_is_exact(loose), "{loose}");
        }
    }

    #[test]
    fn dependency_table_check_fails_loose_and_git_pins() {
        let manifest: toml::Table = "[dependencies]\n\
             exact = \"=1.0.0\"\n\
             table = { version = \"=2.0.1\", features = [\"x\"] }\n\
             member = { path = \"crates/member\" }\n\
             inherited = { workspace = true }\n\
             caret = \"1.0\"\n\
             loose = { version = \"0.4\" }\n\
             git = { git = \"https://example.org/x\" }\n"
            .parse()
            .expect("the manifest parses");
        let mut failures = Failures::default();
        dependency_table_check(
            "Cargo.toml",
            manifest["dependencies"].as_table().expect("a dependencies table"),
            &mut failures,
        );
        let named: Vec<&str> = failures.lines.iter().filter_map(|line| line.split_whitespace().nth(5)).collect();
        assert_eq!(named, ["caret", "git", "loose"]);
    }

    #[test]
    fn disallowed_allows_finds_file_and_item_attributes() {
        let file = syn::parse_file(
            "#![allow(clippy::disallowed_methods)]\n\
             #[allow(dead_code)]\n\
             fn kept() {}\n\
             #[expect(clippy::disallowed_types, reason = \"x\")]\n\
             fn lifted() {}\n",
        )
        .expect("the file parses");
        let mut allows = DisallowedAllows::default();
        allows.visit_file(&file);
        assert_eq!(allows.lines, [1, 4]);
    }
}
