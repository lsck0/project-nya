//! What a run leaves behind of the listed tests, so that nobody keeps a list of them by hand.
//!
//! 1. `requirements_mark` marks the rows of the tests it saw pass for the first time in `tests/requirements.toml`.
//! 2. `golden_mark` adds the cases of the golden document it saw pass to `tests/golden/passing.txt`.
//! 3. `open_tests_write` writes the open ones, each with why it failed, to a file under `target/`.
//! 4. `open_tests_line` counts them by phase.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::PHASES;

pub const GOLDEN_PASSING_PATH: &str = "tests/golden/passing.txt";
/// What `tests/golden.rs` prints before the id of a case that passes and is not listed.
const GOLDEN_PASSES: &str = "ci: golden passes ";
const OPEN_PATH: &str = "target/ci-open.txt";
const TEST_KEY: &str = "test = \"";

/// A listed test that failed while its phase has not passed. `reason` is the start of its panic, empty where it said
/// nothing.
pub struct OpenTest {
    pub id: String,
    pub phase: String,
    pub reason: String,
}

/// `text`, a `requirements.toml`, with `passed = true` at the end of every row of the tests that has none.
pub fn requirements_mark(text: &str, tests: &BTreeSet<&str>) -> String {
    let mut marked = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        // The header shows rows as an example.
        if line.starts_with('#') {
            marked.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(row) = row_find(rest) {
            marked.push_str(&rest[..row.end]);
            if tests.contains(row.test) && !row.is_marked {
                marked.push_str(", passed = true");
            }
            rest = &rest[row.end..];
        }
        marked.push_str(rest);
    }
    marked
}

/// The first `{ test = "<id>", ... }` of a line; `end` is where its last value ends.
struct Row<'line> {
    test: &'line str,
    end: usize,
    is_marked: bool,
}

fn row_find(line: &str) -> Option<Row<'_>> {
    let start = line.find(TEST_KEY)? + TEST_KEY.len();
    let (test, _) = line[start..].split_once('"')?;
    let brace = start + line[start..].find('}')?;
    let row = line[start..brace].trim_end();
    Some(Row { test, end: start + row.len(), is_marked: row.contains("passed = ") })
}

/// The ids that a `passing.txt` lists.
pub fn golden_listed(text: &str) -> BTreeSet<&str> {
    text.lines().filter(|line| !line.is_empty() && !line.starts_with('#')).collect()
}

/// The cases that the golden document's runner says pass and are not listed.
pub fn golden_passes_read(stdout: &str) -> BTreeSet<String> {
    let mut passes = BTreeSet::new();
    for line in stdout.lines() {
        // libtest may have started it on the line of the test's name.
        if let Some((_, case)) = line.split_once(GOLDEN_PASSES) {
            passes.insert(case.to_owned());
        }
    }
    passes
}

/// `text`, a `passing.txt`, with the cases added, its comment first and the ids sorted.
pub fn golden_mark(text: &str, cases: &BTreeSet<String>) -> String {
    let mut listed = golden_listed(text);
    listed.extend(cases.iter().map(String::as_str));
    let comment = text.lines().filter(|line| line.starts_with('#'));
    comment.chain(listed).map(|line| format!("{line}\n")).collect()
}

/// Writes the open tests by phase and gives the path of the file from the root.
pub fn open_tests_write(root: &Path, open: &[OpenTest]) -> std::io::Result<&'static str> {
    let mut text = String::new();
    for phase in PHASES {
        for test in open.iter().filter(|test| test.phase == *phase) {
            let reason = if test.reason.is_empty() { "said nothing, or did not build" } else { &test.reason };
            text.push_str(&format!("{phase} {}: {reason}\n", test.id));
        }
    }
    let path = root.join(OPEN_PATH);
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(path, text)?;
    Ok(OPEN_PATH)
}

/// `P0 1, P2 4`.
pub fn open_tests_line(open: &[OpenTest]) -> String {
    let mut counts = Vec::new();
    for phase in PHASES {
        let count = open.iter().filter(|test| test.phase == *phase).count();
        if count > 0 {
            counts.push(format!("{phase} {count}"));
        }
    }
    counts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requirements_mark_marks_every_row_of_a_test_once_and_no_example() {
        let text = "# { test = \"a::one\", phase = \"P0\" },\n\n[R-1]\ntests = [\n    { test = \"a::one\", phase = \"P0\" },\n    \
                    { test = \"a::two\", phase = \"P0\", passed = true },\n    { test = \"a::one_more\", phase = \"P0\" },\n]\n\n\
                    [R-2]\ntests = [{ test = \"a::two\", phase = \"P0\" }, { test = \"a::one\", phase = \"P0\" }]\n";
        let expected = "# { test = \"a::one\", phase = \"P0\" },\n\n[R-1]\ntests = [\n    { test = \"a::one\", phase = \"P0\", \
                        passed = true },\n    { test = \"a::two\", phase = \"P0\", passed = true },\n    \
                        { test = \"a::one_more\", phase = \"P0\" },\n]\n\n[R-2]\ntests = [{ test = \"a::two\", phase = \"P0\", \
                        passed = true }, { test = \"a::one\", phase = \"P0\", passed = true }]\n";
        let tests = BTreeSet::from(["a::one", "a::two"]);
        assert_eq!(requirements_mark(text, &tests), expected);
        assert_eq!(requirements_mark(expected, &tests), expected);
        assert_eq!(requirements_mark(text, &BTreeSet::new()), text);
    }

    #[test]
    fn golden_mark_adds_the_cases_the_runner_named() {
        let stdout = "test golden_a ... ci: golden passes s02_two\nci: golden passes s01_one\nok\n";
        let cases = golden_passes_read(stdout);
        assert_eq!(
            golden_mark("# Cases.\ns01_two\ns02_one\n", &cases),
            "# Cases.\ns01_one\ns01_two\ns02_one\ns02_two\n"
        );
        assert_eq!(golden_mark("# Cases.\ns01_one\n", &BTreeSet::new()), "# Cases.\ns01_one\n");
    }

    #[test]
    fn open_tests_line_counts_by_phase_in_the_order_of_the_plan() {
        let open = ["P10", "P2", "P2"].map(|phase| OpenTest {
            id: "a::one".to_owned(),
            phase: phase.to_owned(),
            reason: String::new(),
        });
        assert_eq!(open_tests_line(&open), "P2 2, P10 1");
        assert_eq!(open_tests_line(&[]), "");
    }
}
