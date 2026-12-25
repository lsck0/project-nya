//! Rename and semantic tokens through the scripted client, R-005: the edits by file, a refusal with its reason, what
//! a client that asks first is told, and the tokens of the operators a declaration with a body defines.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fuzz::session::{Script, Transcript, document_place, edits_apply, position};
use harness::sim::{
    DirectoryEntry, EntryKind, FailingReads, FileSystem, Platform, ReadFailure, RealFileSystem, Seed,
    SimulatedEnvironment,
};
use serde_json::{Value, json};

use crate::{INITIALIZE_ID, script_platform, script_platform_loose};

const MAIN_URI: &str = "file:///project/main.nl";
const SHAPES_URI: &str = "file:///project/shapes.nl";
const MAIN: &str = "scope main;

const shapes := scope \"shapes\";

const area := fn(box: shapes.Box) -> u64 {
    return shapes.twice(box.height);
};
";
const SHAPES: &str = "scope shapes;

pub const Box := struct {
    width: u32;
    height: u64;
};

pub const twice := fn(value: u64) -> u64 {
    return value + value;
};
";
/// `..` and `..=` have a body in `std/core`, while `+` of an integer is the machine's and `and` a word.
const OPERATORS: &str = "scope main;

const ranges := fn(at: u64) -> u64 {
    let range := at .. 7; let full := at ..= 9;
    let both := at == 1 and at == 2;
    return at + 1;
};
";

fn run(script: Script) -> Transcript {
    let transcript = script.run(&script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]), Seed(0));
    transcript.crash_free();
    transcript
}

/// The byte of `inside` in the one place of `context` in `text`.
fn byte(text: &str, context: &str, inside: &str) -> usize {
    assert_eq!(text.matches(context).count(), 1, "`{context}` stands once");
    text.find(context).expect("it stands") + context.find(inside).expect("the context holds it")
}

#[test]
fn a_rename_edits_every_file_of_the_project_and_reads_the_open_ones_as_edited() {
    let edited = MAIN.replace("scope main;\n", "scope main;\n\n\n");
    let at = byte(&edited, "shapes.twice", "twice");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &edited);
    let renamed = script.rename(document_place(MAIN_URI, &edited, at), "doubled");
    let transcript = run(script);
    let changes = &transcript.result(renamed)["changes"];
    assert_eq!(changes.as_object().expect("edits by file").len(), 2, "{changes}");
    assert_eq!(edits_apply(&edited, &changes[MAIN_URI]), edited.replace("twice", "doubled"));
    assert_eq!(edits_apply(SHAPES, &changes[SHAPES_URI]), SHAPES.replace("twice", "doubled"));
}

#[test]
fn a_refused_rename_answers_with_the_reason_and_nowhere_with_nothing() {
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let taken = script.rename(document_place(MAIN_URI, MAIN, byte(MAIN, "area :=", "area")), "shapes");
    let nowhere = script.rename(document_place(MAIN_URI, MAIN, 0), "start");
    let transcript = run(script);
    let reason = "`shapes` is written at main.nl:3:7 already, and one of the two could come to mean the other";
    assert_eq!(transcript.response(taken), Err(reason));
    assert_eq!(transcript.result(nowhere), &Value::Null);
}

/// Main imports a file of a directory below it.
const ABOVE: &str = "scope main;

const .{ shapes } := scope \"geo\";

const area := fn(box: shapes.Box) -> u64 {
    return shapes.twice(box.height);
};
";
const GEO_SHAPES_URI: &str = "file:///project/geo/shapes.nl";

/// What the server answers a rename of `twice` where `geo/shapes.nl` declares it, that file alone open.
fn twice_rename_answer(platform: &Platform) -> Result<Value, String> {
    let mut script = Script::new();
    script.open(GEO_SHAPES_URI, 1, SHAPES);
    let renamed =
        script.rename(document_place(GEO_SHAPES_URI, SHAPES, byte(SHAPES, "twice := fn", "twice")), "doubled");
    let transcript = script.run(platform, Seed(0));
    transcript.crash_free();
    transcript.response(renamed).cloned().map_err(str::to_owned)
}

fn refusal_of(importer: &str) -> String {
    format!(
        "`{importer}` could use the name and is not read with this file: a `build.nl` beside it makes them one project"
    )
}

