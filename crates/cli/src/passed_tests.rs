//! The marks of the tests that have passed, R-443: the lines of `passed_tests.txt`.
//!
//! 1. `marks_place` finds the file that holds a program's marks: the nearest one from the root file's directory up to
//!    the project's root, else the one to be at the project's root.
//! 2. `marks_read` reads it, a missing one as no mark, and refuses a line of another form and a mark of the program in a
//!    file further up, in or above the project.
//! 3. `marks_judge` finds the mark of each test of a program: its own, else one whose test is gone and has the test's
//!    name or its hash. What no test has is lost, and what belongs to another program is left to that one's run.
//! 4. `marks_write` reads the file again, changes the marks this run learned of and writes it where a line differs.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use frontend::check::TestFunction;
use harness::sim::{FileSystem, Platform, Replacement, file_create, file_replace};

use crate::OBJECT_DIRECTORY;

/// The file's name.
const MARKS_FILE: &str = "passed_tests.txt";
/// The file whose lock a run takes to write its marks.
const LOCK_FILE: &str = "passed_tests.lock";
const HASH_DIGITS: usize = 16;
/// What stands before the two hexadecimal digits of a byte that a line cannot hold as it is.
const ESCAPE: u8 = b'\\';
/// How often a run tries to write its marks, since another program may change the file at any moment.
const WRITES_MAX: u32 = 2;

/// Whose mark it is: the symbol of a test without its return type, and the root file of the program that ran it,
/// `src/main.nl`, by its path from the directory of the marks.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) struct MarkKey {
    pub name: String,
    pub root: PathBuf,
}

/// What a mark says, and the line it stands in, from 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Mark {
    pub hash: u64,
    pub line: u32,
}

pub(crate) type Marks = BTreeMap<MarkKey, Mark>;

/// Why there are no marks to judge by, and the file it is about. A mark of the program is `Elsewhere` in a file further
/// up than the program's own, where it is to stand as `moved`.
#[derive(Debug)]
pub(crate) enum MarksError {
    Malformed { file: PathBuf, line: u32 },
    Elsewhere { file: PathBuf, line: u32, moved: String },
    Unread { file: PathBuf, error: io::Error },
}

/// Where a program's marks stand and what they call its root.
///
/// - `project`, links followed, is the project's root, from which every symbol is told.
/// - `directory`, links followed, holds the marks at `path`, and a run that writes them has the lock of `lock_path`.
/// - `scope` is the path of `directory` in the symbols of the project, `game.`, empty at the project's root. A line
///   leaves it out, so it stays right wherever the project begins.
/// - `further` are the directories further up with a marks file, above the project's root too: a `build.nl` that came or
///   went moved that root, and the program is to have no mark left there.
pub(crate) struct MarksPlace {
    project: PathBuf,
    pub directory: PathBuf,
    pub path: PathBuf,
    pub root: PathBuf,
    lock_path: PathBuf,
    scope: String,
    further: Vec<PathBuf>,
}

/// `root` is a loaded file and `project` the directory of its project or, for a file that stands alone, its own.
pub(crate) fn marks_place(files: &dyn FileSystem, project: &Path, root: &Path) -> io::Result<MarksPlace> {
    let project = files.canonicalize(project)?;
    let own = files.canonicalize(root.parent().unwrap_or(project.as_path()))?;
    let file = own.join(root.file_name().unwrap_or_default());
    let marked = own.ancestors().filter(|directory| files.exists(&directory.join(MARKS_FILE)));
    let mut further: Vec<PathBuf> = marked.map(Path::to_path_buf).collect();
    let is_nearest_inside = further.first().is_some_and(|nearest| nearest.starts_with(&project));
    let directory = if is_nearest_inside { further.remove(0) } else { project.clone() };
    let root = file.strip_prefix(&directory).unwrap_or(&file).to_path_buf();
    let scope = scope_of(directory.strip_prefix(&project).unwrap_or(Path::new("")));
    let lock_path = project.join(OBJECT_DIRECTORY).join(LOCK_FILE);
    Ok(MarksPlace { project, path: directory.join(MARKS_FILE), directory, root, lock_path, scope, further })
}

