//! `scaling` writes the calls to the allocator that fell into `benches/budgets.toml`, R-378. In go the lines the
//! scaling gate prints, out come the rows it holds, by `scaling_run`:
//!
//! 1. The gate's tests run, which fail for each row that another number of calls was counted for.
//! 2. `row_change_parse` reads each `ci: scaling <owner>.<kind> <row> now <calls>`.
//! 3. A row that rose fails the command, and nothing is written.
//! 4. `fall_write` sets a row that fell, or removes one that reached 0: the law is a missing row.

use std::fs;

use crate::traceability::line_print;
use crate::{BUDGETS_PATH, Failures, arguments_end, cargo_run, file_read, section_end, section_value_set};

/// The tests that stay red until a stage has no row left.
const OPEN_TESTS: &str = "r378_calls_do_not_grow";

/// A row the gate counted another number of calls for.
#[derive(PartialEq, Eq, Debug)]
struct RowChange<'line> {
    owner: &'line str,
    kind: &'line str,
    calls_before: u64,
    calls: u64,
}

pub fn scaling_run(arguments: &[String]) -> Result<(), Failures> {
    arguments_end("scaling", arguments)?;
    let failed = |reason| Failures::one("scaling", "tests/scaling/main.rs", reason);
    let test = ["test", "--locked", "--no-fail-fast", "--test", "scaling", "--", "--skip", OPEN_TESTS];
    let run = cargo_run(&test).map_err(failed)?;
    let changes: Vec<RowChange<'_>> = run.stdout.lines().filter_map(row_change_parse).collect();
    if let (true, Some(reason)) = (changes.is_empty(), run.failure) {
        return Err(failed(reason));
    }
    let mut rises = Failures::default();
    let mut text = file_read(BUDGETS_PATH)?;
    for change in &changes {
        let RowChange { owner, kind, calls_before, calls } = change;
        if calls > calls_before {
            rises.push("scaling", format!("scaling.{owner}"), format!("{kind} rose from {calls_before} to {calls}"));
            continue;
        }
        text = fall_write(&text, change);
        line_print(&format!("ci: scaling {owner}.{kind} {calls_before} now {calls}"));
    }
    if !rises.lines.is_empty() {
        return Err(rises);
    }
    fs::write(BUDGETS_PATH, text).map_err(|error| Failures::one("scaling", BUDGETS_PATH, error))
}

fn row_change_parse(line: &str) -> Option<RowChange<'_>> {
    // libtest writes a test's name before what the test prints on the same line.
    let (_, change) = line.split_once("ci: scaling ")?;
    let words: Vec<&str> = change.split_whitespace().collect();
    let [row, calls_before, "now", calls] = words[..] else { return None };
    let (owner, kind) = row.split_once('.')?;
    Some(RowChange { owner, kind, calls_before: calls_before.parse().ok()?, calls: calls.parse().ok()? })
}

fn fall_write(text: &str, fall: &RowChange<'_>) -> String {
    let header = format!("[scaling.{}]", fall.owner);
    if fall.calls > 0 {
        let written = section_value_set(text, &header, fall.kind, &fall.calls.to_string());
        return written.unwrap_or_else(|| text.to_owned());
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let Some(header_index) = lines.iter().position(|line| line.trim() == header) else { return text.to_owned() };
    let holds_kind = |line: &String| line.split_once('=').is_some_and(|(name, _)| name.trim() == fall.kind);
    let end = section_end(&lines, header_index);
    if let Some(offset) = lines[header_index + 1..end].iter().position(holds_kind) {
        lines.remove(header_index + 1 + offset);
    }
    let end = section_end(&lines, header_index);
    if lines[header_index + 1..end].iter().all(|line| !line.contains('=')) {
        lines.remove(header_index);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fallen_row_is_written_and_one_at_0_removed() {
        let text = "[scaling.check]          # note\nfiles = 7\n[scaling.load]\nfiles = 9\nerrors = 4\n\n[other]\n";
        let fall = |line: &str, text: &str| fall_write(text, &row_change_parse(line).expect("a fall"));
        let text = &text.replace("          # note", "");
        assert_eq!(fall("test calls ... ci: scaling load.files 9 now 3", text), text.replace("files = 9", "files = 3"));
        assert_eq!(fall("ci: scaling load.files 9 now 0", text), text.replace("files = 9\n", ""));
        assert_eq!(fall("ci: scaling check.files 7 now 0", text), text.replace("[scaling.check]\nfiles = 7\n", ""));
    }

    #[test]
    fn other_lines_are_no_fall() {
        for line in ["ci: scaling 40 rows above 0, 1200 calls", "ci: scaling files makes 9 calls that no item adds"] {
            assert_eq!(row_change_parse(line), None, "{line}");
        }
    }
}