#[test]
fn a_rename_is_refused_while_a_file_above_that_is_not_read_imports_the_declaring_one() {
    let platform = script_platform_loose(&[("main.nl", ABOVE), ("geo/shapes.nl", SHAPES)]);
    let twice = byte(SHAPES, "twice := fn", "twice");
    let mut script = Script::new();
    script.open(GEO_SHAPES_URI, 1, SHAPES);
    let refused = script.rename(document_place(GEO_SHAPES_URI, SHAPES, twice), "doubled");
    let of_local =
        script.rename(document_place(GEO_SHAPES_URI, SHAPES, byte(SHAPES, "(value: u64", "value")), "number");
    script.open(MAIN_URI, 1, ABOVE);
    let still_refused = script.rename(document_place(GEO_SHAPES_URI, SHAPES, twice), "doubled");
    let renamed = script.rename(document_place(MAIN_URI, ABOVE, byte(ABOVE, "shapes.twice", "twice")), "doubled");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let reason = refusal_of("/project/main.nl");
    assert_eq!(transcript.response(refused), Err(reason.as_str()));
    assert_eq!(transcript.response(still_refused), Err(reason.as_str()), "an open file is a program of its own");
    let local = &transcript.result(of_local)["changes"][GEO_SHAPES_URI];
    assert_eq!(edits_apply(SHAPES, local), SHAPES.replace("value", "number"));
    let changes = &transcript.result(renamed)["changes"];
    assert_eq!(edits_apply(ABOVE, &changes[MAIN_URI]), ABOVE.replace("twice", "doubled"));
    assert_eq!(edits_apply(SHAPES, &changes[GEO_SHAPES_URI]), SHAPES.replace("twice", "doubled"));
}

fn refusal_in_project_of(importer: &str) -> String {
    format!("`{importer}` could use the name and is no file of the project `/project`")
}

fn file_write(platform: &Platform, path: &str, text: &str) {
    platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
}

/// The answer to a rename of `twice` where the document `uri` with `text` writes it in `context`, beside `opened`.
fn renamed_beside(
    platform: &Platform,
    opened: &[(&str, &str)],
    [uri, text, context]: [&str; 3],
) -> Result<Value, String> {
    let mut script = Script::new();
    for (uri, text) in opened {
        script.open(uri, 1, text);
    }
    script.open(uri, 1, text);
    let asked = script.rename(document_place(uri, text, byte(text, context, "twice")), "doubled");
    let transcript = script.run(platform, Seed(0));
    transcript.crash_free();
    transcript.response(asked).cloned().map_err(str::to_owned)
}

const MAIN_TWICE: [&str; 3] = [MAIN_URI, MAIN, "shapes.twice"];

/// No rename is done in part without a word: a file above the project is read for it, whether it is in no project or in
/// one around this, and stops it only where it holds the name.
#[test]
fn a_rename_in_a_project_is_refused_while_a_file_above_uses_the_name() {
    let using = MAIN.replace("\"shapes\"", "\"project/geo/shapes\"");
    let importing = using.replace("return shapes.twice(box.height)", "return box.height");
    let platform = || script_platform(&[("main.nl", ABOVE), ("geo/shapes.nl", SHAPES)]);

    let above = platform();
    file_write(&above, "/above.nl", &importing);
    let answer = twice_rename_answer(&above).expect("the file above does not hold the name");
    let changes = &answer["changes"];
    assert_eq!(changes.as_object().expect("edits by file").len(), 2, "{changes}");
    assert_eq!(edits_apply(ABOVE, &changes[MAIN_URI]), ABOVE.replace("twice", "doubled"));
    assert_eq!(edits_apply(SHAPES, &changes[GEO_SHAPES_URI]), SHAPES.replace("twice", "doubled"));
    file_write(&above, "/above.nl", &using);
    assert_eq!(twice_rename_answer(&above), Err(refusal_in_project_of("/above.nl")));

    let around = platform();
    file_write(&around, "/build.nl", "scope build;\n");
    file_write(&around, "/tools/deep.nl", &using);
    assert_eq!(twice_rename_answer(&around), Err(refusal_in_project_of("/tools/deep.nl")));
}

