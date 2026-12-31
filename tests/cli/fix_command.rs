//! `nya fix` through `cli::run`: which edits it applies, to which files, what it reports and what stops it, R-141,
//! R-001, R-337.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use harness::sim::{
    DirectoryEntry, EntryKind, FileSystem, Platform, READ_ERROR_CODE, RealFileSystem, SimulatedConsole,
};

use super::commands::platform_with_std;

/// A program without its `scope` line and with a stray `;`, each a certain edit away from checking.
const BROKEN: &str = "const helper := scope \"helper\";\n;\nconst main := fn() {\n    let count := helper.one();\n};\n";
const FIXED: &str =
    "scope main;\n\nconst helper := scope \"helper\";\n\nconst main := fn() {\n    let count := helper.one();\n};\n";
const HELPER_BROKEN: &str = "pub const one := fn() -> u32 {\n    return 1;\n};\n";

struct Run {
    code: u8,
    stdout: String,
    stderr: String,
}

fn nya(platform: &Platform, words: &[&str]) -> Run {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let code = cli::run(&arguments, &platform);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the output is UTF-8");
    Run { code, stdout: text(console.output()), stderr: text(console.error()) }
}

/// A simulated platform with the checkout's `std/` and `files` under `/project`, its current directory.
fn project(files: &[(&str, &str)]) -> Platform {
    let platform = platform_with_std(&[]);
    for (path, text) in files {
        platform.files.write(&Path::new("/project").join(path), text.as_bytes()).expect("the file writes");
    }
    platform
}

fn text_of(platform: &Platform, path: &str) -> String {
    let bytes = platform.files.read(&Path::new("/project").join(path)).expect("the file reads");
    String::from_utf8(bytes).expect("the file is UTF-8")
}

#[test]
fn fix_applies_the_certain_edits_of_every_file_of_the_program() {
    let platform = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN), ("other.nl", "const x := 1;\n")]);
    let run = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{}", run.stdout);
    assert_eq!(text_of(&platform, "main.nl"), FIXED);
    assert_eq!(text_of(&platform, "helper.nl"), format!("scope helper;\n\n{HELPER_BROKEN}"));
    assert_eq!(text_of(&platform, "other.nl"), "const x := 1;\n", "a file the program does not reach stays");
    assert!(run.stdout.contains("changed 2"), "{}", run.stdout);
    assert_eq!(nya(&platform, &["check", "/project/main.nl"]).code, 0);
    let again = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!((again.code, again.stdout.as_str()), (0, ""), "a second run changes nothing");
}

/// A file name of 255 bytes, the longest a file system holds, is fixed in place, though no name beside it could hold it
/// and more.
#[test]
fn fix_writes_a_file_of_the_longest_name() {
    let stem = "a".repeat(252);
    let real_root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fix_longest_name");
    let source = "const main := fn() {};\n";
    for (platform, root) in [(Platform::real(), real_root.as_path()), (project(&[]), Path::new("/project"))] {
        let path = root.join(format!("{stem}.nl"));
        platform.files.write(&path, source.as_bytes()).expect("the file writes");
        let run = nya(&platform, &["fix", path.to_str().expect("the path is UTF-8")]);
        let text = platform.files.read(&path).expect("the file reads");
        let entries = platform.files.read_dir(root).expect("the directory lists");
        harness::sim::files_remove(platform.files.as_ref(), root).expect("the files are removed");
        assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{}", run.stdout);
        assert_eq!(String::from_utf8(text).expect("UTF-8"), format!("scope {stem};\n\n{source}"));
        assert_eq!(entries, [path], "nothing stays beside it");
    }
}

#[test]
fn fix_reports_what_it_cannot_fix_over_the_fixed_text() {
    let source = "const main := fn() {\n    let count: u8 = 300;\n};\n";
    let platform = project(&[("main.nl", source)]);
    let run = nya(&platform, &["fix", "/project/main.nl", "-format", "json"]);
    assert_eq!(run.code, 1);
    let events: Vec<serde_json::Value> =
        run.stdout.lines().map(|line| serde_json::from_str(line).expect("every line is one JSON event")).collect();
    let [diagnostic, summary] = events.as_slice() else { panic!("one diagnostic is left: {events:?}") };
    let fixed = text_of(&platform, "main.nl");
    let line = fixed.lines().position(|line| line.contains("300")).expect("the line stands") + 1;
    assert_eq!(diagnostic["spans"][0]["line"], line, "its line is the fixed text's");
    let counts = &summary["counts"];
    assert_eq!((&counts["errors"], &counts["changed"], &counts["edits"]), (&1.into(), &1.into(), &1.into()));
}

