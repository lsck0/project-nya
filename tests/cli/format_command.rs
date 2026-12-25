//! `nya format` through `cli::run`: which files its paths reach, in place, under `+check` and over standard input, and
//! what stops it, R-004, R-001, R-337.

use std::io;
use std::path::Path;
use std::sync::Arc;

use harness::sim::{Console, FaultKind, Faults, Platform, ProcessCommand, Seed, SimulatedConsole};

/// Two spaces of indentation, which the formatter writes as four.
const UNFORMATTED: &str = "scope main;\n\nconst main := fn() {\n  let value: u32 = 1;\n};\n";
const FORMATTED: &str = "scope main;\n\nconst main := fn() {\n    let value: u32 = 1;\n};\n";
/// Unformatted, with a statement that does not parse.
const BROKEN: &str = "scope main;\n\nconst main := fn() {\n  let value: u32 = (;\n};\n";

struct Run {
    code: u8,
    stdout: String,
    stderr: String,
}

/// `nya` with `words` over `platform`, its standard input `input`.
fn nya(platform: &Platform, words: &[&str], input: &str) -> Run {
    let console = Arc::new(SimulatedConsole::with_input(input.as_bytes().to_vec()));
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let code = cli::run(&arguments, &platform);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the output is UTF-8");
    Run { code, stdout: text(console.output()), stderr: text(console.error()) }
}