/// Where a link leads decides which files could use a name, not the path a file is written by.
#[test]
fn a_rename_through_a_symbolic_link_looks_where_the_file_stands() {
    let beside = "scope user;\n\nconst shapes := scope \"shapes\";\n\nconst half := shapes.twice;\n";
    let linked = |platform: Platform, target: &str, link: &str| {
        file_write(&platform, "/other/shapes.nl", SHAPES);
        file_write(&platform, "/other/user.nl", beside);
        platform.files.symlink(Path::new(target), Path::new(link)).expect("the link is made");
        platform
    };
    let loose = linked(script_platform_loose(&[("main.nl", MAIN)]), "/other/shapes.nl", "/project/shapes.nl");
    assert_eq!(renamed_beside(&loose, &[], MAIN_TWICE), Err(refusal_of("/other/user.nl")));

    let main = MAIN.replace("\"shapes\"", "\"src/shapes\"");
    let of_directory = linked(script_platform(&[("main.nl", &main)]), "/other", "/project/src");
    let outside = "`/other/shapes.nl` is outside the project `/project`, where other files could use the name";
    let asked = [MAIN_URI, main.as_str(), "shapes.twice"];
    assert_eq!(renamed_beside(&of_directory, &[], asked), Err(outside.to_owned()));
    file_write(&of_directory, "/other/build.nl", "scope build;\n");
    let of_other = "`/other/shapes.nl` is of the project `/other`, whose files could use the name too";
    assert_eq!(renamed_beside(&of_directory, &[], asked), Err(of_other.to_owned()));
}

#[test]
fn a_rename_is_refused_where_the_project_names_the_file_by_two_paths() {
    let tool = "scope tool;\n\nconst again := scope \"again\";\n\nconst half := again.twice;\n";
    let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES), ("tool.nl", tool)]);
    let link = platform.files.symlink(Path::new("/project/shapes.nl"), Path::new("/project/again.nl"));
    link.expect("the link is made");
    let reason =
        "`/project/again.nl` and `/project/shapes.nl` are one file, and no rename follows the uses of both paths";
    assert_eq!(renamed_beside(&platform, &[], MAIN_TWICE), Err(reason.to_owned()));
}

#[test]
fn an_importer_by_a_link_to_the_document_refuses_a_rename() {
    let main = MAIN.replace("\"shapes\"", "\"again\"");
    let platform = script_platform_loose(&[("main.nl", &main), ("shapes.nl", SHAPES)]);
    let link = platform.files.symlink(Path::new("/project/shapes.nl"), Path::new("/project/again.nl"));
    link.expect("the link is made");
    let asked = [SHAPES_URI, SHAPES, "twice := fn"];
    assert_eq!(renamed_beside(&platform, &[], asked), Err(refusal_of("/project/main.nl")));
}

/// `platform` with reads of the project's `path` that end as `failure` says.
fn failing(platform: Platform, path: &str, failure: ReadFailure) -> Platform {
    let failing = vec![(PathBuf::from(path), failure)];
    let files = Arc::new(FailingReads { inner: platform.files.clone(), failing });
    Platform { files, ..platform }
}

/// What references and a rename of `twice` answer in main.
fn uses_and_rename(platform: &Platform) -> [Result<Value, String>; 2] {
    let at = byte(MAIN, "shapes.twice", "twice");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let [_, _, _, references] = script.place(MAIN_URI, MAIN, at);
    let renamed = script.rename(document_place(MAIN_URI, MAIN, at), "doubled");
    let transcript = script.run(platform, Seed(0));
    transcript.crash_free();
    [references, renamed].map(|asked| transcript.response(asked).cloned().map_err(str::to_owned))
}

#[test]
fn a_file_of_the_project_that_cannot_be_read_refuses_references_and_a_rename() {
    let platform = script_platform(&[("main.nl", MAIN), ("sealed.nl", MAIN), ("shapes.nl", SHAPES)]);
    for answer in uses_and_rename(&failing(platform, "/project/sealed.nl", ReadFailure::Error)) {
        let reason = answer.expect_err("a use could stand in the file");
        assert!(reason.starts_with("`/project/sealed.nl` cannot be read: "), "{reason}");
    }
}

