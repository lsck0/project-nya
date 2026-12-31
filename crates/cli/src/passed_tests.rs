//! The marks of the tests that have passed, R-443: the lines of `passed_tests.txt` at the project's root.
//!
//! 1. `marks_read` reads the file, a missing one as no mark, and refuses a line of another form.
//! 2. `marks_judge` finds the mark of each test of a program: its own, else one whose test is gone and has the test's
//!    name or its hash. What no test has is lost, and what belongs to another program is left to that one's run.
//! 3. `marks_write` reads the file again, changes the marks this run learned of and writes it where a line differs.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use frontend::check::TestFunction;
use harness::sim::{FileSystem, Replacement, file_replace};

/// The file's name.
pub(crate) const MARKS_FILE: &str = "passed_tests.txt";
const HASH_DIGITS: usize = 16;

/// Whose mark it is: a test's name and the scope of the file whose program ran it, `main`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) struct MarkKey {
    pub name: String,
    pub root: String,
}

/// What a mark says, and the line it stands in, from 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Mark {
    pub hash: u64,
    pub line: u32,
}

pub(crate) type Marks = BTreeMap<MarkKey, Mark>;

#[derive(Debug)]
pub(crate) enum MarksError {
    Malformed { line: u32 },
    Unread(io::Error),
}

pub(crate) fn marks_read(files: &dyn FileSystem, path: &Path) -> Result<Marks, MarksError> {
    marks_parse(&bytes_read(files, path).map_err(MarksError::Unread)?)
}

fn bytes_read(files: &dyn FileSystem, path: &Path) -> io::Result<Vec<u8>> {
    match files.read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read,
    }
}

/// The marks in any order, the last of one test counting.
fn marks_parse(bytes: &[u8]) -> Result<Marks, MarksError> {
    let mut marks = Marks::new();
    for (index, written) in bytes.split(|&byte| byte == b'\n').enumerate() {
        let written = written.strip_suffix(b"\r").unwrap_or(written);
        if written.is_empty() {
            continue;
        }
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let (key, hash) = mark_parse(written).ok_or(MarksError::Malformed { line })?;
        marks.insert(key, Mark { hash, line });
    }
    Ok(marks)
}

fn mark_parse(written: &[u8]) -> Option<(MarkKey, u64)> {
    let written = std::str::from_utf8(written).ok()?;
    let (digits, test) = written.split_once(' ')?;
    let (root, name) = test.split_once(' ')?;
    let is_hash = digits.len() == HASH_DIGITS && digits.bytes().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'));
    if !is_hash || root.is_empty() || name.trim() != name || name.is_empty() {
        return None;
    }
    let key = MarkKey { name: name.to_owned(), root: root.to_owned() };
    Some((key, u64::from_str_radix(digits, 16).ok()?))
}

/// The program whose tests are judged: its root's scope, its tests in the order of their names, and which root scopes
/// still have a file.
pub(crate) struct JudgedProgram<'run> {
    pub root: &'run str,
    pub tests: &'run [TestFunction],
    pub root_exists: &'run dyn Fn(&str) -> bool,
}

/// What the marks say of a program's tests: the mark each has, `None` for one that never passed, those of the program
/// that no test has, and those of the project's other programs.
pub(crate) struct Judged {
    pub marked_as: Vec<Option<MarkKey>>,
    pub lost: Marks,
    pub elsewhere: Marks,
}

/// The order of the tests decides who takes a mark that two of them could.
pub(crate) fn marks_judge(marks: Marks, program: &JudgedProgram<'_>) -> Judged {
    let JudgedProgram { root, tests, root_exists } = program;
    let (mut elsewhere, mut lost) = (Marks::new(), Marks::new());
    for (key, mark) in marks {
        let is_judged = key.root == *root || !root_exists(&key.root);
        if is_judged { &mut lost } else { &mut elsewhere }.insert(key, mark);
    }
    let own = |test: &TestFunction| MarkKey { name: test.name.clone(), root: (*root).to_owned() };
    let mut marked_as: Vec<Option<MarkKey>> =
        tests.iter().map(|test| lost.remove_entry(&own(test)).map(|(key, _)| key)).collect();
    let unmarked = tests.iter().zip(&mut marked_as).filter(|(_, marked_as)| marked_as.is_none());
    for (test, marked_as) in unmarked {
        let named = lost.keys().find(|key| key.name == test.name);
        let former = named.or_else(|| lost.iter().find(|(_, mark)| mark.hash == test.hash).map(|(key, _)| key));
        if let Some(former) = former.cloned() {
            lost.remove(&former);
            *marked_as = Some(former);
        }
    }
    Judged { marked_as, lost, elsewhere }
}

/// What a run learned of one test, with the former mark that it took over.
pub(crate) struct MarkChange {
    pub key: MarkKey,
    pub hash: u64,
    pub former: Option<MarkKey>,
}

pub(crate) fn marks_write(files: &dyn FileSystem, path: &Path, changes: &[MarkChange]) -> Result<(), MarksError> {
    let _span = harness::probe!("test.marks_write", changes.len() as u64);
    // Another run may have marked its tests since this one began.
    let before = bytes_read(files, path).map_err(MarksError::Unread)?;
    let mut marks = marks_parse(&before)?;
    for change in changes {
        if let Some(former) = &change.former {
            marks.remove(former);
        }
        marks.insert(change.key.clone(), Mark { hash: change.hash, line: 0 });
    }
    let mut after = String::new();
    for (MarkKey { name, root }, mark) in &marks {
        after.push_str(&format!("{:0width$x} {root} {name}\n", mark.hash, width = HASH_DIGITS));
    }
    if after.as_bytes() == before {
        return Ok(());
    }
    if !files.exists(path) {
        return files.write(path, after.as_bytes()).map_err(MarksError::Unread);
    }
    let replacement = Replacement { path: path.to_path_buf(), before, after: after.into_bytes() };
    file_replace(files, &replacement).map(drop).map_err(|failed| MarksError::Unread(failed.error))
}
