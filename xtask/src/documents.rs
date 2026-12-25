//! `cargo xtask documents`: the form of the documents, PROJECT_SPEC, Development.
//!
//! 1. `documents_read` reads `AGENTS.md` and every page under `docs/` that git tracks.
//! 2. `lines_check` holds each line of each to its characters and its width.
//! 3. `agents_check` and `todo_check` hold the two that every session reads to what they are for.
//! 4. `decisions_check` holds each Decisions entry the change adds to naming what was rejected.

use std::path::Path;

use crate::change::{Change, file_in_commit, git};
use crate::{Failures, PROJECT_SPEC_PATH, TODO_PATH, arguments_end, file_read};

const STEP: &str = "documents";
const AGENTS_PATH: &str = "AGENTS.md";
const AGENTS_LINES_MAX: usize = 150;
const LINE_WIDTH_MAX: usize = 120;
const LAST_STOP_HEADING: &str = "## Last stop";
/// How a command was written before `cargo xtask`, which nothing answers any more.
const FORMER_COMMAND: &str = "./ci";
const DECISIONS_HEADING: &str = "\n# Decisions\n";
/// The letters of the Latin scripts past ASCII, which names and examples need, and the two signs among them.
const LATIN_LETTERS: std::ops::RangeInclusive<char> = '\u{c0}'..='\u{24f}';
const LATIN_SIGNS: &[char] = &['\u{d7}', '\u{f7}'];
const DATE_SHAPE: &[u8] = b"dddd-dd-dd";

struct Document {
    path: String,
    text: String,
}

/// `documents [--parent <sha|none>]`.
pub fn documents_run(arguments: &[String]) -> Result<(), Failures> {
    let root = Path::new(".");
    let arguments = Change::from_arguments(STEP, arguments, root)?;
    arguments_end(STEP, &arguments.rest)?;
    let mut failures = Failures::default();
    for document in documents_read(root)? {
        lines_check(&document, &mut failures);
        match document.path.as_str() {
            AGENTS_PATH => agents_check(&document, &mut failures),
            TODO_PATH => todo_check(&document, &mut failures),
            _ => {}
        }
    }
    let specification_before = match &arguments.change.parent {
        Some(parent) => file_in_commit(STEP, root, parent, PROJECT_SPEC_PATH)?.unwrap_or_default(),
        None => String::new(),
    };
    decisions_check(&specification_before, &file_read(PROJECT_SPEC_PATH)?, &mut failures);
    failures.into_result()
}

fn documents_read(root: &Path) -> Result<Vec<Document>, Failures> {
    let listing = git(STEP, &["ls-files", "-z", "--", AGENTS_PATH, "docs"], root)?;
    let mut documents = Vec::new();
    for path in listing.split('\0').filter(|path| path.ends_with(".md")) {
        if root.join(path).exists() {
            documents.push(Document { path: path.to_owned(), text: file_read(path)? });
        }
    }
    Ok(documents)
}

// --------------------------------------------------------------------------------------------------------------- lines

fn lines_check(document: &Document, failures: &mut Failures) {
    for (index, line) in document.text.lines().enumerate() {
        let place = format!("{}:{}", document.path, index + 1);
        if let Some(character) = line.chars().find(|character| !character_allowed(*character)) {
            let code = u32::from(character);
            failures.push(STEP, &place, format!("holds U+{code:04X}, and a document is ASCII but for Latin letters"));
        }
        let width = line.chars().count();
        let line = line.trim_start();
        // A row of a table cannot wrap, and neither can a single word.
        if width > LINE_WIDTH_MAX && !line.starts_with('|') && line.contains(' ') {
            failures.push(STEP, &place, format!("is {width} columns wide, over {LINE_WIDTH_MAX}"));
        }
    }
}

fn character_allowed(character: char) -> bool {
    character.is_ascii() || LATIN_LETTERS.contains(&character) && !LATIN_SIGNS.contains(&character)
}

// ------------------------------------------------------------------------------------------ what every session reads

fn agents_check(document: &Document, failures: &mut Failures) {
    let count = document.text.lines().count();
    if count > AGENTS_LINES_MAX {
        failures.push(STEP, &document.path, format!("has {count} lines, over {AGENTS_LINES_MAX}"));
    }
}

/// The list of work says where it stands now: one entry under Last stop, which the next replaces.
fn todo_check(document: &Document, failures: &mut Failures) {
    let mut in_last_stop = false;
    let mut entries = 0;
    let mut starts_paragraph = true;
    for (index, line) in document.text.lines().enumerate() {
        let place = format!("{}:{}", document.path, index + 1);
        if line.starts_with("## ") {
            in_last_stop = line == LAST_STOP_HEADING;
        }
        if in_last_stop && starts_paragraph && date_leads(entry_text(line)) {
            entries += 1;
            if entries > 1 {
                failures.push(STEP, &place, format!("is another entry under {LAST_STOP_HEADING:?}: replace the first"));
            }
        }
        starts_paragraph = line.is_empty() || line.starts_with('#');
        if names_former_command(line) {
            failures.push(STEP, &place, format!("names {FORMER_COMMAND}, which is `cargo xtask ci`"));
        }
    }
}

/// A line without the mark of a list or a heading.
fn entry_text(line: &str) -> &str {
    line.trim_start_matches(['#', '-', '*', ' '])
}

fn names_former_command(line: &str) -> bool {
    line.match_indices(FORMER_COMMAND).any(|(start, _)| {
        let after = &line[start + FORMER_COMMAND.len()..];
        !after.starts_with(|next: char| next.is_alphanumeric() || next == '_' || next == '/')
    })
}

