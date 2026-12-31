//! The files of the repository against the trees of PROJECT_SPEC, File system structure, for `cargo xtask structure`.
//!
//! 1. `tracked_files_read` lists the files git tracks.
//! 2. `layout_rows_parse` reads a tree: the path of each row, a glob where the row names `<name>`.
//! 3. `files_without_row_push` fails a file that no row takes. A row of a directory takes everything under it, unless
//!    rows of their own stand under it.
//! 4. `rows_without_file_push` fails a landed row without a file, and a row marked `[P<n>]`, for a phase that is still
//!    to bring it, whose file is there. In the trees of the libraries a row may stand before its module.

use std::path::Path;

use crate::change::git;
use crate::lines::glob_matches;
use crate::structure::TEST_DIRECTORY_OWNERS;
use crate::{Failures, PROJECT_SPEC_PATH, file_read, phase_index};

const STEP: &str = "structure";
const REPOSITORY_HEADING: &str = "## The toolchain repository";
/// The trees of one library each, whose first row is their root.
const LIBRARY_HEADINGS: &[&str] = &["## `std`", "## `engine`"];
/// Where a line of a tree stops being a row and goes on with the description above it.
const ROW_INDENT_MAX: usize = 8;
/// How the row of a directory of tests that mirrors a crate describes itself.
const MIRROR_DESCRIPTION: &str = "one <part>.rs per source file of that crate";
/// The files that need no row, as the section says.
const ROWLESS: &[&str] = &[
    "Cargo.lock",
    "**/Cargo.toml",
    "**/Cargo.lock",
    "**/.gitignore",
    ".rustfmt.toml",
    "**/build.rs",
    "crates/*/src/lib.rs",
    "crates/*/src/main.rs",
    "tests/*/main.rs",
    "xtask/src/main.rs",
];

/// `path` starts at the root, and a directory's ends in `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LayoutRow {
    path: String,
    holds_rows: bool,
    mirrors_crate: bool,
    waits_for_phase: bool,
}

// ------------------------------------------------------------------------------------------------------------ the check

/// Fails every tracked file without a row and every landed row without a file. A tree git tracks nothing of, as those
/// the checklist's tests write under `target/`, is no repository and has no layout.
pub fn layout_check(root: &Path) -> Result<Failures, Failures> {
    let files = tracked_files_read(root)?;
    if files.is_empty() {
        return Ok(Failures::default());
    }
    layout_problems(&file_read(PROJECT_SPEC_PATH)?, &files)
}

/// The tracked files that are there: one deleted and not yet committed is gone.
fn tracked_files_read(root: &Path) -> Result<Vec<String>, Failures> {
    let listing = git(STEP, &["ls-files", "-z"], root)?;
    let mut files = Vec::new();
    for path in listing.split('\0').filter(|path| !path.is_empty()) {
        if root.join(path).exists() {
            files.push(path.to_owned());
        }
    }
    Ok(files)
}

fn layout_problems(specification: &str, files: &[String]) -> Result<Failures, Failures> {
    let mut failures = Failures::default();
    let mut library_roots = Vec::new();
    for heading in LIBRARY_HEADINGS {
        let mut rows = layout_rows_parse(layout_tree_find(specification, heading)?);
        let Some((root, modules)) = rows.split_first_mut() else {
            return Err(Failures::one(STEP, PROJECT_SPEC_PATH, format!("the tree of {heading} has no row")));
        };
        let root = root.path.clone();
        // A module's row stands for all of it, whatever parts the tree names under it.
        modules.iter_mut().for_each(|module| module.holds_rows = false);
        let library_files: Vec<&String> = files.iter().filter(|file| file.starts_with(&root)).collect();
        files_without_row_push(&rows, &library_files, &mut failures);
        library_roots.push(root);
    }
    let rows = layout_rows_parse(layout_tree_find(specification, REPOSITORY_HEADING)?);
    let is_library_file = |file: &String| library_roots.iter().any(|root| file.starts_with(root));
    let repository_files: Vec<&String> = files.iter().filter(|file| !is_library_file(file)).collect();
    files_without_row_push(&rows, &repository_files, &mut failures);
    rows_without_file_push(&rows, files, &mut failures);
    Ok(failures)
}

fn files_without_row_push(rows: &[LayoutRow], files: &[&String], failures: &mut Failures) {
    for file in files {
        let is_rowless = ROWLESS.iter().any(|glob| glob_matches(glob, file));
        if !is_rowless && !rows.iter().any(|row| row_takes_file(row, rows, file)) {
            failures.push(STEP, file, "has no row in PROJECT_SPEC, File system structure");
        }
    }
}