#[test]
fn a_pipe_in_a_project_or_in_a_directory_it_imports_is_no_file_of_it() {
    let importer = "scope importer;\n\nconst parts := scope \"parts\";\n";
    let files = [("main.nl", MAIN), ("shapes.nl", SHAPES), ("importer.nl", importer), ("parts/pipe.nl", "")];
    for answer in uses_and_rename(&failing(script_platform(&files), "/project/parts/pipe.nl", ReadFailure::Endless)) {
        assert!(answer.is_ok(), "{answer:?}");
    }
}

#[test]
fn a_directory_with_a_source_files_name_stops_no_rename() {
    let platform = script_platform_loose(&[("geo/shapes.nl", SHAPES), ("geo/other.nl/note.txt", "")]);
    let answer = twice_rename_answer(&platform);
    assert!(answer.is_ok(), "{answer:?}");
}

/// A file in `out/`, `vendor/` or a hidden directory is no file of the project, and its use is no reason to leave it
/// behind, whatever is open.
#[test]
fn a_rename_is_refused_while_a_file_outside_the_projects_walk_uses_the_name() {
    let platform = || script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
    let shapes = [SHAPES_URI, SHAPES, "twice := fn"];
    for path in ["/project/out/made.nl", "/project/vendor/thing/made.nl", "/project/tools/.cache/made.nl"] {
        let uri = format!("file://{path}");
        let opened = [(uri.as_str(), MAIN)];
        let refused = Err(refusal_in_project_of(path));
        let platform = platform();
        assert_eq!(renamed_beside(&platform, &opened, shapes), refused, "never saved");
        file_write(&platform, path, MAIN);
        assert_eq!(renamed_beside(&platform, &[], shapes), refused, "not open");
        assert_eq!(renamed_beside(&platform, &opened, shapes), refused, "open");
        assert_eq!(renamed_beside(&platform, &[], MAIN_TWICE), refused, "from its use");
    }
    let platform = platform();
    file_write(&platform, "/project/.git/made.nl", MAIN);
    let answer = renamed_beside(&platform, &[], shapes);
    assert!(answer.is_ok(), "git's files are no sources: {answer:?}");
}

/// The tokens of a file say what it imports, so one that does not parse is no reason to pass over its use.
#[test]
fn a_rename_is_refused_while_a_file_that_does_not_parse_uses_the_name() {
    for end in ["const broken := ;", "const broken := scope \"", "const broken := scope \"shapes"] {
        let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
        file_write(&platform, "/project/vendor/made.nl", end);
        let answer = renamed_beside(&platform, &[], MAIN_TWICE);
        assert!(answer.is_ok(), "it holds no use: {answer:?}");
        file_write(&platform, "/project/vendor/made.nl", &format!("{MAIN}{end}"));
        let refused = Err(refusal_in_project_of("/project/vendor/made.nl"));
        assert_eq!(renamed_beside(&platform, &[], MAIN_TWICE), refused, "{end}");
    }
}

/// The file that leads to the use holds no name, and the one that holds it is of a project that no walk from there
/// enters.
#[test]
fn a_rename_is_refused_while_a_file_reached_through_one_without_the_name_uses_it() {
    let via = "scope via;\n\nconst user := scope \"inner/user\";\n";
    let user = "scope user;\n\nconst shapes := scope \"geo/shapes\";\n\npub const half := shapes.twice;\n";
    let files = [("geo/shapes.nl", SHAPES), ("via.nl", via), ("inner/build.nl", ""), ("inner/user.nl", user)];
    let answer = twice_rename_answer(&script_platform_loose(&files));
    assert_eq!(answer, Err(refusal_of("/project/inner/user.nl")));
}