/// The checker reads past a syntax error, so what it cannot check yet there does not end the run before the report.
#[test]
fn fix_reports_a_syntax_error_beside_a_form_of_a_later_phase() {
    let source = "scope main;\n\nconst a := ;\n\nconst b := fn() -> u32 {\n    return 1 + 2 * 3;\n};\n";
    let platform = project(&[("main.nl", source)]);
    let run = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!((run.code, run.stderr.as_str()), (1, ""), "{}", run.stdout);
    assert!(run.stdout.contains("N0003"), "{}", run.stdout);
}

#[test]
fn fix_leaves_a_number_with_a_leading_zero_alone() {
    for literal in ["0755", "0010", "0089", "00", "00.5"] {
        let source = format!("scope main;\n\nconst mode: f64 = {literal};\n");
        let platform = project(&[("main.nl", &source)]);
        let run = nya(&platform, &["fix", "/project/main.nl"]);
        assert_eq!(run.code, 1, "{literal} stays an error: {}", run.stdout);
        assert_eq!(text_of(&platform, "main.nl"), source);
    }
}

#[test]
fn fix_leaves_the_engine_as_it_ships() {
    let main = "scope main;\n\nconst helper := scope \"engine/helper\";\n";
    let platform = project(&[("main.nl", main)]);
    let shipped = Path::new("/toolchain/engine/helper.nl");
    platform.files.write(shipped, HELPER_BROKEN.as_bytes()).expect("the file writes");
    let run = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!(run.code, 1, "its error is reported: {}", run.stdout);
    assert_eq!(platform.files.read(shipped).expect("it reads"), HELPER_BROKEN.as_bytes());
}

#[test]
fn fix_edits_neither_the_toolchain_nor_a_vendored_package() {
    let vendored = "const one := 1;\n";
    let main = "scope main;\n\nconst library := scope \"vendor/library\";\n";
    let platform = project(&[("main.nl", main), ("vendor/library.nl", vendored)]);
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    let core = String::from_utf8(core).expect("language/core.nl is UTF-8").replacen("scope core;", ";", 1);
    platform.files.write(Path::new("/toolchain/language/core.nl"), core.as_bytes()).expect("the file writes");
    assert_eq!(nya(&platform, &["fix", "/project/main.nl"]).code, 1, "their errors are reported");
    assert_eq!(text_of(&platform, "vendor/library.nl"), vendored);
    assert_eq!(platform.files.read(Path::new("/toolchain/language/core.nl")).expect("it reads"), core.as_bytes());
    let beside = "const x := 1;\n";
    platform.files.write(Path::new("/project/vendor/beside.nl"), beside.as_bytes()).expect("the file writes");
    let importing = "const other := scope \"beside\";\n";
    platform.files.write(Path::new("/project/vendor/library.nl"), importing.as_bytes()).expect("the file writes");
    let named = nya(&platform, &["fix", "/project/vendor/library.nl"]);
    assert!(text_of(&platform, "vendor/library.nl").starts_with("scope library;"), "{}", named.stdout);
    assert_eq!(text_of(&platform, "vendor/beside.nl"), beside, "only the file named is edited");
}

/// Moving the first of several misplaced scope lines leaves the others as more errors than the one before, so the file
/// stays as it was, and the edit of the other file still applies.
#[test]
fn fix_keeps_a_file_its_edits_make_worse_and_fixes_the_others() {
    let main = "const helper := scope \"helper\";\nscope main;\nscope main;\nscope main;\n";
    let platform = project(&[("main.nl", main), ("helper.nl", HELPER_BROKEN)]);
    let run = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!((run.code, run.stderr.as_str()), (1, ""), "{}", run.stdout);
    assert_eq!(text_of(&platform, "main.nl"), main);
    assert_eq!(text_of(&platform, "helper.nl"), format!("scope helper;\n\n{HELPER_BROKEN}"));
    let again = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!((again.code, text_of(&platform, "main.nl").as_str()), (1, main));
}

