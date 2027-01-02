//! What is written of the listed tests, so that nobody keeps a list of them by hand. `requirements_hash_set` writes the
//! hashes of `cargo xtask hash --write` into their rows, and a run leaves behind:
//!
//! 1. `requirements_mark` marks the rows of the tests it saw pass for the first time in `tests/requirements.toml`.
//! 2. `golden_mark` adds the cases of the golden document it saw pass to `tests/golden/passing.txt`.
//! 3. `open_tests_write` writes the open ones, each with why it failed, to a file under `target/`.
//! 4. `open_tests_line` counts them by phase.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::Path;

use crate::{Failures, PHASES, PassMark};

pub const GOLDEN_PASSING_PATH: &str = "tests/golden/passing.txt";
/// What `tests/golden.rs` prints before the id and the hash of a case that passes and is not listed.
const GOLDEN_PASSES: &str = "ci: golden passes ";
/// What it prints before the count of the cases it ran, all of them.
const GOLDEN_RAN: &str = "ci: golden ran ";
const OPEN_PATH: &str = "target/ci-open.txt";
const TEST_KEY: &str = "test = \"";
const PASSED_KEY: &str = ", passed = ";
const PHASE_KEY: &str = ", phase = \"";
const HASH_KEY: &str = ", hash = \"";

/// A listed test that failed while its phase has not passed. `reason` is the start of its panic, empty where it said
/// nothing.
pub struct OpenTest {
    pub id: String,
    pub phase: String,
    pub reason: String,
}

/// `text`, a `requirements.toml`, with the mark of each of the tests at the end of every row of it, in place of one that
/// says less.
pub fn requirements_mark(text: &str, tests: &BTreeMap<&str, PassMark>) -> String {
    rows_rewrite(text, |row| {
        let mark = tests.get(row.test)?.value();
        let mark_start = row.values.find(PASSED_KEY).unwrap_or(row.values.len());
        Some(format!("{}{PASSED_KEY}{mark}", &row.values[..mark_start]))
    })
}

/// `text`, a `requirements.toml`, with the hash of each of the tests in every row of it, behind the phase where the row
/// had none.
pub fn requirements_hash_set(text: &str, hashes: &BTreeMap<&str, String>) -> String {
    rows_rewrite(text, |row| {
        let hash = hashes.get(row.test)?;
        let mut values = row.values.to_owned();
        if let Some(range) = quoted_value_range(&values, HASH_KEY) {
            values.replace_range(range, hash);
        } else {
            let phase = quoted_value_range(&values, PHASE_KEY)?;
            values.insert_str(phase.end + 1, &format!("{HASH_KEY}{hash}\""));
        }
        Some(values)
    })
}

/// `text` with the values of each row that `values_rewrite` gives new ones, and every other byte as it stands.
fn rows_rewrite<Rewrite>(text: &str, values_rewrite: Rewrite) -> String
where
    Rewrite: Fn(&Row<'_>) -> Option<String>,
{
    let mut written = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        // The header shows rows as an example.
        if line.starts_with('#') {
            written.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(row) = row_find(rest) {
            written.push_str(&rest[..row.end - row.values.len()]);
            written.push_str(values_rewrite(&row).as_deref().unwrap_or(row.values));
            rest = &rest[row.end..];
        }
        written.push_str(rest);
    }
    written
}

/// The first `{ test = "<id>", ... }` of a line: `values` is what stands between the id and the closing brace, and ends
/// at `end`. The mark is the last of them where it has one.
struct Row<'line> {
    test: &'line str,
    values: &'line str,
    end: usize,
}

fn row_find(line: &str) -> Option<Row<'_>> {
    let start = line.find(TEST_KEY)? + TEST_KEY.len();
    let (test, _) = line[start..].split_once('"')?;
    let values_start = start + test.len() + 1;
    let brace = values_start + line[values_start..].find('}')?;
    let values = line[values_start..brace].trim_end();
    Some(Row { test, values, end: values_start + values.len() })
}

/// Where the text in the quotes behind `key`, which ends in the first of them, stands.
fn quoted_value_range(values: &str, key: &str) -> Option<Range<usize>> {
    let start = values.find(key)? + key.len();
    let length = values[start..].find('"')?;
    Some(start..start + length)
}

