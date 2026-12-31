//! Rename and semantic tokens through the scripted client, R-005: the edits by file, a refusal with its reason, what
//! a client that asks first is told, and the tokens of the operators a declaration with a body defines.

use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use frontend::project::Projects;
use fuzz::session::{Script, Transcript, document_place, edits_apply, position};
use harness::sim::{
    DirectoryEntry, EntryKind, FileSystem, Platform, Random, RealFileSystem, Seed, SeededTest, SimulatedEnvironment,
    seeded_run_parallel,
};
use serde_json::{Value, json};

use crate::{INITIALIZE_ID, cli_events, script_platform, script_platform_loose};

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
/// `..` and `..=` have a body in `language/core`, while `+` of an integer is the machine's and `and` a word.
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
fn r122_a_rename_finds_both_spellings_of_a_padded_name() {
    let source = MAIN.replace("fn(box: ", "fn(b\\   ox: ");
    let shapes = SHAPES.replace("const twice", "const twi\\ ce");
    for (context, inside) in [("b\\   ox:", "ox"), ("box.height", "box")] {
        let mut script = Script::new();
        script.open(MAIN_URI, 1, &source);
        let renamed = script.rename(document_place(MAIN_URI, &source, byte(&source, context, inside)), "area_of");
        let transcript = run(script);
        let changes = &transcript.result(renamed)["changes"];
        let expected = source.replace("b\\   ox", "area_of").replace("box.height", "area_of.height");
        assert_eq!(edits_apply(&source, &changes[MAIN_URI]), expected, "from `{context}`");
    }
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let renamed = script.rename(document_place(MAIN_URI, MAIN, byte(MAIN, "shapes.twice", "twice")), "doubled");
    let transcript = script.run(&script_platform(&[("main.nl", MAIN), ("shapes.nl", &shapes)]), Seed(0));
    let changes = &transcript.result(renamed)["changes"];
    assert_eq!(edits_apply(&shapes, &changes[SHAPES_URI]), SHAPES.replace("twice", "doubled"));
}

/// Every answer about a name is the same wherever in it the cursor stands, its padding included.
#[test]
fn r122_every_byte_of_a_padded_name_is_the_name() {
    let padded = r"si\   z\ ed";
    let call = format!("shapes.twice({padded})");
    let source = MAIN.replace("shapes.twice(box.height)", &format!("{{ let sized: u64 = 1; {call} }}"));
    let name = byte(&source, &call, padded);
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &source);
    let asked: Vec<[i32; 5]> = (name..name + padded.len())
        .map(|at| {
            let place = document_place(MAIN_URI, &source, at);
            let prepared = script.request("textDocument/prepareRename", place);
            let [hover, _, definition, references] = script.place(MAIN_URI, &source, at);
            [prepared, hover, definition, references, script.signature_help(MAIN_URI, &source, at)]
        })
        .collect();
    let transcript = run(script);
    let answers = asked.iter().map(|asked| asked.map(|id| transcript.result(id)));
    let answers: Vec<[&Value; 5]> = answers.collect();
    let range = json!({ "start": position(&source, name), "end": position(&source, name + padded.len()) });
    assert_eq!(answers[0][0], &range);
    assert!(answers[0].iter().all(|answer| !answer.is_null()), "{answers:?}");
    for (at, answer) in answers.iter().enumerate() {
        assert_eq!(answer, &answers[0], "byte {at} of `{padded}`");
    }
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

const RING: &str = "scope ring(slots: u64 = 8) requires slots > 0;\n\npub const total: u64 = slots * 2;\n";
const RING_URI: &str = "file:///project/ring.nl";
const RING_IMPORTS: &str = "scope main;

const slots: u64 = 4;
const small := scope \"ring\"(.{ slots });
const large := scope \"ring\"(.{ slots = 1024 });

const area := fn() -> u64 {
    return small.total + large.total;
};
";