#[test]
fn fix_of_no_file_is_a_usage_error_and_of_a_project_a_later_phase() {
    let platform = project(&[("main.nl", BROKEN)]);
    let missing = nya(&platform, &["fix", "/project/absent.nl"]);
    assert_eq!((missing.code, missing.stderr.as_str()), (2, "nya fix: `/project/absent.nl` does not exist\n"));
    let relative = nya(&platform, &["fix", "absent.nl"]);
    assert_eq!(relative.stderr, "nya fix: `absent.nl` does not exist: it is read from `/project`\n");
    for words in [&["fix"][..], &["fix", "/project"]] {
        let later = nya(&platform, words);
        assert_eq!(later.code, 2, "{words:?}");
        assert!(later.stderr.contains("P5"), "{}", later.stderr);
    }
    assert_eq!(text_of(&platform, "main.nl"), BROKEN);
}

#[test]
fn fix_keeps_a_declarations_doc_comment_on_it() {
    let source = "/// Adds one.\npub const add := fn(value: u32) -> u32 {\n    return value + 1;\n};\n";
    let platform = project(&[("main.nl", source)]);
    let run = nya(&platform, &["fix", "/project/main.nl"]);
    assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{}", run.stdout);
    assert_eq!(text_of(&platform, "main.nl"), format!("scope main;\n\n{source}"));
}

/// Files that a test scripts: symbolic links, reads that fail once, each the first of its path after a number of writes
/// and renames, renames that fail by their number among them, and saves by someone else, each just before the write or
/// rename of its number.
struct ScriptedFiles {
    files: Arc<dyn FileSystem>,
    links: Vec<(&'static str, &'static str)>,
    script: Mutex<Script>,
}

#[derive(Default)]
struct Script {
    reads_failing: Vec<(usize, &'static str)>,
    renames_failing: Range<usize>,
    /// Renames that take effect and report an error, as a retried one on a network file system does.
    renames_misreported: Range<usize>,
    saves: Vec<(usize, &'static str, &'static str)>,
    /// The writes and renames so far.
    steps: usize,
}

impl ScriptedFiles {
    fn platform(platform: &Platform, links: &[(&'static str, &'static str)], script: Script) -> Platform {
        let files = Self { files: platform.files.clone(), links: links.to_vec(), script: Mutex::new(script) };
        Platform { files: Arc::new(files), ..platform.clone() }
    }

    fn target(&self, path: &Path) -> PathBuf {
        let link = self.links.iter().find(|(link, _)| Path::new(link) == path);
        link.map_or_else(|| path.to_path_buf(), |(_, target)| PathBuf::from(target))
    }

    /// The number of this write or rename, its saves made.
    fn step(&self) -> io::Result<usize> {
        let mut script = self.script.lock().unwrap_or_else(PoisonError::into_inner);
        let step = script.steps;
        script.steps += 1;
        for (_, path, text) in script.saves.iter().filter(|(at, _, _)| *at == step) {
            self.files.write(Path::new(path), text.as_bytes())?;
        }
        Ok(step)
    }
}

impl FileSystem for ScriptedFiles {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        let mut script = self.script.lock().unwrap_or_else(PoisonError::into_inner);
        let steps = script.steps;
        let fails = |(after, failing): &(usize, &str)| steps >= *after && Path::new(failing) == path;
        if let Some(index) = script.reads_failing.iter().position(fails) {
            script.reads_failing.remove(index);
            return Err(io::Error::from_raw_os_error(READ_ERROR_CODE));
        }
        self.files.read_into(&self.target(path), bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.step()?;
        self.files.write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.files.entries(&self.target(path))
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        let is_link = self.links.iter().any(|(link, _)| Path::new(link) == path);
        if is_link { Some(EntryKind::Symlink) } else { self.files.entry_kind(path) }
    }