/// `std/core` and `std/meta` need no import, so nothing leads from them to the programs that use a name of theirs.
#[test]
fn a_rename_of_what_every_file_sees_without_an_import_is_refused() {
    let platform = script_platform(&[("shapes.nl", SHAPES)]);
    let text = |path: &str| String::from_utf8(platform.files.read(Path::new(path)).expect("it reads")).expect("UTF-8");
    let [core, meta] = ["/toolchain/std/core.nl", "/toolchain/std/meta.nl"].map(text);
    let asked = |uri: &str, text: &str, context: &str, name: &str| {
        let mut script = Script::new();
        script.open(uri, 1, text);
        let refused = script.rename(document_place(uri, text, byte(text, context, name)), "renamed");
        let transcript = script.run(&platform, Seed(0));
        transcript.crash_free();
        transcript.response(refused).cloned().map_err(str::to_owned)
    };
    let reason = |name: &str, scope: &str| {
        Err(format!("`{name}` is declared in {scope} without an import, and no rename looks into every program"))
    };
    let core_uri = "file:///toolchain/std/core.nl";
    let [every_file, every_template] = ["`std/core`, which every file sees", "`std/meta`, which every template sees"];
    assert_eq!(asked(core_uri, &core, "const c_char :=", "c_char"), reason("c_char", every_file));
    assert_eq!(
        asked(core_uri, &core, "start: *u8;\n    count: u64;\n};", "count"),
        reason("count", every_file),
        "a field of a type there"
    );
    let code = asked("file:///toolchain/std/meta.nl", &meta, "pub const Code: type", "Code");
    assert_eq!(code, reason("Code", every_template));

    let handing_private = format!(
        "{core}\nconst Hidden := struct {{\n    depth_of_it: u32;\n}};\n\npub const hid := fn() -> Hidden {{\n    \
         return Hidden.{{ depth_of_it = 1 }};\n}};\n"
    );
    file_write(&platform, "/toolchain/std/core.nl", &handing_private);
    assert_eq!(
        asked(core_uri, &handing_private, "depth_of_it: u32", "depth_of_it"),
        reason("depth_of_it", every_file),
        "a field of a type that is not public, which a public function hands out"
    );

    let handing_on = format!("{core}\npub const .{{ twice }} := scope \"std/shapes\";\n");
    file_write(&platform, "/toolchain/std/core.nl", &handing_on);
    file_write(&platform, "/toolchain/std/shapes.nl", SHAPES);
    let handed_on = "`/toolchain/std/shapes.nl`, which `std/core` can hand to every file";
    for [context, name] in [["twice := fn", "twice"], ["width: u32", "width"]] {
        let answer = asked("file:///toolchain/std/shapes.nl", SHAPES, context, name);
        assert_eq!(answer, reason(name, handed_on));
    }
}

/// The entry of a `build.nl` is its `main`, R-008, and any other function there is an ordinary one.
#[test]
fn a_rename_of_the_entry_of_a_build_file_is_refused() {
    let build = "scope build;\n\nconst main := fn() {\n};\n\nconst build := fn() {\n};\n";
    let platform = script_platform(&[]);
    file_write(&platform, "/project/build.nl", build);
    let uri = "file:///project/build.nl";
    let mut script = Script::new();
    script.open(uri, 1, build);
    let refused = script.rename(document_place(uri, build, byte(build, "main :=", "main")), "start");
    let renamed = script.rename(document_place(uri, build, byte(build, "build := fn", "build")), "other");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let reason = "a program starts with its root file's `main`, which is found by that name";
    assert_eq!(transcript.response(refused), Err(reason));
    assert!(transcript.response(renamed).is_ok());
}

/// Nothing but the form itself says why a program that holds it cannot be renamed in, so its place is named.
#[test]
fn a_form_of_a_later_phase_that_refuses_is_named_with_its_file_and_its_place() {
    let user = "scope user;\n\nconst shapes := scope \"shapes\";\n\n";
    let of_user = |rest: &str| script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES), ("user.nl", rest)]);
    let refused = |text: String, reason: &str| {
        for answer in uses_and_rename(&of_user(&text)) {
            assert_eq!(answer, Err(reason.to_owned()));
        }
    };
    refused(format!("{user}const text := f\"twice\";\n"), "not supported yet: P6, which user.nl:5:7 needs");
    let package = format!("{user}const package := scope \"github.com/a/b\";\n");
    refused(package, "not supported yet: P5, which user.nl:5:24 needs");

    let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES), ("geo/made.ni", "")]);
    for answer in uses_and_rename(&platform) {
        assert_eq!(answer, Err("not supported yet: P5, which `geo/made.ni` needs".to_owned()));
    }
}