fn row_takes_file(row: &LayoutRow, rows: &[LayoutRow], file: &str) -> bool {
    let Some(directory) = row.path.strip_suffix('/') else {
        return if row.path.contains('*') { glob_matches(&row.path, file) } else { row.path == file };
    };
    // A module of one file splits into the directory of its name.
    if file.strip_suffix(".nl") == Some(directory) {
        return true;
    }
    if row.holds_rows {
        return false;
    }
    if row.mirrors_crate {
        return mirrored_sources(file).iter().any(|source| rows.iter().any(|row| row.path == *source));
    }
    if directory.contains('*') { glob_matches(&format!("{directory}/**"), file) } else { file.starts_with(&row.path) }
}

/// The sources that `tests/<crate>/<part>.rs` may be the tests of, by the crate and by those whose tests it holds too.
fn mirrored_sources(file: &str) -> Vec<String> {
    let Some((directory, part)) = file.strip_prefix("tests/").and_then(|rest| rest.split_once('/')) else {
        return Vec::new();
    };
    let mut sources = vec![format!("crates/{directory}/src/{part}")];
    for moved in TEST_DIRECTORY_OWNERS.iter().filter(|moved| moved.owner == directory) {
        sources.push(format!("crates/{}/src/{part}", moved.crate_name));
    }
    sources
}