fn date_leads(text: &str) -> bool {
    let has_shape = |(byte, shape): (u8, &u8)| if *shape == b'd' { byte.is_ascii_digit() } else { byte == *shape };
    text.len() >= DATE_SHAPE.len() && text.bytes().zip(DATE_SHAPE).all(has_shape)
}

// ----------------------------------------------------------------------------------------------------------- decisions

struct DecisionEntry {
    line: usize,
    /// The start of its first line, which names it.
    name: String,
    names_rejected: bool,
}

/// Fails each entry `before` lacks that does not say what was rejected, or that nothing was.
fn decisions_check(before: &str, after: &str, failures: &mut Failures) {
    let entries_before = decision_entries(before);
    for entry in decision_entries(after) {
        let is_new = !entries_before.iter().any(|known| known.name == entry.name);
        if is_new && !entry.names_rejected {
            let message = "is a new Decisions entry that names nothing \"Rejected\"; where nothing was, it says so";
            failures.push(STEP, format!("{PROJECT_SPEC_PATH}:{}", entry.line), message);
        }
    }
}

/// How much of an entry's first line names it: it goes on being the same entry when its text is wrapped again.
const ENTRY_NAME_LENGTH: usize = 60;

/// The dated entries under Decisions, each a line `- YYYY-MM-DD` with the indented lines under it.
fn decision_entries(specification: &str) -> Vec<DecisionEntry> {
    let Some(heading) = specification.find(DECISIONS_HEADING) else { return Vec::new() };
    let log_start = heading + DECISIONS_HEADING.len();
    let lines_before = specification[..log_start].lines().count();
    let mut entries: Vec<DecisionEntry> = Vec::new();
    let mut entry_is_open = false;
    for (index, line) in specification[log_start..].lines().enumerate() {
        if line.strip_prefix("- ").is_some_and(date_leads) {
            entries.push(DecisionEntry {
                line: lines_before + index + 1,
                name: line.chars().take(ENTRY_NAME_LENGTH).collect(),
                names_rejected: false,
            });
            entry_is_open = true;
        } else if !line.is_empty() && !line.starts_with("  ") {
            entry_is_open = false;
        }
        if entry_is_open && let Some(entry) = entries.last_mut() {
            entry.names_rejected |= line.to_ascii_lowercase().contains("rejected");
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(path: &str, text: &str) -> Document {
        Document { path: path.to_owned(), text: text.to_owned() }
    }

    fn found(check: fn(&Document, &mut Failures), path: &str, text: &str) -> Vec<String> {
        let mut failures = Failures::default();
        check(&document(path, text), &mut failures);
        failures.lines
    }

    #[test]
    fn lines_check_fails_a_character_and_a_width() {
        let wide = "x ".repeat(LINE_WIDTH_MAX)[..=LINE_WIDTH_MAX].to_owned();
        let text =
            format!("caf\u{e9}\n10\u{2078}\n3 \u{d7} 4\n{wide}\n| {wide} |\n{}\n  {}\n", &wide[1..], "x".repeat(200));
        let expected = [
            "ci: FAIL documents a.md:2 holds U+2078, and a document is ASCII but for Latin letters",
            "ci: FAIL documents a.md:3 holds U+00D7, and a document is ASCII but for Latin letters",
            "ci: FAIL documents a.md:4 is 121 columns wide, over 120",
        ];
        assert_eq!(found(lines_check, "a.md", &text), expected);
    }

    #[test]
    fn agents_check_bounds_the_file_every_session_reads() {
        assert!(found(agents_check, AGENTS_PATH, &"line\n".repeat(AGENTS_LINES_MAX)).is_empty());
        let long = found(agents_check, AGENTS_PATH, &"line\n".repeat(AGENTS_LINES_MAX + 1));
        assert_eq!(long, ["ci: FAIL documents AGENTS.md has 151 lines, over 150"]);
    }

    #[test]
    fn todo_check_leaves_one_entry_under_last_stop() {
        let text = "## Next\n\n- 2026-12-23: a dated entry of the work\n- 2026-12-24: another\n\n## Last stop\n\n\
                    2026-12-25. Where the work stands, since\n2026-12-24, on one branch.\n";
        assert_eq!(found(todo_check, TODO_PATH, text), Vec::<String>::new());
        let kept = format!("{text}\n2026-12-23: an older one\n");
        let another = "ci: FAIL documents docs/TODO.md:11 is another entry under \"## Last stop\": replace the first";
        assert_eq!(found(todo_check, TODO_PATH, &kept), [another]);
    }

    #[test]
    fn todo_check_fails_the_former_command() {
        let text = "run `./ci full`\n../ci/a and ./cinema stay\n";
        let named = "ci: FAIL documents docs/TODO.md:1 names ./ci, which is `cargo xtask ci`";
        assert_eq!(found(todo_check, TODO_PATH, text), [named]);
    }

    #[test]
    fn decisions_check_asks_a_new_entry_what_was_rejected() {
        let before = "# Plan\n\n- 2026-12-01, no decision.\n\n# Decisions\n\n- 2026-12-02, an old one.\n";
        let added = "- 2026-12-03, one with a reason.\n  - A part. Rejected: the other.\n\
                     - 2026-12-04: one more.\n  Nothing was rejected.\n- 2026-12-05, one that\n  says nothing.\n";
        let mut failures = Failures::default();
        decisions_check(before, &format!("{before}{added}"), &mut failures);
        let expected = "ci: FAIL documents docs/PROJECT_SPEC.md:12 is a new Decisions entry that names nothing \
                        \"Rejected\"; where nothing was, it says so";
        assert_eq!(failures.lines, [expected]);
    }
}