/// A client that knows versions gets the one each open document had, and refuses the edit of an older text itself.
#[test]
fn a_client_that_takes_versioned_edits_gets_the_version_of_each_open_document() {
    let mut script =
        Script::with_capabilities(json!({ "workspace": { "workspaceEdit": { "documentChanges": true } } }));
    script.open(MAIN_URI, 7, MAIN);
    let renamed = script.rename(document_place(MAIN_URI, MAIN, byte(MAIN, "shapes.twice", "twice")), "doubled");
    let transcript = run(script);
    let answer = transcript.result(renamed);
    assert_eq!(answer.get("changes"), None);
    let changes = answer["documentChanges"].as_array().expect("a list of documents");
    let documents: Vec<&Value> = changes.iter().map(|change| &change["textDocument"]).collect();
    let [main, shapes] = [json!({ "uri": MAIN_URI, "version": 7 }), json!({ "uri": SHAPES_URI, "version": null })];
    assert_eq!(documents, [&main, &shapes]);
    assert_eq!(edits_apply(MAIN, &changes[0]["edits"]), MAIN.replace("twice", "doubled"));
    assert_eq!(edits_apply(SHAPES, &changes[1]["edits"]), SHAPES.replace("twice", "doubled"));
}

/// Files that count the calls that reach the disk.
struct CountedFiles {
    files: Arc<dyn FileSystem>,
    calls: AtomicU64,
}

impl CountedFiles {
    fn counted(&self) -> &dyn FileSystem {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.files.as_ref()
    }
}

impl FileSystem for CountedFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.counted().read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.counted().write(path, bytes)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        self.counted().read_dir(path)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        self.counted().entries(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.counted().entry_kind(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.counted().exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.counted().remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.counted().rename(from, to)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.counted().canonicalize(path)
    }

    fn is_symlink(&self, path: &Path) -> bool {
        self.counted().is_symlink(path)
    }

    fn is_special(&self, path: &Path) -> bool {
        self.counted().is_special(path)
    }
}

/// How often references, or a rename, ask the disk in a project where `count` files use the name and as many in
/// `vendor/` import it and do not.
fn disk_calls(count: usize, is_rename: bool) -> u64 {
    let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
    for file in 0..count {
        let name = format!("user_{file}");
        file_write(&platform, &format!("/project/{name}.nl"), &MAIN.replace("scope main;", &format!("scope {name};")));
        let made = format!("scope made_{file};\n\nconst shapes := scope \"shapes\";\n");
        file_write(&platform, &format!("/project/vendor/made/made_{file}.nl"), &made);
    }
    let files = Arc::new(CountedFiles { files: platform.files.clone(), calls: AtomicU64::new(0) });
    let at = byte(MAIN, "shapes.twice", "twice");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let asked = if is_rename {
        script.rename(document_place(MAIN_URI, MAIN, at), "doubled")
    } else {
        script.place(MAIN_URI, MAIN, at)[3]
    };
    let transcript = script.run(&Platform { files: files.clone(), ..platform }, Seed(0));
    transcript.crash_free();
    assert!(transcript.response(asked).is_ok(), "{:?}", transcript.response(asked));
    files.calls.load(Ordering::Relaxed)
}

/// Each further file of the project costs its load, and one of `vendor/` its kind and its read. A rename asks for each
/// file it knows once whether it is a link, and for each directory once where its links lead.
#[test]
fn a_rename_asks_the_disk_a_small_constant_number_of_times_for_each_file() {
    let per_file = |is_rename: bool| {
        let [few, more, most] = [40, 80, 160].map(|count| disk_calls(count, is_rename));
        assert_eq!((more - few) * 2, most - more, "each file costs the same");
        (more - few) as f64 / 40.0
    };
    let (references, rename) = (per_file(false), per_file(true));
    assert_eq!((references, rename), (2.0, 5.0));
}

#[test]
fn a_rename_in_the_toolchain_is_refused_while_another_folder_of_it_uses_the_name() {
    let user = "scope user;\n\nconst shapes := scope \"std/shapes\";\n\nconst half := shapes.twice;\n";
    let platform = script_platform(&[]);
    file_write(&platform, "/toolchain/std/shapes.nl", SHAPES);
    let asked = ["file:///toolchain/std/shapes.nl", SHAPES, "twice := fn"];
    let answer = renamed_beside(&platform, &[], asked);
    assert!(answer.is_ok(), "{answer:?}");
    file_write(&platform, "/toolchain/engine/user.nl", user);
    let reason = "`/toolchain/engine/user.nl` could use the name and is no file of the project `/toolchain/std`";
    assert_eq!(renamed_beside(&platform, &[], asked), Err(reason.to_owned()));
}