    fn exists(&self, path: &Path) -> bool {
        self.files.exists(&self.target(path))
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.files.remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let step = self.step()?;
        if self.script.lock().unwrap_or_else(PoisonError::into_inner).renames_failing.contains(&step) {
            return Err(io::Error::from_raw_os_error(READ_ERROR_CODE));
        }
        self.files.rename(from, to)?;
        if self.script.lock().unwrap_or_else(PoisonError::into_inner).renames_misreported.contains(&step) {
            return Err(io::Error::from_raw_os_error(READ_ERROR_CODE));
        }
        Ok(())
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.files.canonicalize(&self.target(path))
    }
}

/// The names under `/project`.
fn listing(platform: &Platform) -> Vec<String> {
    let entries = platform.files.read_dir(Path::new("/project")).expect("the project lists");
    entries.iter().map(|path| path.file_name().expect("a name").to_string_lossy().into_owned()).collect()
}

#[test]
fn fix_refuses_a_file_that_is_no_nya_source() {
    let source = "#include <stdio.h>\nint main(void) {\n    for (;;) { ; }\n}\n;\n";
    for (name, message) in [
        ("main.c", "is no `.nl` file"),
        ("notes.txt", "is no `.nl` file"),
        ("data.json", "is no `.nl` file"),
        ("notes", "is no `.nl` file"),
        ("face.ni", "not supported yet: P5"),
        ("data.nc", "not supported yet: P8"),
    ] {
        let platform = project(&[(name, source)]);
        let run = nya(&platform, &["fix", &format!("/project/{name}")]);
        assert_eq!(run.code, 2, "{name}: {}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains(message) && run.stderr.contains(name), "{name}: {}", run.stderr);
        assert_eq!(text_of(&platform, name), source, "{name} keeps its bytes");
    }
}

#[test]
fn fix_edits_no_vendored_or_toolchain_file_through_a_link() {
    let vendored = "const one := 1;\n";
    let main = "scope main;\n\nconst library := scope \"library\";\n";
    for target in ["/project/vendor/package/library.nl", "/toolchain/std/library.nl"] {
        let plain = project(&[("main.nl", main)]);
        plain.files.write(Path::new(target), vendored.as_bytes()).expect("the file writes");
        let platform = ScriptedFiles::platform(&plain, &[("/project/library.nl", target)], Script::default());
        let text = || String::from_utf8(plain.files.read(Path::new(target)).expect("it reads")).expect("it is UTF-8");
        let run = nya(&platform, &["fix", "/project/main.nl"]);
        assert_eq!((run.code, text().as_str()), (1, vendored), "{target}: {}", run.stdout);
        let named = nya(&platform, &["fix", "/project/library.nl"]);
        assert_eq!((named.code, text()), (0, format!("scope library;\n\n{vendored}")), "{}", named.stdout);
    }
}

/// A file whose first read failed has one diagnostic; were it read again, its own syntax errors would count against
/// edits that never touched it.
#[test]
fn fix_reads_a_file_that_did_not_read_only_once() {
    let helper = "scope helper;\nconst a := ;\nconst b := ;\nconst c := ;\n";
    let plain = project(&[("main.nl", "const helper := scope \"helper\";\n"), ("helper.nl", helper)]);
    let script = Script { reads_failing: vec![(0, "/project/helper.nl")], ..Script::default() };
    let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
    assert_eq!((run.code, run.stderr.as_str()), (1, ""), "{}", run.stdout);
    assert!(run.stdout.contains("errors 1, changed 1, edits 1"), "{}", run.stdout);
    assert_eq!(text_of(&plain, "main.nl"), "scope main;\n\nconst helper := scope \"helper\";\n");
    assert_eq!(text_of(&plain, "helper.nl"), helper);
}

/// The path of the old text that the message names for `path`.
fn old_text_named(error: &str, path: &str) -> PathBuf {
    let start = format!("`{path}` could not be put back, and its old text is in `");
    let rest = error.split_once(&start).unwrap_or_else(|| panic!("`{path}` is named: {error}")).1;
    PathBuf::from(rest.split_once('`').expect("the path ends").0)
}

#[test]
fn fix_keeps_and_names_the_old_text_it_cannot_put_back() {
    let plain = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN)]);
    let script = Script { renames_failing: 5..usize::MAX, ..Script::default() };
    let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
    assert_eq!(run.code, 3, "{}", run.stdout);
    assert_eq!(text_of(&plain, "main.nl"), BROKEN);
    let kept = old_text_named(&run.stdout, "/project/helper.nl");
    assert_eq!(plain.files.read(&kept).expect("the old text stands"), HELPER_BROKEN.as_bytes());
    assert_eq!(listing(&plain).len(), 3, "nothing else is left: {:?}", listing(&plain));
}