fn rows_without_file_push(rows: &[LayoutRow], files: &[String], failures: &mut Failures) {
    for row in rows.iter().filter(|row| !row.holds_rows) {
        let glob = if row.path.ends_with('/') { format!("{}**", row.path) } else { row.path.clone() };
        let has_file = if row.path.contains('*') {
            files.iter().any(|file| glob_matches(&glob, file))
        } else {
            files.iter().any(|file| *file == row.path || row.path.ends_with('/') && file.starts_with(&row.path))
        };
        if has_file && row.waits_for_phase {
            failures.push(STEP, &row.path, "has landed, so the `[P<n>]` of its row in PROJECT_SPEC is to go");
        }
        if !has_file && !row.waits_for_phase {
            failures.push(
                STEP,
                &row.path,
                "is a row of PROJECT_SPEC without a tracked file: mark it `[P<n>]` or delete it",
            );
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ the trees

/// The first block of code under the heading.
fn layout_tree_find<'a>(specification: &'a str, heading: &str) -> Result<&'a str, Failures> {
    let after = specification.split_once(&format!("\n{heading}\n")).map(|(_, after)| after);
    let section = after.and_then(|after| after.split("\n## ").next());
    let tree = section.and_then(|section| section.split("```").nth(1));
    tree.ok_or_else(|| Failures::one(STEP, PROJECT_SPEC_PATH, format!("has no tree under {heading:?}")))
}

/// The rows of a tree. A row of several names gives one of each, the later ones beside the first; two spaces end the
/// names.
fn layout_rows_parse(tree: &str) -> Vec<LayoutRow> {
    let mut rows: Vec<LayoutRow> = Vec::new();
    let mut open_directories: Vec<OpenDirectory> = Vec::new();
    for line in tree.lines().filter(|line| !line.trim().is_empty()) {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        if indent > ROW_INDENT_MAX {
            continue;
        }
        open_directories.retain(|open| open.indent < indent);
        let around = open_directories.last().map(|open| open.row);
        let mut directory = String::new();
        if let Some(around) = around {
            rows[around].holds_rows = true;
            directory.clone_from(&rows[around].path);
        }
        let (names, description) = text.split_once("  ").unwrap_or((text, ""));
        let description = description.trim_start();
        let first_row = rows.len();
        for name in names.split(' ') {
            let path = format!("{directory}{}", placeholders_to_globs(name));
            if rows.len() == first_row {
                let name_start = path.trim_end_matches('/').rfind('/').map_or(0, |slash| slash + 1);
                directory = path[..name_start].to_owned();
            }
            rows.push(LayoutRow {
                path,
                holds_rows: false,
                mirrors_crate: description.starts_with(MIRROR_DESCRIPTION),
                waits_for_phase: phase_mark_parse(description).is_some(),
            });
        }
        if rows[first_row].path.ends_with('/') {
            open_directories.push(OpenDirectory { indent, row: first_row });
        }
    }
    rows
}

/// A directory whose rows may follow.
struct OpenDirectory {
    indent: usize,
    row: usize,
}

/// `<name>/SOURCE` as `*/SOURCE`.
fn placeholders_to_globs(name: &str) -> String {
    let mut glob = String::new();
    let mut rest = name;
    while let Some((before, after)) = rest.split_once('<') {
        let Some((_, after)) = after.split_once('>') else { break };
        glob.push_str(before);
        glob.push('*');
        rest = after;
    }
    glob.push_str(rest);
    glob
}

/// The phase in the `[P<n>]` a description starts with.
fn phase_mark_parse(description: &str) -> Option<usize> {
    let (phase, _) = description.strip_prefix('[')?.split_once(']')?;
    phase_index(phase)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECIFICATION: &str = "\
# File system structure

## The toolchain repository

```
docs/
  SPEC.md                   the specification, of `<name>`,
                            in two lines
crates/
  harness/src/              what every crate shares
    sim.rs jobs.rs          time, and jobs
    later.rs                [P4] what a later phase brings
vendor/                     what is shipped
  <name>/SOURCE             each one's version
  musl/ glibc/              headers
tests/
  harness/ lsp/             one <part>.rs per source file of that crate, and main.rs
  harness/topic.rs          a topic of its own
  bind/                     everything of nya bind
lib/                        the library
```

## `std`

```
lib/std/
  core.nl                   the prelude
  json/ io/                 modules
```

## `engine`

```
lib/engine/
  ui/                       the interface
    game/                   its parts
```
";

    const FILES: &[&str] = &[
        "Cargo.lock",
        "crates/harness/Cargo.toml",
        "crates/harness/src/jobs.rs",
        "crates/harness/src/lib.rs",
        "crates/harness/src/sim.rs",
        "docs/SPEC.md",
        "lib/engine/ui.nl",
        "lib/engine/ui/game/hud.nl",
        "lib/engine/ui/theme.nl",
        "lib/language/core.nl",
        "lib/std/io.nl",
        "tests/bind/any/file.h",
        "tests/harness/jobs.rs",
        "tests/harness/main.rs",
        "tests/harness/topic.rs",
        "tests/lsp/main.rs",
        "vendor/glibc/SOURCE",
        "vendor/musl/include/a.h",
        "vendor/zlib/SOURCE",
    ];

    fn problems(files: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
        let Ok(failures) = layout_problems(SPECIFICATION, &files) else { panic!("the trees parse") };
        failures.lines
    }

    #[test]
    fn layout_problems_leaves_a_repository_as_its_trees_say() {
        assert_eq!(problems(FILES), Vec::<String>::new());
    }

    #[test]
    fn layout_problems_fails_a_file_without_a_row() {
        for stray in [
            "NOTES.md",
            "crates/harness/src/stray.rs",
            "docs/notes/a.md",
            "lib/engine/tools/a.nl",
            "lib/other/a.nl",
            "lib/std/stray.nl",
            "tests/harness/stray.rs",
            "vendor/zlib/inflate.c",
        ] {
            let found = problems(&[FILES, &[stray]].concat());
            // `lib/` holds no rows, so the repository's tree takes what stands beside the two libraries.
            let expected = format!("ci: FAIL structure {stray} has no row in PROJECT_SPEC, File system structure");
            let expected = if stray == "lib/other/a.nl" { Vec::new() } else { vec![expected] };
            assert_eq!(found, expected, "{stray}");
        }
    }

    #[test]
    fn layout_problems_fails_a_landed_row_without_a_file_and_a_waiting_one_with_it() {
        let files: Vec<&str> = FILES.iter().copied().filter(|file| *file != "crates/harness/src/sim.rs").collect();
        let missing = "ci: FAIL structure crates/harness/src/sim.rs is a row of PROJECT_SPEC without a tracked file: mark it \
                       `[P<n>]` or delete it";
        assert_eq!(problems(&files), [missing]);
        let landed = "ci: FAIL structure crates/harness/src/later.rs has landed, so the `[P<n>]` of its row in \
                      PROJECT_SPEC is to go";
        assert_eq!(problems(&[FILES, &["crates/harness/src/later.rs"]].concat()), [landed]);
    }

    #[test]
    fn layout_problems_fails_a_specification_without_its_trees() {
        assert!(layout_problems("# File system structure\n", &[]).is_err());
        assert!(layout_problems(&SPECIFICATION.replace("## `engine`", "## engine"), &[]).is_err());
    }
}