pub(crate) fn marks_read(files: &dyn FileSystem, place: &MarksPlace) -> Result<Marks, MarksError> {
    for directory in &place.further {
        let file = directory.join(MARKS_FILE);
        let below = place.directory.strip_prefix(directory).unwrap_or(&place.directory);
        let root = below.join(&place.root);
        let marks = marks_parse(&MarksText { bytes: &bytes_read(files, &file)?, file: &file, scope: "" })?;
        let first = marks.iter().filter(|(key, _)| key.root == root).min_by_key(|(_, mark)| mark.line);
        if let Some((MarkKey { name, .. }, mark)) = first {
            let key = MarkKey { name: symbol_from_further(name, directory, &place.project), root: place.root.clone() };
            let mut moved = String::new();
            mark_add(&mut moved, &MarkLine { key: &key, hash: mark.hash, scope: &place.scope });
            return Err(MarksError::Elsewhere { file, line: mark.line, moved: moved.trim_end().to_owned() });
        }
    }
    marks_parse(&MarksText { bytes: &bytes_read(files, &place.path)?, file: &place.path, scope: &place.scope })
}

/// The symbol in `project` of the test that a line of the marks file in `directory`, further up, calls `name`. Above the
/// project the name begins with the path down to it, which a symbol of the project does not have.
fn symbol_from_further(name: &str, directory: &Path, project: &Path) -> String {
    if let Ok(inside) = directory.strip_prefix(project) {
        return symbol_from_line(name.to_owned(), &scope_of(inside));
    }
    let above = scope_of(project.strip_prefix(directory).unwrap_or(Path::new("")));
    name.strip_prefix(&above).unwrap_or(name).to_owned()
}

/// The path of a directory as the symbols of what is below it begin, `game.`.
fn scope_of(directory: &Path) -> String {
    directory.iter().map(|name| format!("{}.", name.to_string_lossy())).collect()
}

fn bytes_read(files: &dyn FileSystem, path: &Path) -> Result<Vec<u8>, MarksError> {
    match files.read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read.map_err(|error| MarksError::Unread { file: path.to_path_buf(), error }),
    }
}

/// What a marks file holds. `scope` is that of its directory.
struct MarksText<'text> {
    bytes: &'text [u8],
    file: &'text Path,
    scope: &'text str,
}

/// The marks in any order, the last of one test counting.
fn marks_parse(text: &MarksText<'_>) -> Result<Marks, MarksError> {
    let MarksText { bytes, file, scope } = text;
    let mut marks = Marks::new();
    for (index, written) in bytes.split(|&byte| byte == b'\n').enumerate() {
        let written = written.strip_suffix(b"\r").unwrap_or(written);
        if written.is_empty() {
            continue;
        }
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let (key, hash) =
            mark_parse(written, scope).ok_or_else(|| MarksError::Malformed { file: file.to_path_buf(), line })?;
        marks.insert(key, Mark { hash, line });
    }
    Ok(marks)
}

fn mark_parse(written: &[u8], scope: &str) -> Option<(MarkKey, u64)> {
    let written = std::str::from_utf8(written).ok()?;
    let (digits, test) = written.split_once(' ')?;
    let (root, name) = test.split_once(' ')?;
    let is_hash = digits.len() == HASH_DIGITS && digits.bytes().all(is_hexadecimal);
    if !is_hash || root.is_empty() || name.is_empty() {
        return None;
    }
    let root = path_from_bytes(bytes_unescape(root)?)?;
    let name = String::from_utf8(bytes_unescape(name)?).ok()?;
    let key = MarkKey { name: symbol_from_line(name, scope), root };
    Some((key, u64::from_str_radix(digits, 16).ok()?))
}

/// What a line begins the name of a test with that stands outside the directory of the marks, a character that no
/// symbol has.
const OUTSIDE: char = '/';

fn symbol_from_line(name: String, scope: &str) -> String {
    if scope.is_empty() {
        return name;
    }
    name.strip_prefix(OUTSIDE).map_or_else(|| format!("{scope}{name}"), str::to_owned)
}