/// A simulated platform, its current directory `/project`, holding `files` under it.
fn project(files: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(Seed(1), Faults::NONE);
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
fn format_walks_directories_past_generated_vendored_and_hidden_entries() {
    let skipped = ["out/generated.nl", "vendor/host/library.nl", "game/out/b.nl", ".hidden/c.nl", ".d.nl"];
    let reached = ["main.nl", "game/player.nl", "game/deep/enemy.nl"];
    let mut files: Vec<(&str, &str)> = skipped.iter().chain(&reached).map(|path| (*path, UNFORMATTED)).collect();
    files.push(("notes.txt", "  as it is"));
    for words in [
        &["format"][..],
        &["format", "."],
        &["format", "/project"],
        &["format", "main.nl", "game", "./game"],
        &["format", "game/../main.nl", "main.nl", "game", "../project/game/"],
    ] {
        let platform = project(&files);
        let run = nya(&platform, words, "");
        assert_eq!((run.code, run.stdout.as_str(), run.stderr.as_str()), (0, "format: changed 3\n", ""), "{words:?}");
        for path in reached {
            assert_eq!(text_of(&platform, path), FORMATTED, "{words:?}: {path}");
        }
        for path in skipped {
            assert_eq!(text_of(&platform, path), UNFORMATTED, "{words:?}: {path}");
        }
        let again = nya(&platform, words, "");
        assert_eq!((again.code, again.stdout.as_str()), (0, ""), "{words:?}: a second run changes nothing");
    }
}

/// A project below the directory is formatted with it: what belongs to a project, R-442, is no question of its layout.
#[test]
fn format_walks_into_the_projects_below_a_directory() {
    let nested = "tools/maker/maker.nl";
    let platform =
        project(&[("tools/build.nl", FORMATTED), ("tools/maker/build.nl", FORMATTED), (nested, UNFORMATTED)]);
    assert_eq!(nya(&platform, &["format", "+check"], "").code, 1);
    assert_eq!(nya(&platform, &["format", "tools"], "").code, 0);
    assert_eq!(text_of(&platform, nested), FORMATTED);
}

#[test]
fn format_reaches_a_skipped_path_that_is_named() {
    let platform = project(&[("vendor/host/library.nl", UNFORMATTED), ("out/generated.nl", UNFORMATTED)]);
    assert_eq!(nya(&platform, &["format", "vendor", "out/generated.nl"], "").code, 0);
    assert_eq!(text_of(&platform, "vendor/host/library.nl"), FORMATTED);
    assert_eq!(text_of(&platform, "out/generated.nl"), FORMATTED);
}

#[test]
fn format_check_names_each_difference_at_its_place_and_counts_them() {
    let platform = project(&[("a.nl", UNFORMATTED), ("b.nl", FORMATTED), ("c/d.nl", UNFORMATTED)]);
    let run = nya(&platform, &["format", "+check"], "");
    assert_eq!(run.code, 1);
    let named = "a.nl:4:3: not formatted\nc/d.nl:4:3: not formatted\nformat: changed 2\n";
    assert_eq!((run.stdout.as_str(), run.stderr.as_str()), (named, ""));
    assert_eq!(text_of(&platform, "a.nl"), UNFORMATTED, "+check writes nothing");
    let json = nya(&platform, &["format", "+check", "-format", "json"], "");
    assert_eq!((json.code, json.stderr.as_str()), (1, ""));
    let events: Vec<serde_json::Value> =
        json.stdout.lines().map(|line| serde_json::from_str(line).expect("every line is one JSON event")).collect();
    let [differences @ .., summary] = events.as_slice() else { panic!("a summary closes the output") };
    let difference =
        |file: &str| serde_json::json!({ "nya": 1, "event": "difference", "file": file, "line": 4, "column": 3 });
    assert_eq!(differences, [difference("a.nl"), difference("c/d.nl")], "one event per file, in path order");
    assert_eq!((&summary["event"], &summary["counts"]["changed"]), (&"summary".into(), &2.into()));
}

#[test]
fn format_leaves_a_file_with_syntax_errors_and_formats_the_others() {
    let platform = project(&[("broken.nl", BROKEN), ("main.nl", UNFORMATTED)]);
    let run = nya(&platform, &["format"], "");
    assert_eq!(run.code, 1);
    assert!(run.stdout.contains("broken.nl:4:"), "the diagnostic names the file: {}", run.stdout);
    assert_eq!(text_of(&platform, "broken.nl"), BROKEN);
    assert_eq!(text_of(&platform, "main.nl"), FORMATTED);
}

/// A disk that fails to sync a directory once its files are renamed may yet lose the new names, so the run says so.
#[test]
fn format_whose_directory_does_not_sync_ends_with_the_environments_code() {
    let mut directories_failed = 0;
    for seed in 0..40 {
        let faults = Faults::NONE.with(FaultKind::SyncError, 500);
        let platform = Platform::simulated(Seed(seed), faults);
        platform.files.write(Path::new("/project/main.nl"), UNFORMATTED.as_bytes()).expect("the file writes");
        let run = nya(&platform, &["format"], "");
        let has_failed = platform.faults.fired().iter().any(|fault| fault.at == Path::new("/project"));
        let is_told = run.stderr.contains("nya format: `/project` was not synced to the disk");
        assert_eq!((is_told, run.code == 3 && is_told), (has_failed, has_failed), "seed {seed}: {}", run.stderr);
        directories_failed += usize::from(has_failed);
    }
    assert!(directories_failed > 0, "no seed failed the directory's sync");
}

#[test]
fn format_formats_standard_input_to_standard_output() {
    let platform = project(&[]);
    let run = nya(&platform, &["format", "-"], UNFORMATTED);
    assert_eq!((run.code, run.stdout.as_str(), run.stderr.as_str()), (0, FORMATTED, ""));
    let check = nya(&platform, &["format", "-", "+check"], UNFORMATTED);
    let named = "<stdin>:4:3: not formatted\nformat: changed 1\n";
    assert_eq!((check.code, check.stdout.as_str(), check.stderr.as_str()), (1, named, ""), "+check writes no source");
    let broken = nya(&platform, &["format", "-"], BROKEN);
    assert_eq!(broken.code, 1);
    assert!(broken.stdout.contains("<stdin>:4:") && !broken.stdout.contains("};\n"), "{}", broken.stdout);
    let json = nya(&platform, &["format", "-", "-format", "json"], UNFORMATTED);
    let output: serde_json::Value =
        serde_json::from_str(json.stdout.lines().next().expect("an output event")).expect("JSON");
    assert_eq!((&output["event"], &output["text"]), (&"output".into(), &FORMATTED.into()));
}

/// A console whose standard output takes nothing, as a full disk's.
struct FullConsole(SimulatedConsole);

impl Console for FullConsole {
    fn output_write(&self, _bytes: &[u8]) {}

    fn output_error(&self) -> Option<String> {
        Some(io::Error::from(io::ErrorKind::StorageFull).to_string())
    }

    fn error_write(&self, bytes: &[u8]) {
        self.0.error_write(bytes);
    }

    fn output_is_terminal(&self) -> bool {
        false
    }

    fn input_read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.input_read(buffer)
    }
}