/// A save by someone else is never written over: not by the fix, `main.nl` saved while the new texts are staged, nor
/// by the undo, `helper.nl` saved between its rename and the failing one.
#[test]
fn fix_never_writes_over_a_save_made_during_the_run() {
    let saved = "scope main;\n\nconst saved := 1;\n";
    let plain = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN)]);
    let script = Script { saves: vec![(2, "/project/main.nl", saved)], ..Script::default() };
    let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
    assert_eq!(run.code, 3, "{}", run.stdout);
    assert!(run.stdout.contains("`/project/main.nl`") && run.stdout.contains("changed"), "{}", run.stdout);
    assert_eq!((text_of(&plain, "main.nl").as_str(), text_of(&plain, "helper.nl").as_str()), (saved, HELPER_BROKEN));
    assert_eq!(listing(&plain), ["helper.nl", "main.nl"]);

    let plain = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN)]);
    let script =
        Script { renames_failing: 5..usize::MAX, saves: vec![(5, "/project/helper.nl", saved)], ..Script::default() };
    let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
    assert_eq!((run.code, text_of(&plain, "helper.nl").as_str()), (3, saved), "{}", run.stdout);
    let kept = old_text_named(&run.stdout, "/project/helper.nl");
    assert_eq!(plain.files.read(&kept).expect("the old text stands"), HELPER_BROKEN.as_bytes());
}

/// An undo that cannot read a file does not know whose text stands there, so it puts nothing over it and names the old
/// text: `helper.nl` is saved, or not, after its rename, `main.nl`'s rename fails, and so does the undo's read.
#[test]
fn fix_undoes_no_file_it_cannot_read() {
    let saved = "scope helper;\n\nconst saved := 1;\n";
    let fixed = format!("scope helper;\n\n{HELPER_BROKEN}");
    for (saves, stands) in [(vec![(5, "/project/helper.nl", saved)], saved), (Vec::new(), fixed.as_str())] {
        let plain = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN)]);
        let reads_failing = vec![(6, "/project/helper.nl")];
        let script = Script { renames_failing: 5..6, saves, reads_failing, ..Script::default() };
        let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
        assert_eq!((run.code, text_of(&plain, "helper.nl").as_str()), (3, stands), "{}", run.stdout);
        let kept = old_text_named(&run.stdout, "/project/helper.nl");
        assert_eq!(plain.files.read(&kept).expect("the old text stands"), HELPER_BROKEN.as_bytes());
        assert_eq!(text_of(&plain, "main.nl"), BROKEN);
    }
}

/// A rename that reports an error may have taken effect, so what stands at its path decides: a fixed text is undone,
/// the undo's own rename read the same way, and a file that does not read has its old text kept and named.
#[test]
fn fix_undoes_a_rename_that_took_effect_and_reported_an_error() {
    for renames_misreported in [5..6, 5..usize::MAX] {
        let plain = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN)]);
        let script = Script { renames_misreported, ..Script::default() };
        let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
        assert_eq!(run.code, 3, "{}", run.stdout);
        assert_eq!(text_of(&plain, "main.nl"), BROKEN, "{}", run.stdout);
        assert_eq!(text_of(&plain, "helper.nl"), HELPER_BROKEN);
        assert!(run.stdout.contains("no file was written"), "{}", run.stdout);
        assert_eq!(listing(&plain), ["helper.nl", "main.nl"]);
    }
    let plain = project(&[("main.nl", BROKEN), ("helper.nl", HELPER_BROKEN)]);
    let reads_failing = vec![(6, "/project/main.nl"), (6, "/project/main.nl")];
    let script = Script { renames_misreported: 5..6, reads_failing, ..Script::default() };
    let run = nya(&ScriptedFiles::platform(&plain, &[], script), &["fix", "/project/main.nl"]);
    assert_eq!((run.code, text_of(&plain, "main.nl").as_str()), (3, FIXED), "{}", run.stdout);
    let kept = old_text_named(&run.stdout, "/project/main.nl");
    assert_eq!(plain.files.read(&kept).expect("the old text stands"), BROKEN.as_bytes());
    assert_eq!(text_of(&plain, "helper.nl"), HELPER_BROKEN);
}