fn symbol_for_line(symbol: &str, scope: &str) -> String {
    symbol.strip_prefix(scope).map_or_else(|| format!("{OUTSIDE}{symbol}"), str::to_owned)
}

fn is_hexadecimal(digit: u8) -> bool {
    matches!(digit, b'0'..=b'9' | b'a'..=b'f')
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps, reason = "elsewhere a path is no sequence of bytes")]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(OsString::from_vec(bytes).into())
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    Some(OsString::from(String::from_utf8(bytes).ok()?).into())
}

fn bytes_unescape(written: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(written.len());
    let mut rest = written.as_bytes();
    while let Some((&first, behind)) = rest.split_first() {
        rest = behind;
        if first != ESCAPE {
            bytes.push(first);
            continue;
        }
        let (digits, behind) = rest.split_at_checked(2)?;
        if !digits.iter().copied().all(is_hexadecimal) {
            return None;
        }
        bytes.push(u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?);
        rest = behind;
    }
    Some(bytes)
}

/// One mark as a file in the directory of the scope `scope` is to hold it.
struct MarkLine<'mark> {
    key: &'mark MarkKey,
    hash: u64,
    scope: &'mark str,
}

/// Adds the line of one mark, which `mark_parse` reads back.
fn mark_add(lines: &mut String, line: &MarkLine<'_>) {
    let MarkLine { key, hash, scope } = line;
    lines.push_str(&format!("{hash:0HASH_DIGITS$x} "));
    for (index, name) in key.root.iter().enumerate() {
        if index > 0 {
            lines.push('/');
        }
        escaped_add(lines, name.as_encoded_bytes(), |character| character == ' ');
    }
    lines.push(' ');
    escaped_add(lines, symbol_for_line(&key.name, scope).as_bytes(), |_| false);
    lines.push('\n');
}

/// Adds the text of `bytes`, but as `\` and two digits each control character, each `\`, each byte that is no UTF-8 and
/// each ASCII character that `is_special` names.
fn escaped_add(lines: &mut String, bytes: &[u8], is_special: fn(char) -> bool) {
    let byte_add = |lines: &mut String, byte: u8| lines.push_str(&format!("{}{byte:02x}", char::from(ESCAPE)));
    for chunk in bytes.utf8_chunks() {
        for character in chunk.valid().chars() {
            match u8::try_from(character) {
                Ok(byte) if byte.is_ascii_control() || byte == ESCAPE || is_special(character) => byte_add(lines, byte),
                _ => lines.push(character),
            }
        }
        chunk.invalid().iter().for_each(|&byte| byte_add(lines, byte));
    }
}

/// The program whose tests are judged: its root as the marks call it, its tests in the order of their names, and which
/// roots still have a file.
pub(crate) struct JudgedProgram<'run> {
    pub root: &'run Path,
    pub tests: &'run [TestFunction],
    pub root_exists: &'run dyn Fn(&Path) -> bool,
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
    let own = |test: &TestFunction| MarkKey { name: test.name.clone(), root: root.to_path_buf() };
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

/// Runs that end at once take turns by a lock. An editor or git takes none, so a file that changed between the read and
/// the write is read once more.
pub(crate) fn marks_write(platform: &Platform, place: &MarksPlace, changes: &[MarkChange]) -> Result<(), MarksError> {
    let _span = harness::probe!("test.marks_write", changes.len() as u64);
    if changes.is_empty() {
        return Ok(());
    }
    let files = &*platform.files;
    let path = place.path.as_path();
    // Without the lock, which a network file system may refuse, the second try alone is left.
    let _lock = files.lock(&place.lock_path);
    let mut tries = 0;
    loop {
        tries += 1;
        let before = bytes_read(files, path)?;
        let after = marks_change(&MarksText { bytes: &before, file: path, scope: &place.scope }, changes)?;
        if after == before {
            return Ok(());
        }
        let replacement = Replacement { path: path.to_path_buf(), before, after };
        let Err(error) = marks_replace(platform, &replacement) else { return Ok(()) };
        let has_changed = bytes_read(files, path)? != replacement.before;
        if !has_changed || tries == WRITES_MAX {
            return Err(MarksError::Unread { file: replacement.path, error });
        }
    }
}