#[test]
fn a_rename_that_would_edit_a_file_of_another_project_is_refused() {
    let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
    let main = MAIN.replace("\"shapes\"", "\"project/shapes\"");
    platform.files.write(Path::new("/main.nl"), main.as_bytes()).expect("the simulated file system writes");
    let mut script = Script::new();
    script.open("file:///main.nl", 1, &main);
    let refused =
        script.rename(document_place("file:///main.nl", &main, byte(&main, "shapes.twice", "twice")), "doubled");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let reason = "`/project/shapes.nl` is of the project `/project`, whose files could use the name too";
    assert_eq!(transcript.response(refused), Err(reason));
}

#[test]
fn a_place_without_a_name_and_the_same_name_are_answered_before_what_imports_the_document() {
    let platform = script_platform_loose(&[("main.nl", ABOVE), ("geo/shapes.nl", SHAPES)]);
    let mut script = Script::new();
    script.open(GEO_SHAPES_URI, 1, SHAPES);
    let nowhere =
        script.rename(document_place(GEO_SHAPES_URI, SHAPES, byte(SHAPES, "return value", "return")), "doubled");
    let same = script.rename(document_place(GEO_SHAPES_URI, SHAPES, byte(SHAPES, "twice := fn", "twice")), "twice");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    assert_eq!(transcript.result(nowhere), &Value::Null);
    assert_eq!(transcript.result(same), &json!({ "changes": {} }));
}

#[test]
fn a_rename_from_an_importer_is_refused_while_a_file_beside_the_declaring_one_imports_it_too() {
    let beside = "scope main;\n\nconst shapes := scope \"shapes\";\n\nconst half := shapes.twice;\n";
    let files = [("main.nl", MAIN), ("geo/beside.nl", beside), ("geo/shapes.nl", SHAPES)];
    let platform = script_platform_loose(&files);
    let main = MAIN.replace("\"shapes\"", "\"geo/shapes\"");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &main);
    let refused = script.rename(document_place(MAIN_URI, &main, byte(&main, "shapes.twice", "twice")), "doubled");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    assert_eq!(transcript.response(refused), Err(refusal_of("/project/geo/beside.nl").as_str()));
}

#[test]
fn an_importer_not_saved_yet_refuses_a_rename_as_one_on_disk_does() {
    let platform = script_platform_loose(&[("shapes.nl", SHAPES)]);
    let mut script = Script::new();
    script.open(SHAPES_URI, 1, SHAPES);
    script.open(MAIN_URI, 1, MAIN);
    let refused = script.rename(document_place(SHAPES_URI, SHAPES, byte(SHAPES, "twice := fn", "twice")), "doubled");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    assert_eq!(transcript.response(refused), Err(refusal_of("/project/main.nl").as_str()));
}

#[test]
fn an_importer_through_a_file_that_is_read_is_named_and_not_that_file() {
    let tool =
        "scope tool;\n\nconst package := scope \"github.com/a/b\";\nconst main := scope \"main\";\nconst twice := 2;\n";
    let platform = script_platform_loose(&[("tool.nl", tool), ("main.nl", MAIN), ("shapes.nl", SHAPES)]);
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let refused = script.rename(document_place(MAIN_URI, MAIN, byte(MAIN, "shapes.twice", "twice")), "doubled");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    assert_eq!(transcript.response(refused), Err(refusal_of("/project/tool.nl").as_str()));
}

#[test]
fn a_file_above_that_does_not_import_the_document_stops_no_rename() {
    let other = "scope other;\n\nconst package := scope \"github.com/a/b\";\n";
    let platform = script_platform_loose(&[("other.nl", other), ("geo/shapes.nl", SHAPES)]);
    let answer = twice_rename_answer(&platform).expect("nothing imports the document");
    assert_eq!(edits_apply(SHAPES, &answer["changes"][GEO_SHAPES_URI]), SHAPES.replace("twice", "doubled"));
}

#[test]
fn a_directory_above_that_does_not_list_refuses_a_rename_and_is_named() {
    let platform = script_platform_loose(&[("geo/shapes.nl", SHAPES)]);
    let failing = vec![(PathBuf::from("/project"), ReadFailure::Error)];
    let files = Arc::new(FailingReads { inner: platform.files.clone(), failing });
    let reason = twice_rename_answer(&Platform { files, ..platform }).expect_err("a file there could import it");
    assert!(reason.starts_with("`/project` cannot be read, and it could lead to a use of the name: "), "{reason}");
}