#[test]
fn format_of_standard_input_fails_when_its_output_does_not_write() {
    for form in ["short", "json"] {
        let console = Arc::new(FullConsole(SimulatedConsole::with_input(UNFORMATTED.as_bytes().to_vec())));
        let platform = Platform { console: console.clone(), ..project(&[]) };
        let code = cli::run(&["format", "-", "-format", form].map(str::to_owned), &platform);
        let error = String::from_utf8(console.0.error()).expect("the messages are UTF-8");
        assert_eq!(code, 3, "{form}: {error}");
        assert!(error.starts_with("nya: the output was not written: "), "{form}: {error}");
    }
}

#[test]
fn format_usage_errors_name_every_path_and_write_nothing() {
    let cases: &[(&[&str], &str)] = &[
        (
            &["main.nl", "gone.nl", "lost"],
            "nya format: `gone.nl` does not exist: it is read from `/project`\nnya format: `lost` does not exist: it is read from `/project`\n",
        ),
        (&["main.nl", ""], "nya format: `` does not exist: it is read from `/project`\n"),
        (&[""], "nya format: `` does not exist: it is read from `/project`\n"),
        (&["main.nl", "main.nl/x.nl"], "nya format: `main.nl/x.nl` does not exist: it is read from `/project`\n"),
        (&["main.nl", "notes.txt"], "nya format: `notes.txt` is no `.nl` file\n"),
        (&["main.nl", "-"], "nya format: `-`, standard input, stands alone\n"),
        (&["main.nl", "c.ni"], "nya format: `c.ni`: not supported yet: P5\n"),
        (&["main.nl", "data"], "nya format: `data/table.nc`: not supported yet: P8\n"),
    ];
    for (paths, expected) in cases {
        let files = [("main.nl", UNFORMATTED), ("notes.txt", ""), ("c.ni", ""), ("data/table.nc", "")];
        let platform = project(&files);
        let words: Vec<&str> = std::iter::once("format").chain(paths.iter().copied()).collect();
        let run = nya(&platform, &words, "");
        assert_eq!((run.code, run.stderr.as_str()), (2, *expected), "{paths:?}");
        assert_eq!(text_of(&platform, "main.nl"), UNFORMATTED, "{paths:?}: nothing is written");
    }
}