/// The file's bytes once `changes` are made to those it has.
fn marks_change(before: &MarksText<'_>, changes: &[MarkChange]) -> Result<Vec<u8>, MarksError> {
    let mut marks = marks_parse(before)?;
    for change in changes {
        if let Some(former) = &change.former {
            marks.remove(former);
        }
        marks.insert(change.key.clone(), Mark { hash: change.hash, line: 0 });
    }
    let mut lines = String::with_capacity(before.bytes.len());
    for (key, mark) in &marks {
        mark_add(&mut lines, &MarkLine { key, hash: mark.hash, scope: before.scope });
    }
    Ok(lines.into_bytes())
}

/// Gives the file its new bytes in one step, unless it no longer holds those it had.
fn marks_replace(platform: &Platform, replacement: &Replacement) -> io::Result<()> {
    if replacement.before.is_empty() && !platform.files.exists(&replacement.path) {
        return file_create(platform, &replacement.path, &replacement.after);
    }
    file_replace(&*platform.files, replacement).map(drop).map_err(|failed| failed.error)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use harness::sim::{DirectoryEntry, EntryKind, Faults, Random, Seed, SeededTest, SimulatedFileSystem, seeded_run};

    use super::*;

    const PATH: &str = "/project/passed_tests.txt";
    const ROOT: &str = "/project/main.nl";
    const LINE_TESTS: SeededTest = SeededTest::new("cli", "every_path_and_name_reads_back_from_its_line", 2_000);

    /// Pieces of paths and names that a line of words would lose, and some it would not.
    const PIECES: &[&[u8]] = &[
        b" ",
        b"  ",
        b"\n",
        b"\r",
        b"\t",
        b"\\",
        b"\\0a",
        b"\\\\",
        b"\x00",
        b"\x7f",
        b"\xff",
        b"\xc3",
        b".",
        b"..",
        b"v1.2",
        b"main",
        b".nl",
        b"()",
        b"(a, b)",
        b"<<<<<<< HEAD",
        b"0123456789abcdef",
        "ü".as_bytes(),
        "\u{85}".as_bytes(),
        "\u{a0}".as_bytes(),
        "\u{2028}".as_bytes(),
        "猫".as_bytes(),
    ];

    fn text_parse(text: &str, scope: &str) -> Result<Marks, MarksError> {
        marks_parse(&MarksText { bytes: text.as_bytes(), file: Path::new(PATH), scope })
    }

    fn pieces_join(random: &mut Random) -> Vec<u8> {
        let mut joined = Vec::new();
        for _ in 0..=random.below(5) {
            joined.extend_from_slice(PIECES[random.below(PIECES.len() as u64) as usize]);
        }
        joined
    }

    /// The name of a file, which holds neither a `/` nor a NUL and is no `.` or `..`.
    fn file_name_draw(random: &mut Random) -> Vec<u8> {
        let mut name = pieces_join(random);
        name.retain(|&byte| byte != 0);
        name.push(b'_');
        name
    }

    #[test]
    fn every_path_and_name_reads_back_from_its_line() {
        seeded_run(&LINE_TESTS, |seed: Seed| {
            let mut random = Random::from_seed(seed.stream(0));
            let scope = ["", "game.", "v1.2."][random.below(3) as usize];
            let mut marks = Marks::new();
            for _ in 0..random.below(6) {
                let names: Vec<Vec<u8>> = (0..=random.below(3)).map(|_| file_name_draw(&mut random)).collect();
                let root = path_from_bytes(names.join(&b'/')).ok_or("a path of bytes")?;
                let inside = if random.happens(500) { scope } else { "" };
                let name = format!("{inside}{}", String::from_utf8_lossy(&pieces_join(&mut random)));
                marks.insert(MarkKey { name, root }, Mark { hash: random.next_u64(), line: 0 });
            }
            let mut lines = String::new();
            marks.iter().for_each(|(key, mark)| mark_add(&mut lines, &MarkLine { key, hash: mark.hash, scope }));
            let read = text_parse(&lines, scope).map_err(|error| format!("{error:?} in {lines:?}"))?;
            let hashes = |marks: &Marks| marks.iter().map(|(key, mark)| (key.clone(), mark.hash)).collect::<Vec<_>>();
            if hashes(&read) != hashes(&marks) || lines.lines().count() != marks.len() {
                return Err(format!("{marks:?} is written as {lines:?} and read as {read:?}"));
            }
            Ok(())
        });
    }

    #[test]
    fn a_line_with_half_an_escape_is_no_mark() {
        for line in ["0000000000000000 ma\\2 main.a()", "0000000000000000 main.nl main.a()\\zz", "0 main.nl main.a()"] {
            assert!(matches!(text_parse(line, ""), Err(MarksError::Malformed { line: 1, .. })), "{line}");
        }
    }

    /// A file system on which somebody else saves the marks right before a run puts its own in place, once for each of
    /// `saves`.
    struct SavedMeanwhile {
        files: SimulatedFileSystem,
        saves: Mutex<Vec<&'static str>>,
    }

    impl FileSystem for SavedMeanwhile {
        fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
            self.files.read_into(path, bytes)
        }
        fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.files.write(path, bytes)
        }
        fn write_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            if let Some(saved) = harness::jobs::lock(&self.saves).pop() {
                self.files.write(Path::new(PATH), saved.as_bytes())?;
            }
            self.files.write_synced(path, bytes)
        }
        fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
            self.files.entries(path)
        }
        fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
            self.files.entry_kind(path)
        }
        fn exists(&self, path: &Path) -> bool {
            self.files.exists(path)
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            self.files.remove_file(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.files.rename(from, to)
        }
    }

    const FIRST: &str = "0000000000000001 main.nl main.first()\n";
    const SECOND: &str = "0000000000000002 main.nl main.second()\n";
    const THIRD: &str = "0000000000000003 main.nl main.third()\n";

    /// What the marks are after a run that marks `main.first()` while others save `saves`, the last of them first, and
    /// whether the run could write them.
    fn marks_after(before: Option<&str>, saves: Vec<&'static str>) -> (String, bool) {
        let files = SavedMeanwhile { files: SimulatedFileSystem::new(Seed(0), Faults::NONE), saves: Mutex::new(saves) };
        files.write(Path::new(ROOT), b"scope main;\n").expect("the root file writes");
        if let Some(before) = before {
            files.write(Path::new(PATH), before.as_bytes()).expect("the marks write");
        }
        let platform = Platform { files: Arc::new(files), ..Platform::simulated(Seed(0), Faults::NONE) };
        let key = MarkKey { name: "main.first()".to_owned(), root: "main.nl".into() };
        let changes = [MarkChange { key, hash: 1, former: None }];
        let place = marks_place(&*platform.files, Path::new("/project"), Path::new(ROOT));
        let place = place.expect("the project is there");
        let is_written = marks_write(&platform, &place, &changes).is_ok();
        let left = platform.files.read_dir(Path::new("/project")).expect("the project lists");
        assert_eq!(left, [Path::new(ROOT), Path::new(PATH)], "nothing is left beside the marks");
        let marks = platform.files.read(Path::new(PATH)).expect("the marks read");
        (String::from_utf8(marks).expect("the marks are text"), is_written)
    }

    #[test]
    fn marks_saved_by_another_meanwhile_are_kept() {
        let both = format!("{FIRST}{SECOND}");
        assert_eq!(marks_after(None, vec![]), (FIRST.to_owned(), true));
        assert_eq!(marks_after(None, vec![SECOND]), (both.clone(), true), "the file was made meanwhile");
        assert_eq!(marks_after(Some(THIRD), vec![SECOND]), (both, true), "the file was changed meanwhile");
        assert_eq!(marks_after(Some(THIRD), vec![THIRD, SECOND]), (THIRD.to_owned(), false), "and changed again");
    }
}