#[test]
fn the_files_above_the_home_directory_stop_no_rename() {
    let platform = script_platform_loose(&[("main.nl", ABOVE), ("geo/shapes.nl", SHAPES)]);
    let of_home = |home: &str| {
        let environment = SimulatedEnvironment::new(Vec::new(), vec![("HOME".to_owned(), home.to_owned())], 1);
        twice_rename_answer(&Platform { environment: Arc::new(environment), ..platform.clone() })
    };
    assert!(of_home("/project/geo").is_ok(), "main stands above the home directory");
    assert_eq!(of_home("/project"), Err(refusal_of("/project/main.nl")));
}

#[test]
fn a_pipe_with_a_source_files_name_is_not_read_for_a_rename() {
    let platform = script_platform_loose(&[("geo/pipe.nl", ""), ("geo/shapes.nl", SHAPES)]);
    let failing = vec![(PathBuf::from("/project/geo/pipe.nl"), ReadFailure::Endless)];
    let files = Arc::new(FailingReads { inner: platform.files.clone(), failing });
    let answer = twice_rename_answer(&Platform { files, ..platform });
    assert!(answer.is_ok(), "{answer:?}");
    assert!(RealFileSystem::new().is_special(Path::new("/dev/null")), "a device reads as no file either");
    assert!(!RealFileSystem::new().is_special(Path::new("/dev")));
}

#[test]
fn a_client_that_prepares_a_rename_is_told_the_name_it_would_change() {
    let capabilities = json!({ "textDocument": { "rename": { "prepareSupport": true } } });
    let mut script = Script::with_capabilities(capabilities);
    script.open(MAIN_URI, 1, MAIN);
    let mut prepare = |at: usize| {
        let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(MAIN, at) });
        script.request("textDocument/prepareRename", place)
    };
    let twice = byte(MAIN, "shapes.twice", "twice");
    let [renamed, nowhere, scope] = [twice + 2, 0, byte(MAIN, "\"shapes\"", "shapes")].map(&mut prepare);
    let transcript = run(script);
    let range = json!({ "start": position(MAIN, twice), "end": position(MAIN, twice + "twice".len()) });
    assert_eq!(transcript.result(renamed), &range);
    assert_eq!(transcript.result(nowhere), &Value::Null);
    assert_eq!(transcript.result(scope), &Value::Null, "a scope's name is its file's");
    let provider = &transcript.result(INITIALIZE_ID)["capabilities"]["renameProvider"];
    assert_eq!(provider["prepareProvider"], true);
}

/// Each token of an answer as the byte it starts at in `text` and the text it marks.
fn tokens<'text>(text: &'text str, answer: &Value) -> Vec<(usize, &'text str)> {
    let numbers = answer["data"].as_array().expect("tokens carry data");
    let numbers: Vec<usize> = numbers.iter().map(|number| number.as_u64().expect("a number") as usize).collect();
    let mut line = 0;
    let mut character = 0;
    let mut found = Vec::new();
    for token in numbers.chunks(5) {
        line += token[0];
        character = if token[0] == 0 { character + token[1] } else { token[1] };
        assert_eq!(token[3..], [0, 0], "an operator without modifiers");
        let line_start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        let start = line_start + character;
        found.push((start, &text[start..start + token[2]]));
    }
    found
}

#[test]
fn a_semantic_token_marks_an_operator_whose_declaration_has_a_body() {
    let mut script = Script::new();
    script.open(MAIN_URI, 1, OPERATORS);
    let whole = script.semantic_tokens(MAIN_URI);
    let second = byte(OPERATORS, "let full", "let");
    let range = json!({ "start": position(OPERATORS, second), "end": position(OPERATORS, OPERATORS.len()) });
    let part = script
        .request("textDocument/semanticTokens/range", json!({ "textDocument": { "uri": MAIN_URI }, "range": range }));
    let transcript = run(script);
    let whole = tokens(OPERATORS, transcript.result(whole));
    let part = tokens(OPERATORS, transcript.result(part));
    let expected = [(byte(OPERATORS, ".. 7", ".."), ".."), (byte(OPERATORS, "..= 9", "..="), "..=")];
    assert_eq!(whole, expected);
    assert_eq!(part, expected[1..]);
}