/// A program of the machine run to its end, which must succeed.
#[cfg(unix)]
fn machine_run(platform: &Platform, words: &[&str]) {
    let command = ProcessCommand {
        program: words[0].into(),
        arguments: words[1..].iter().map(|word| (*word).into()).collect(),
        directory: None,
        environment: Vec::new(),
    };
    let output = platform.processes.run(&command).expect("the program starts");
    assert_eq!(output.code, Some(0), "{words:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// On the real file system a file keeps its mode, a link given by name stays a link to the file it formats, a walk
/// follows no link, a read-only file stays as it is with exit 3, and no file is left beside a formatted one.
#[cfg(unix)]
#[test]
fn format_keeps_modes_and_links_on_the_real_file_system() {
    let platform = Platform::real();
    let root = "target/cli_format";
    let at = |path: &str| format!("{root}/{path}");
    machine_run(&platform, &["rm", "-rf", root]);
    let read = |path: &str| {
        String::from_utf8(platform.files.read(Path::new(&at(path))).expect("the file reads")).expect("UTF-8")
    };
    for path in ["walked/main.nl", "elsewhere/linked.nl", "locked.nl"] {
        platform.files.write(Path::new(&at(path)), UNFORMATTED.as_bytes()).expect("the file writes");
    }
    machine_run(&platform, &["chmod", "751", &at("walked/main.nl")]);
    machine_run(&platform, &["chmod", "444", &at("locked.nl")]);
    machine_run(&platform, &["ln", "-s", "../elsewhere/linked.nl", &at("walked/link.nl")]);
    machine_run(&platform, &["ln", "-s", "../walked", &at("walked/cycle")]);

    let walk = nya(&platform, &["format", &at("walked")], "");
    assert_eq!((walk.code, walk.stdout.as_str()), (0, "format: changed 1\n"), "{}", walk.stderr);
    assert_eq!((read("walked/main.nl").as_str(), read("elsewhere/linked.nl").as_str()), (FORMATTED, UNFORMATTED));
    machine_run(&platform, &["sh", "-c", &format!("test \"$(stat -c %a {})\" = 751", at("walked/main.nl"))]);

    let link = nya(&platform, &["format", &at("walked/link.nl")], "");
    assert_eq!((link.code, read("elsewhere/linked.nl").as_str()), (0, FORMATTED), "{}", link.stderr);
    machine_run(&platform, &["test", "-L", &at("walked/link.nl")]);

    platform.files.write(Path::new(&at("elsewhere/linked.nl")), UNFORMATTED.as_bytes()).expect("the file writes");
    let (target, dotted) = (at("elsewhere/linked.nl"), at("walked/../elsewhere/linked.nl"));
    let check = nya(&platform, &["format", "+check", &at("walked/link.nl"), &target, &dotted], "");
    let named = format!("{}:4:3: not formatted\nformat: changed 1\n", at("walked/link.nl"));
    assert_eq!((check.code, check.stdout, check.stderr.as_str()), (1, named, ""));
    let once = nya(&platform, &["format", &target, &at("walked/link.nl"), &dotted], "");
    assert_eq!((once.code, once.stdout.as_str()), (0, "format: changed 1\n"), "{}", once.stderr);
    assert_eq!(read("elsewhere/linked.nl"), FORMATTED);

    let locked = nya(&platform, &["format", &at("locked.nl")], "");
    assert_eq!((locked.code, read("locked.nl").as_str()), (3, UNFORMATTED));
    let named = format!("{0}:1:1: error[N0028]: `{0}` was not written: ", at("locked.nl"));
    assert!(locked.stdout.starts_with(&named) && locked.stderr.is_empty(), "{}{}", locked.stdout, locked.stderr);

    let left = harness::sim::directory_files(platform.files.as_ref(), Path::new(&at("elsewhere"))).expect("it lists");
    assert_eq!(left.len(), 1, "nothing stays beside the formatted file: {left:?}");
    machine_run(&platform, &["rm", "-rf", root]);
}

/// A file name of 255 bytes, the longest a file system holds, is formatted in place, though no name beside it could
/// hold it and more.
#[test]
fn format_writes_a_file_of_the_longest_name() {
    let name = format!("{}.nl", "a".repeat(252));
    let real_root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("format_longest_name");
    for (platform, root) in [(Platform::real(), real_root.as_path()), (project(&[]), Path::new("/project"))] {
        let path = root.join(&name);
        platform.files.write(&path, UNFORMATTED.as_bytes()).expect("the file writes");
        let run = nya(&platform, &["format", path.to_str().expect("UTF-8")], "");
        let text = platform.files.read(&path).expect("the file reads");
        let entries = platform.files.read_dir(root).expect("the directory lists");
        harness::sim::files_remove(platform.files.as_ref(), root).expect("the files are removed");
        assert_eq!((run.code, run.stdout.as_str()), (0, "format: changed 1\n"), "{}", run.stderr);
        assert_eq!((text, entries), (FORMATTED.as_bytes().to_vec(), vec![path]), "nothing stays beside it");
    }
}