#[test]
fn a_scope_line_s_parameter_is_renamed_from_its_file_alone_in_every_import() {
    let platform = script_platform(&[("main.nl", RING_IMPORTS), ("ring.nl", RING)]);
    let place = document_place(RING_URI, RING, byte(RING, "(slots: u64", "slots"));
    let mut script = Script::new();
    script.open(RING_URI, 1, RING);
    let renamed = script.rename(place, "places");
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let changes = &transcript.result(renamed)["changes"];
    assert_eq!(edits_apply(RING, &changes[RING_URI]), RING.replace("slots", "places"));
    let expected = RING_IMPORTS.replace("{ slots }", "{ places = slots }").replace("{ slots = 1024", "{ places = 1024");
    assert_eq!(edits_apply(RING_IMPORTS, &changes[MAIN_URI]), expected);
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

/// Why a rename that edits the file `target`, or one below it, is refused once a link leads there.
fn refusal_by_link(link: &str, target: &str) -> String {
    format!(
        "`{link}` is a symbolic link to `{target}`, and a use of the name that goes through it could be left behind"
    )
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
    let refused = Err(refusal_by_link("/project/shapes.nl", "/other/shapes.nl"));
    assert_eq!(renamed_beside(&loose, &[], MAIN_TWICE), refused);

    let main = MAIN.replace("\"shapes\"", "\"src/shapes\"");
    let of_directory = linked(script_platform(&[("main.nl", &main)]), "/other", "/project/src");
    let refused = Err(refusal_by_link("/project/src", "/other"));
    let asked = [MAIN_URI, main.as_str(), "shapes.twice"];
    assert_eq!(renamed_beside(&of_directory, &[], asked), refused);
    file_write(&of_directory, "/other/build.nl", "scope build;\n");
    assert_eq!(renamed_beside(&of_directory, &[], asked), refused);
    let through = ["file:///project/src/shapes.nl", SHAPES, "twice := fn"];
    assert_eq!(renamed_beside(&of_directory, &[], through), refused, "the path the client sent tells of the link");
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
    let refused = Err(refusal_by_link("/project/again.nl", "/project/shapes.nl"));
    assert_eq!(renamed_beside(&platform, &[], asked), refused);
}

/// `platform`, on which `path` cannot be read.
fn failing(platform: Platform, path: &str) -> Platform {
    platform.faults.paths_fail(vec![PathBuf::from(path)]);
    platform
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
    for answer in uses_and_rename(&failing(platform, "/project/sealed.nl")) {
        let reason = answer.expect_err("a use could stand in the file");
        assert!(reason.starts_with("`/project/sealed.nl` cannot be read: "), "{reason}");
    }
}

#[test]
fn a_pipe_in_a_project_or_in_a_directory_it_imports_is_no_file_of_it() {
    let importer = "scope importer;\n\nconst parts := scope \"parts\";\n";
    let files = [("main.nl", MAIN), ("shapes.nl", SHAPES), ("importer.nl", importer), ("parts/pipe.nl", "")];
    for answer in uses_and_rename(&with_pipe(script_platform(&files), "/project/parts/pipe.nl")) {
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

/// `language/core` and `std/meta` need no import, so nothing leads from them to the programs that use a name of theirs.
#[test]
fn a_rename_of_what_every_file_sees_without_an_import_is_refused() {
    let platform = script_platform(&[("shapes.nl", SHAPES)]);
    let text = |path: &str| String::from_utf8(platform.files.read(Path::new(path)).expect("it reads")).expect("UTF-8");
    let [core, meta] = ["/toolchain/language/core.nl", "/toolchain/std/meta.nl"].map(text);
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
    let core_uri = "file:///toolchain/language/core.nl";
    let [every_file, every_template] =
        ["`language/core`, which every file sees", "`std/meta`, which every template sees"];
    assert_eq!(asked(core_uri, &core, "const c_char :=", "c_char"), reason("c_char", every_file));
    assert_eq!(
        asked(core_uri, &core, "start: *u8;\n    count: meta.Count;\n};", "count"),
        reason("count", every_file),
        "a field of a type there"
    );
    let code = asked("file:///toolchain/std/meta.nl", &meta, "pub const Code: type", "Code");
    assert_eq!(code, reason("Code", every_template));

    let handing_private = format!(
        "{core}\nconst Hidden := struct {{\n    depth_of_it: u32;\n}};\n\npub const hid := fn() -> Hidden {{\n    \
         return Hidden.{{ depth_of_it = 1 }};\n}};\n"
    );
    file_write(&platform, "/toolchain/language/core.nl", &handing_private);
    assert_eq!(
        asked(core_uri, &handing_private, "depth_of_it: u32", "depth_of_it"),
        reason("depth_of_it", every_file),
        "a field of a type that is not public, which a public function hands out"
    );

    let handing_on = format!("{core}\npub const .{{ twice }} := scope \"std/shapes\";\n");
    file_write(&platform, "/toolchain/language/core.nl", &handing_on);
    file_write(&platform, "/toolchain/std/shapes.nl", SHAPES);
    let handed_on = "`/toolchain/std/shapes.nl`, which `language/core` can hand to every file";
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
    refused(format!("{user}const text := f\"twice\";\n"), "not supported yet: P5, which user.nl:5:7 needs");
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

/// Files that count the calls that reach the disk, the one at `pipe` a pipe without a writer, whose read never ends.
struct CountedFiles {
    files: Arc<dyn FileSystem>,
    calls: AtomicU64,
    pipe: Option<PathBuf>,
}

/// `platform` with a pipe in place of the file at `path`.
fn with_pipe(platform: Platform, path: &str) -> Platform {
    let pipe = Some(PathBuf::from(path));
    let files = Arc::new(CountedFiles { files: platform.files.clone(), calls: AtomicU64::new(0), pipe });
    Platform { files, ..platform }
}

impl CountedFiles {
    fn counted(&self) -> &dyn FileSystem {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.files.as_ref()
    }

    fn is_pipe(&self, path: &Path) -> bool {
        self.pipe.as_deref() == Some(path)
    }
}

impl FileSystem for CountedFiles {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        assert!(!self.is_pipe(path), "{}: a read of a pipe never ends", path.display());
        self.counted().read_into(path, bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.counted().write(path, bytes)
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let mut entries = self.counted().entries(path)?;
        entries.iter_mut().filter(|entry| self.is_pipe(&entry.path)).for_each(|pipe| pipe.kind = EntryKind::Special);
        Ok(entries)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        let kind = self.counted().entry_kind(path);
        if self.is_pipe(path) { Some(EntryKind::Special) } else { kind }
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
}

/// The calls that a session of `script` makes, whose request `asked` is answered with a result.
fn calls_counted(platform: Platform, script: Script, asked: i32) -> u64 {
    let files = Arc::new(CountedFiles { files: platform.files.clone(), calls: AtomicU64::new(0), pipe: None });
    let transcript = script.run(&Platform { files: files.clone(), ..platform }, Seed(0));
    transcript.crash_free();
    assert!(transcript.response(asked).is_ok(), "{:?}", transcript.response(asked));
    files.calls.load(Ordering::Relaxed)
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
    let at = byte(MAIN, "shapes.twice", "twice");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let asked = if is_rename {
        script.rename(document_place(MAIN_URI, MAIN, at), "doubled")
    } else {
        script.place(MAIN_URI, MAIN, at)[3]
    };
    calls_counted(platform, script, asked)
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

/// Each directory around the declaring file is asked for once, however many lie below it.
#[test]
fn a_rename_asks_the_disk_as_often_for_each_directory_around_at_any_depth() {
    let calls = |depth: usize| {
        let path = format!("/project/{}shapes.nl", "a/".repeat(depth));
        let platform = script_platform_loose(&[]);
        file_write(&platform, &path, SHAPES);
        let uri = format!("file://{path}");
        let mut script = Script::new();
        script.open(&uri, 1, SHAPES);
        let asked = script.rename(document_place(&uri, SHAPES, byte(SHAPES, "twice := fn", "twice")), "doubled");
        calls_counted(platform, script, asked)
    };
    let [few, more, most] = [50, 100, 200].map(calls);
    assert_eq!((more - few) * 2, most - more, "{few}, {more} and {most} calls");
}

/// `platform` with each link made.
fn linking(platform: Platform, links: &[(&str, &str)]) -> Platform {
    for (link, target) in links {
        platform.files.symlink(Path::new(target), Path::new(link)).expect("the link is made");
    }
    platform
}

/// The imports of a linked file resolve where the link stands, so its use breaks with those of the project.
#[test]
fn a_rename_is_refused_while_a_link_in_the_project_leads_to_a_file_that_uses_the_name() {
    let platform = || {
        let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
        file_write(&platform, "/elsewhere/user.nl", MAIN);
        platform
    };
    let refused = |path: &str| {
        Err(format!(
            "`{path}`, which leads to `/elsewhere/user.nl`, could use the name and is no file of the project `/project`"
        ))
    };
    for path in ["/project/linked.nl", "/project/vendor/thing/linked.nl", "/project/.cache/linked.nl"] {
        let linked = linking(platform(), &[(path, "/elsewhere/user.nl")]);
        assert_eq!(renamed_beside(&linked, &[], MAIN_TWICE), refused(path));
        let uri = format!("file://{path}");
        assert_eq!(renamed_beside(&linked, &[(&uri, MAIN)], MAIN_TWICE), refused(path), "open");
    }
    let around = linking(platform(), &[("/linked.nl", "/elsewhere/user.nl")]);
    file_write(&around, "/build.nl", "scope build;\n");
    file_write(&around, "/elsewhere/user.nl", &MAIN.replace("\"shapes\"", "\"project/shapes\""));
    assert_eq!(renamed_beside(&around, &[], MAIN_TWICE), Err(refusal_in_project_of("/elsewhere/user.nl")));

    let edited = linking(platform(), &[("/project/again.nl", "/project/main.nl")]);
    let refused = Err(refusal_by_link("/project/again.nl", "/project/main.nl"));
    assert_eq!(renamed_beside(&edited, &[], MAIN_TWICE), refused);
}

/// A linked file has its imports where it stands too, and the files beside it theirs, whether or not it uses the name.
#[test]
fn a_rename_is_refused_while_a_linked_file_stands_beside_a_link_back_to_the_project() {
    let user = MAIN.replace("\"shapes\"", "\"back/shapes\"");
    for linked in ["user.nl", "bare.nl"] {
        let platform = script_platform(&[("shapes.nl", SHAPES)]);
        let files = [("build.nl", "scope build;\n"), ("user.nl", user.as_str()), ("bare.nl", "scope bare;\n")];
        files.iter().for_each(|(name, text)| file_write(&platform, &format!("/elsewhere/{name}"), text));
        let target = format!("/elsewhere/{linked}");
        let platform = linking(platform, &[("/project/linked.nl", &target), ("/elsewhere/back", "/project")]);
        let refused = Err(refusal_by_link("/elsewhere/back", "/project"));
        assert_eq!(renamed_beside(&platform, &[], [SHAPES_URI, SHAPES, "twice := fn"]), refused, "{linked}");
    }
}

/// The imports of a file in a linked directory resolve from where that stands, so only a link back leads from there to
/// the project. The walk through links in a circle ends.
#[test]
fn a_rename_is_refused_while_a_linked_directory_leads_back_to_the_project() {
    let user = MAIN.replace("\"shapes\"", "\"back/shapes\"");
    let platform = || {
        let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
        file_write(&platform, "/elsewhere/deep/user.nl", &user);
        linking(platform, &[("/project/vendor/there", "/elsewhere"), ("/elsewhere/deep/round", "/elsewhere")])
    };
    let answer = renamed_beside(&platform(), &[], MAIN_TWICE);
    assert!(answer.is_ok(), "nothing leads back: {answer:?}");
    let back = linking(platform(), &[("/elsewhere/deep/back", "/project")]);
    let refused = Err(refusal_by_link("/elsewhere/deep/back", "/project"));
    assert_eq!(renamed_beside(&back, &[], MAIN_TWICE), refused);
}

/// Layouts in which a rename once left a file behind: a link in a nested project to a file it edits or to the declaring
/// one, a link to a directory above the project, and the declaring file opened through a link into another project.
#[test]
fn a_rename_is_refused_while_a_link_leads_to_a_file_it_edits_or_to_a_directory_that_holds_one() {
    let nested = |link: &str| {
        let files = [("main.nl", MAIN), ("shapes.nl", SHAPES), ("tools/build.nl", ""), ("tools/own.nl", SHAPES)];
        linking(script_platform(&files), &[(&format!("/project/tools/{link}"), &format!("/project/{link}"))])
    };
    for link in ["main.nl", "shapes.nl"] {
        let refused = Err(refusal_by_link(&format!("/project/tools/{link}"), &format!("/project/{link}")));
        assert_eq!(renamed_beside(&nested(link), &[], MAIN_TWICE), refused);
    }

    let above = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
    file_write(&above, "/beside/build.nl", "scope build;\n");
    file_write(&above, "/beside/user.nl", &MAIN.replace("\"shapes\"", "\"back/shapes\""));
    let above = linking(above, &[("/project/root", "/"), ("/beside/back", "/project")]);
    assert_eq!(renamed_beside(&above, &[], MAIN_TWICE), Err(refusal_by_link("/project/root", "/")));

    let using = MAIN.replace("\"shapes\"", "\"ext/shapes\"");
    let through = script_platform(&[("main.nl", &using)]);
    for file in [("/elsewhere/build.nl", "scope build;\n"), ("/elsewhere/shapes.nl", SHAPES)] {
        file_write(&through, file.0, file.1);
    }
    let through = linking(through, &[("/project/ext", "/elsewhere")]);
    let asked = ["file:///project/ext/shapes.nl", SHAPES, "twice := fn"];
    let refused = Err(refusal_by_link("/project/ext", "/elsewhere"));
    assert_eq!(renamed_beside(&through, &[], asked), refused);
    assert_eq!(renamed_beside(&through, &[(MAIN_URI, &using)], asked), refused, "its user open");
}

/// A link out of the project may lead to what no one but another user can list. What is in no project imports nothing
/// of this one but through a link.
#[test]
fn a_linked_directory_that_does_not_list_refuses_a_rename_only_in_a_project() {
    let platform = || {
        let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES)]);
        file_write(&platform, "/elsewhere/sealed/made", "");
        linking(platform, &[("/project/there", "/elsewhere")])
    };
    let sealed = |platform| failing(platform, "/elsewhere/sealed");
    let answer = renamed_beside(&sealed(platform()), &[], MAIN_TWICE);
    assert!(answer.is_ok(), "{answer:?}");
    let of_project = platform();
    file_write(&of_project, "/elsewhere/build.nl", "scope build;\n");
    let reason = renamed_beside(&sealed(of_project), &[], MAIN_TWICE).expect_err("a file there could import it");
    let named =
        "`/elsewhere/sealed`, which the link `/project/there` leads to, cannot be read, and it could lead to a use";
    assert!(reason.starts_with(named), "{reason}");
}

/// The loader decodes the path of an import, whatever stands between `scope` and it.
#[test]
fn a_rename_is_refused_while_a_file_outside_the_walk_imports_by_a_path_with_an_escape() {
    for path in ["\"sh\\u{61}pes\"", "\n    // \"other\"\n    \"\\u{73}hapes\""] {
        let user = MAIN.replace("\"shapes\"", path);
        let platform = script_platform(&[("main.nl", MAIN), ("shapes.nl", SHAPES), ("out/user.nl", &user)]);
        let refused = Err(refusal_in_project_of("/project/out/user.nl"));
        assert_eq!(renamed_beside(&platform, &[], MAIN_TWICE), refused, "{path}");
        let loose = script_platform_loose(&[("user.nl", &user), ("shapes.nl", SHAPES)]);
        let asked = [SHAPES_URI, SHAPES, "twice := fn"];
        assert_eq!(renamed_beside(&loose, &[], asked), Err(refusal_of("/project/user.nl")), "{path}");
    }
}

/// `HOME` and the project may each be written by another path than the one they stand at.
#[test]
fn a_rename_ends_at_the_home_directory_by_whatever_path_it_is_written() {
    let sealed = |home: &str| {
        let platform = linking(script_platform_loose(&[]), &[("/linked", "/users/one")]);
        file_write(&platform, "/users/one/project/build.nl", "scope build;\n");
        file_write(&platform, "/users/one/project/shapes.nl", SHAPES);
        let environment = SimulatedEnvironment::new(Vec::new(), vec![("HOME".to_owned(), home.to_owned())], 1);
        failing(Platform { environment: Arc::new(environment), ..platform }, "/users")
    };
    for home in ["/linked", "/users/one"] {
        for project in ["/linked/project", "/users/one/project"] {
            let uri = format!("file://{project}/shapes.nl");
            let answer = renamed_beside(&sealed(home), &[], [&uri, SHAPES, "twice := fn"]);
            assert!(answer.is_ok(), "{home}, {project}: {answer:?}");
        }
    }
}

/// A name as long as `twice`, so that a rename to it moves no diagnostic.
const RENAMED: &str = "third";
const WORLD_DIRECTORIES: [&str; 8] = [
    "/home/project",
    "/home/project/geo",
    "/home/project/out",
    "/home/project/vendor/pack",
    "/home/project/.cache",
    "/home/project/tools",
    "/home/other",
    "/home/other/deep",
];
const WORLD_FILES_MAX: u64 = 3;
const WORLD_LINKS_MAX: u64 = 4;
/// At least one rename of so many is to be done, or the property says little.
const WORLD_DONE_SHARE: u64 = 10;

fn draw<'items, Item>(random: &mut Random, items: &'items [Item]) -> &'items Item {
    &items[random.below(items.len() as u64) as usize]
}

/// The files a program of `/home` reads: the path of each and of each link to one, and a path below no linked
/// directory alone, since one that is has another path there.
fn world_paths(files: &dyn FileSystem) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut waiting = vec![PathBuf::from("/home")];
    while let Some(directory) = waiting.pop() {
        for DirectoryEntry { path, kind } in files.entries(&directory).expect("the directory lists") {
            if kind == EntryKind::Directory {
                waiting.push(path);
            } else if files.read(&path).is_ok() {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The paths by which an import from `root` names a file, through links too, three directories deep.
fn world_imports(files: &dyn FileSystem, root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut waiting = vec![root.to_path_buf()];
    while let Some(directory) = waiting.pop() {
        for path in files.read_dir(&directory).unwrap_or_default() {
            let below = path.strip_prefix(root).expect("the entry is below the root");
            if files.read(&path).is_ok() {
                found.push(below.with_extension("").to_str().expect("a name of the world").to_owned());
            } else if below.iter().count() < 4 {
                waiting.push(path);
            }
        }
    }
    found
}

/// An import's path as a literal, a letter of it an escape at times, with a comment before it at others.
fn import_written(random: &mut Random, path: &str) -> String {
    let mut written = path.to_owned();
    if random.below(3) == 0 {
        let at = path.rfind('/').map_or(0, |slash| slash + 1);
        written.replace_range(at..=at, &format!("\\u{{{:x}}}", path.as_bytes()[at]));
    }
    let between = draw(random, &[" ", " ", "\n    // \"shapes\"\n    "]);
    format!("scope{between}\"{written}\"")
}

/// A file named `scope` that uses `twice` by an import, takes it by a pattern, hands the imported scope on, or has a
/// `twice` of its own beside the import.
fn world_source(random: &mut Random, scope: &str, path: &str) -> String {
    let import = import_written(random, path);
    let half = |callee: &str| format!("pub const half := fn(value: u64) -> u64 {{\n    return {callee}(value);\n}};\n");
    let body = match random.below(5) {
        0 | 1 => format!("pub const shapes := {import};\n\n{}", half("shapes.twice")),
        2 => format!("pub const .{{ twice }} := {import};\n\n{}", half("twice")),
        3 => format!("const via := {import};\n\n{}", half("via.shapes.twice")),
        _ => format!("pub const shapes := {import};\n\npub const twice := fn() {{\n}};\n"),
    };
    format!("scope {scope};\n\n{body}")
}

/// Projects below `/home` with a declaring file, users of it wherever a file may lie, a second file of its name, and
/// links to files and directories. A link that nothing around the project leads to is none of them, docs/TODO.md: those
/// of `/home/other` come with one that leads there.
fn world_generated(random: &mut Random) -> Platform {
    let platform = script_platform_loose(&[]);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("HOME".to_owned(), "/home".to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    file_write(&platform, "/home/project/build.nl", "scope build;\n");
    let declaring = *draw(random, &["/home/project", "/home/project", "/home/project/geo"]);
    let shapes = SHAPES.replace("value + value", "value");
    file_write(&platform, &format!("{declaring}/shapes.nl"), &shapes);
    for directory in ["/home", "/home/project/tools", "/home/project/vendor/pack", "/home/other"] {
        if random.below(3) == 0 {
            file_write(&platform, &format!("{directory}/build.nl"), "scope build;\n");
        }
    }
    if random.below(3) == 0 {
        let directory = *draw(random, &["/home/project/tools", "/home/other", "/home/project/out"]);
        file_write(&platform, &format!("{directory}/shapes.nl"), &shapes);
    } else if random.below(3) == 0 {
        // A project within has the declaring file as its own by a link.
        let target = format!("{declaring}/shapes.nl");
        platform.files.symlink(Path::new(&target), Path::new("/home/project/tools/shapes.nl")).expect("it is made");
    }
    let mut directories: Vec<&str> = WORLD_DIRECTORIES[..6].to_vec();
    // The directories a link may lead to stand from the start.
    for directory in WORLD_DIRECTORIES {
        file_write(&platform, &format!("{directory}/empty.nl"), "scope empty;\n");
    }
    if random.below(2) == 0 {
        let from = *draw(random, &directories);
        let linked = platform.files.symlink(Path::new("/home/other"), &Path::new(from).join("there"));
        linked.expect("the link is made");
        directories.extend(&WORLD_DIRECTORIES[6..]);
    }
    for link in 0..random.below(WORLD_LINKS_MAX) {
        let directory = Path::new(*draw(random, &directories));
        let made = if random.below(2) == 0 {
            let target = if random.below(6) == 0 { "/home" } else { *draw(random, &WORLD_DIRECTORIES) };
            platform.files.symlink(Path::new(target), &directory.join(format!("way_{link}")))
        } else {
            let paths = world_paths(platform.files.as_ref());
            platform.files.symlink(draw(random, &paths), &directory.join(format!("link_{link}.nl")))
        };
        made.expect("the link is made");
    }
    for file in 0..=random.below(WORLD_FILES_MAX) {
        // Any file outside may be what a link leads to, and one directly in `/home` is around the project.
        let anywhere = *draw(random, &WORLD_DIRECTORIES);
        let directory = *draw(random, &["/home", anywhere, anywhere]);
        let path = PathBuf::from(format!("{directory}/user_{file}.nl"));
        let projects = Projects::new(platform.files.as_ref(), Path::new("/toolchain"));
        let root = projects.file_place(&path, Path::new("/")).directory;
        let imports = world_imports(platform.files.as_ref(), &root);
        let near: Vec<String> = imports.iter().filter(|import| import.ends_with("shapes")).cloned().collect();
        let import = if near.is_empty() || random.below(3) == 0 { draw(random, &imports) } else { draw(random, &near) };
        let source = world_source(random, &format!("user_{file}"), import);
        file_write(&platform, path.to_str().expect("a name of the world"), &source);
        if random.below(4) == 0 {
            // It may stand elsewhere and be here by a link alone.
            let link = Path::new(*draw(random, &directories)).join(format!("linked_{file}.nl"));
            platform.files.symlink(&path, &link).expect("the link is made");
        }
    }
    platform
}

/// What `nya check` says of each file on disk, the new name written as the old one.
fn world_diagnostics(platform: &Platform) -> Vec<String> {
    let paths = world_paths(platform.files.as_ref());
    let checked = paths.iter().map(|path| {
        let path = path.to_str().expect("a name of the world");
        let (code, events) = cli_events(platform, &["check", path]);
        let events = events.into_iter().filter(|event| event["event"] == "diagnostic");
        let said: String = events.map(|event| format!("\n    {event}")).collect();
        format!("{path}: exit {code}{}", said.replace(RENAMED, "twice"))
    });
    checked.collect()
}

/// A rename that is done leaves each file on disk as it checked before, wherever it lies and by whatever path it reads
/// the name, or it is refused, R-005.
#[test]
fn a_rename_leaves_no_file_on_disk_with_another_diagnostic_or_is_refused() {
    let test =
        SeededTest::new("lsp", "rename::a_rename_leaves_no_file_on_disk_with_another_diagnostic_or_is_refused", 1500);
    let counts = [const { AtomicU64::new(0) }; 2].map(Arc::new);
    let [asked, done] = counts.clone();
    seeded_run_parallel(&test, move |seed: Seed| {
        let random = &mut Random::from_seed(seed);
        let platform = world_generated(random);
        let files = platform.files.as_ref();
        let text = |path: &Path| String::from_utf8(files.read(path).expect("it reads")).expect("UTF-8");
        let paths = world_paths(files);
        let declaring: Vec<&PathBuf> = paths
            .iter()
            .filter(|path| path.starts_with("/home/project") && path.ends_with("shapes.nl") && !files.is_symlink(path))
            .collect();
        let by_link: Vec<PathBuf> = world_imports(files, Path::new("/home/project"))
            .iter()
            .filter(|import| import.ends_with("/shapes"))
            .map(|import| Path::new("/home/project").join(import).with_extension("nl"))
            .collect();
        let is_by_link = random.below(4) == 0 && !by_link.is_empty();
        let path = if is_by_link { draw(random, &by_link) } else { *draw(random, &declaring) };
        let source = text(path);
        let uri = format!("file://{}", path.display());
        let mut script = Script::new();
        script.open(&uri, 1, &source);
        let at = byte(&source, "twice := fn", "twice");
        let renamed = script.rename(document_place(&uri, &source, at), RENAMED);
        let transcript = script.run(&platform, seed);
        transcript.crash_free();
        asked.fetch_add(1, Ordering::Relaxed);
        let Ok(answer) = transcript.response(renamed) else { return Ok(()) };
        done.fetch_add(1, Ordering::Relaxed);
        let before = world_diagnostics(&platform);
        let shown = || {
            let shown = |path: &PathBuf| {
                let leads = files.canonicalize(path).expect("it is there");
                format!("---- {} at {}\n{}", path.display(), leads.display(), text(path))
            };
            paths.iter().map(shown).collect::<Vec<_>>().join("\n")
        };
        let world = shown();
        for (uri, edits) in answer["changes"].as_object().expect("edits by file") {
            let path = Path::new(uri.strip_prefix("file://").expect("a file"));
            let edited = edits_apply(&text(path), edits);
            files.write(path, edited.as_bytes()).expect("the simulated file system writes");
        }
        let after = world_diagnostics(&platform);
        match before.iter().zip(&after).find(|(before, after)| before != after) {
            Some((before, after)) => Err(format!("renaming in {uri}, {before}\nbecomes {after}\n{world}")),
            None => Ok(()),
        }
    });
    let [asked, done] = counts.map(|count| count.load(Ordering::Relaxed));
    // A replay of one seed runs that one alone.
    if asked >= test.seeds_full {
        assert!(done * WORLD_DONE_SHARE >= asked, "{done} of {asked} renames are done");
    }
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
    let reason = twice_rename_answer(&failing(platform, "/project")).expect_err("a file there could import it");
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
fn a_pipe_that_an_open_document_imports_is_not_read() {
    let importer = "scope main;\n\nconst pipe := scope \"pipe\";\nconst main := fn() { let q := pipe.K; };\n";
    let platform = with_pipe(script_platform_loose(&[("pipe.nl", ""), ("main.nl", importer)]), "/project/pipe.nl");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, importer);
    script.run(&platform, Seed(0)).crash_free();
}

#[test]
fn a_pipe_with_a_source_files_name_is_not_read_for_a_rename() {
    let platform = script_platform_loose(&[("geo/pipe.nl", ""), ("geo/shapes.nl", SHAPES)]);
    let answer = twice_rename_answer(&with_pipe(platform, "/project/geo/pipe.nl"));
    assert!(answer.is_ok(), "{answer:?}");
    assert!(RealFileSystem::new().is_special(Path::new("/dev/null")), "a device reads as no file either");
    assert!(!RealFileSystem::new().is_special(Path::new("/dev")));
    let (read_end, _write_end) = std::io::pipe().expect("a pipe opens");
    // As `/dev/stdin` does, the link leads to a pipe that has no path of its own.
    let link = format!("/proc/self/fd/{}", read_end.as_raw_fd());
    assert!(RealFileSystem::new().is_special(Path::new(&link)), "a pipe behind a link reads as no file either");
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

/// What a function's name is called by is no operator, padded or not, R-005, R-007.
#[test]
fn r122_a_padded_name_is_marked_as_no_operator() {
    let padded = OPERATORS
        .replace("scope main;\n", "scope main;\n\nconst u64.add_up := fn(at: u64) -> u64 {\n    return at;\n};\n")
        .replace("return at + 1", "return ran\\  ges(at.add\\  _up())");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &padded);
    let marked = script.semantic_tokens(MAIN_URI);
    let transcript = run(script);
    let expected = [(byte(&padded, ".. 7", ".."), ".."), (byte(&padded, "..= 9", "..="), "..=")];
    assert_eq!(tokens(&padded, transcript.result(marked)), expected);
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