/// A form of a later phase, here `==` over two structs, P6's, beside an error of its file: both commands report the
/// error and exit 1, R-142, and refuse the form once it stands alone.
#[test]
fn fix_exits_as_check_does_over_an_error_beside_a_form_of_a_later_phase() {
    let form = "scope main;\n\nconst Pair := struct { left: u32; };\n\nconst same := fn(a: Pair, b: Pair) -> b8 {\n    return a == b;\n};\n\nconst main := fn() {};\n";
    let both = format!("{form}\nconst wrong := fn() -> u32 {{\n    return true;\n}};\n");
    for (source, code) in [(form, 2), (&both, 1)] {
        let platform = project(&[("main.nl", source)]);
        for command in ["check", "fix"] {
            let run = nya(&platform, &[command, "/project/main.nl"]);
            assert_eq!(run.code, code, "nya {command}: {}{}", run.stdout, run.stderr);
        }
        assert_eq!(text_of(&platform, "main.nl"), source);
    }
}

/// What the rounds before a stop fixed is written, in every file: `nya check` reports `helper.nl`'s missing `;`, and
/// once it stands, only the form of a later phase in `main.nl` is left.
#[test]
fn fix_writes_the_files_it_fixed_before_the_program_stops_at_a_later_phase() {
    let main = "scope main;\n\nconst helper := scope \"helper\";\n\n\
                const Pair := struct { left: u32; };\n\n\
                const same := fn(a: Pair, b: Pair) -> b8 {\n    return a == b;\n};\n\n\
                const count := fn() -> u32 {\n    return helper.count();\n};\n\nconst main := fn() {};\n";
    let helper = |end: &str| format!("scope helper;\n\npub const count := fn() -> u32 {{\n    return 1{end}\n}};\n");
    let platform = project(&[("main.nl", main), ("helper.nl", &helper(""))]);
    let checked = nya(&platform, &["check", "/project/main.nl"]);
    assert_eq!(checked.code, 1, "{}{}", checked.stdout, checked.stderr);
    let phase = "nya fix: not supported yet: P6\n";
    let reported = format!("nya fix: changed `/project/helper.nl` before it stopped, edits 1\n{phase}");
    for stderr in [reported.as_str(), phase] {
        let run = nya(&platform, &["fix", "/project/main.nl"]);
        assert_eq!((run.code, run.stderr.as_str()), (2, stderr), "{}", run.stdout);
        assert_eq!(text_of(&platform, "helper.nl"), helper(";"));
        assert_eq!(text_of(&platform, "main.nl"), main);
    }
    assert_eq!(nya(&platform, &["check", "/project/main.nl"]).code, 2);
}

/// What the file's text alone decides is fixed though its program does not check yet, here for a pattern of a `let`,
/// P6's, and a phase that stops the run stays reported.
#[test]
fn fix_writes_new_names_with_as_where_the_program_stops_at_a_later_phase() {
    let source = |word| {
        format!(
            "scope main;\n\nconst io := scope \"std/io\";\n\nconst Size := struct {{ width: u32; }};\n\n\
             const measured := fn(size: Size) {{\n    let .{{ width{word}w }} := size;\n}};\n"
        )
    };
    let platform = project(&[("main.nl", &source(" = "))]);
    let run = nya(&platform, &["fix", "/project/main.nl"]);
    let reported = "nya fix: changed `/project/main.nl` before it stopped, edits 1\nnya fix: not supported yet: P6\n";
    assert_eq!((run.code, run.stderr.as_str()), (2, reported), "{}", run.stdout);
    assert_eq!(text_of(&platform, "main.nl"), source(" as "));

    let platform = project(&[("main.nl", &source(" = "))]);
    let counts = |run: &Run| {
        let last = run.stdout.lines().last().expect("a run ends in its summary");
        let summary: serde_json::Value = serde_json::from_str(last).expect("the summary is one JSON event");
        (summary["counts"]["changed"].clone(), summary["counts"]["edits"].clone())
    };
    let run = nya(&platform, &["fix", "/project/main.nl", "-format", "json"]);
    assert_eq!((run.code, counts(&run)), (2, (1.into(), 1.into())), "{}", run.stdout);
    let again = nya(&platform, &["fix", "/project/main.nl", "-format", "json"]);
    assert_eq!((again.code, counts(&again)), (2, (0.into(), 0.into())), "{}", again.stdout);
}