/// The lines of a `passing.txt` that list a case, `<id> <hash>`.
fn golden_listed(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// The hash of each case that a `passing.txt` lists, by id.
pub fn golden_hashes(text: &str) -> BTreeMap<&str, &str> {
    golden_listed(text).map(|line| line.split_once(' ').unwrap_or((line, ""))).collect()
}

/// The cases that the golden document's runner says pass and are not listed, `<id> <hash>` each; `None` where it does
/// not say that it ran them.
pub fn golden_passes_read(stdout: &str) -> Option<BTreeSet<String>> {
    if !stdout.contains(GOLDEN_RAN) {
        return None;
    }
    let mut passes = BTreeSet::new();
    for line in stdout.lines() {
        // libtest may have started it on the line of the test's name.
        if let Some((_, case)) = line.split_once(GOLDEN_PASSES) {
            passes.insert(case.to_owned());
        }
    }
    Some(passes)
}

/// `text`, a `passing.txt`, with the cases added, its comment first and the ids sorted.
pub fn golden_mark(text: &str, cases: &BTreeSet<String>) -> String {
    let mut listed: BTreeSet<&str> = golden_listed(text).collect();
    listed.extend(cases.iter().map(String::as_str));
    let comment = text.lines().filter(|line| line.starts_with('#'));
    comment.chain(listed).map(|line| format!("{line}\n")).collect()
}

/// Puts `text` in the place of the file `path` of the root at once: a run that is killed leaves the old file or the new
/// one, and never a part of the list that says what may not fail again.
pub fn list_replace(root: &Path, path: &'static str, text: &str) -> Result<(), Failures> {
    let written = root.join(format!("{path}.new"));
    let ended = fs::write(&written, text).and_then(|()| fs::rename(&written, root.join(path)));
    ended.map_err(|error| Failures::one("passed", path, error))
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
        let tests = BTreeMap::from([("a::one", PassMark::Whole), ("a::two", PassMark::Whole)]);
        assert_eq!(requirements_mark(text, &tests), expected);
        assert_eq!(requirements_mark(expected, &tests), expected);
        assert_eq!(requirements_mark(text, &BTreeMap::new()), text);
        let partly = text.replace("P0\", passed = true }", "P0\", passed = \"all but wall time\" }");
        assert_ne!(partly, text);
        assert_eq!(requirements_mark(&partly, &tests), expected);
        let mark = BTreeMap::from([("a::two", PassMark::AllButWallTime)]);
        assert_eq!(
            requirements_mark("{ test = \"a::two\" }\n", &mark),
            "{ test = \"a::two\", passed = \"all but wall time\" }\n"
        );
    }

    #[test]
    fn requirements_hash_set_changes_only_the_hash_in_every_row_of_a_test() {
        let text = "# { test = \"a::one\", phase = \"P0\" },\n[R-1]\ntests = [\n    { test = \"a::one\", phase = \"P0\", \
                    passed = true }, # hash = \"near\"\n    { test = \"a::one_more\", phase = \"P0\" },\n]\n[R-2]\n\
                    tests = [{ test = \"a::two\", phase = \"P3\", hash = \"old\", slow_passing = true }, \
                    { test = \"a::one\", phase = \"P0\"}]\r\n";
        let expected = "# { test = \"a::one\", phase = \"P0\" },\n[R-1]\ntests = [\n    { test = \"a::one\", phase = \"P0\", \
                        hash = \"1\", passed = true }, # hash = \"near\"\n    { test = \"a::one_more\", phase = \"P0\" },\n]\n\
                        [R-2]\ntests = [{ test = \"a::two\", phase = \"P3\", hash = \"2\", slow_passing = true }, \
                        { test = \"a::one\", phase = \"P0\", hash = \"1\"}]\r\n";
        let hashes = BTreeMap::from([("a::one", "1".to_owned()), ("a::two", "2".to_owned())]);
        assert_eq!(requirements_hash_set(text, &hashes), expected);
        assert_eq!(requirements_hash_set(expected, &hashes), expected);
        assert_eq!(requirements_hash_set(text, &BTreeMap::new()), text);
    }

    #[test]
    fn golden_mark_adds_the_cases_the_runner_named() {
        let stdout = "test golden_a ... ci: golden passes s02_two bb\nci: golden passes s01_one aa\n\
                      ci: golden ran 4 cases\nok\n";
        let cases = golden_passes_read(stdout).expect("the cases ran");
        assert_eq!(
            golden_mark("# Cases.\n\ns01_two cc\ns02_one dd\n", &cases),
            "# Cases.\ns01_one aa\ns01_two cc\ns02_one dd\ns02_two bb\n"
        );
        assert_eq!(golden_mark("# Cases.\ns01_one aa\n", &BTreeSet::new()), "# Cases.\ns01_one aa\n");
        assert_eq!(golden_passes_read("test golden_a ... ci: golden passes s02_two bb\nok\n"), None);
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
