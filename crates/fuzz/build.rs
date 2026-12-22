//! Builds the tree-sitter grammar of R-007 for the parser differential, behind the `tree_sitter` feature: the pinned
//! `tree-sitter generate` writes `editors/tree-sitter-nya/src/`, never committed, when it is missing, older than
//! `grammar.js` or stamped by another CLI version, and `cc` compiles its `parser.c` into this crate, COMPILER_SPEC,
//! Dependencies.

#![allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

const GRAMMAR_DIRECTORY: &str = "../../editors/tree-sitter-nya";
const BUDGETS_PATH: &str = "../../benches/budgets.toml";
const TOOLS_HEADER: &str = "[tools]";
/// The `[tools]` key of `benches/budgets.toml` that pins the CLI.
const TOOL_KEY: &str = "tree_sitter";
const PROGRAM_NAME: &str = "tree-sitter";
const PARSER_PATH: &str = "src/parser.c";
/// The file beside the generated parser naming the CLI version that generated it.
const STAMP_PATH: &str = "src/tree-sitter-version";

fn modified(path: &Path) -> Result<SystemTime, String> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("{} has no modification time: {error}", path.display()))
}

/// The CLI version `benches/budgets.toml [tools]` pins, read from its `tree_sitter = "<version>"` line, since the
/// `toml` crate is no dependency of this crate, COMPILER_SPEC, Dependencies.
fn version_pinned(manifest: &Path) -> Result<String, String> {
    let path = manifest.join(BUDGETS_PATH);
    let text = fs::read_to_string(&path).map_err(|error| format!("{} does not read: {error}", path.display()))?;
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if section == TOOLS_HEADER
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == TOOL_KEY
        {
            let quoted = value.split_once('#').map_or(value, |(before, _)| before).trim();
            return quoted
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .map(str::to_owned)
                .ok_or_else(|| format!("{} pins {TOOL_KEY} as `{quoted}`, not a quoted version", path.display()));
        }
    }
    Err(format!("{} pins no {TOOL_KEY} under {TOOLS_HEADER}", path.display()))
}

/// The `tree-sitter` executable the first directory of `PATH` holding one names.
fn program_find() -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").ok_or_else(|| format!("PATH is unset, so no {PROGRAM_NAME} runs"))?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(PROGRAM_NAME))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| format!("no {PROGRAM_NAME} on PATH"))
}

fn tree_sitter(program: &Path, arguments: &[&str], directory: &Path) -> Result<String, String> {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .output()
        .map_err(|error| format!("{} {} did not run: {error}", program.display(), arguments.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "{} {} failed: {}",
            program.display(),
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Fails unless `program` is the pinned version, which it returns.
fn version_check(manifest: &Path, program: &Path, grammar: &Path) -> Result<String, String> {
    let pinned = version_pinned(manifest)?;
    let printed = tree_sitter(program, &["--version"], grammar)?;
    if printed.split_whitespace().nth(1) != Some(pinned.as_str()) {
        return Err(format!(
            "{} prints `{}`, and benches/budgets.toml pins {pinned}",
            program.display(),
            printed.trim()
        ));
    }
    Ok(pinned)
}

/// Whether `src/parser.c` is missing, older than `grammar.js`, or stamped by a version other than `pinned`.
fn parser_stale(grammar: &Path, pinned: &str) -> Result<bool, String> {
    let parser = grammar.join(PARSER_PATH);
    if !parser.exists() || modified(&parser)? < modified(&grammar.join("grammar.js"))? {
        return Ok(true);
    }
    Ok(fs::read_to_string(grammar.join(STAMP_PATH)).map_or(true, |stamp| stamp.trim() != pinned))
}

/// Runs `tree-sitter generate` with the pinned CLI when the generated parser is stale, and stamps its version.
fn parser_generate(manifest: &Path, grammar: &Path) -> Result<(), String> {
    let program = program_find()?;
    println!("cargo::rerun-if-changed={}", program.display());
    let pinned = version_check(manifest, &program, grammar)?;
    if !parser_stale(grammar, &pinned)? {
        return Ok(());
    }
    tree_sitter(&program, &["generate"], grammar)?;
    let stamp = grammar.join(STAMP_PATH);
    fs::write(&stamp, format!("{pinned}\n")).map_err(|error| format!("{} does not write: {error}", stamp.display()))
}

fn main() -> Result<(), String> {
    if std::env::var_os("CARGO_FEATURE_TREE_SITTER").is_none() {
        return Ok(());
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|error| format!("no manifest: {error}"))?);
    let grammar = manifest.join(GRAMMAR_DIRECTORY);
    // Only inputs: the script writes `src/` itself, so watching it would rerun the script and recompile `parser.c`
    // after every generate. A new pin comes with a new CLI binary, which `parser_generate` watches.
    println!("cargo::rerun-if-env-changed=PATH");
    println!("cargo::rerun-if-changed={}", grammar.join("grammar.js").display());
    parser_generate(&manifest, &grammar)?;
    let source = grammar.join("src");
    cc::Build::new()
        .include(&source)
        .file(source.join("parser.c"))
        .std("c11")
        .warnings(false)
        .try_compile("tree-sitter-nya")
        .map_err(|error| format!("parser.c does not compile: {error}"))
}
