//! Which files the server takes for a document's, R-442, over one simulated home directory: a loose file above two
//! projects, a project and a repository inside a project, a file deep in `src/`, links that lead around and a directory
//! that does not list. Every file of it declares a name that starts with `shared_`, so what an answer holds says what
//! the server read.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::session::{Script, Transcript, position};
use harness::sim::{Platform, Seed, SimulatedEnvironment};
use serde_json::{Value, json};

use crate::{cli_events, script_platform};

const HOME: &str = "/home/nya";
const LOOSE: &str = "projects/loose.nl";
const DEEP: &str = "projects/alpha/src/world/deep/tree.nl";
const NESTED: &str = "projects/alpha/tools/maker/maker.nl";
const BETA: &str = "projects/beta/src/main.nl";
const CHECKOUT: &str = "projects/alpha/tools/checkout/theirs.nl";
const DEPENDENCY: &str = "projects/alpha/vendor/thing/dependency.nl";
/// Each uses `shared_parts` of `alpha/parts.nl`, the last from a project of its own that has a `parts.nl` too.
const PARTS_USERS: [&str; 2] = ["projects/alpha/src/main.nl", DEEP];
const PARTS: &str = "projects/alpha/parts.nl";

/// A file with the name `shared_<name>` that uses the ones of `imports`.
fn source(name: &str, imports: &[&str]) -> String {
    let name_of = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
    let binding = |path: &&str| format!("const {} := scope \"{path}\";\n", name_of(path));
    let bound: String = imports.iter().map(binding).collect();
    let uses: String = imports.iter().map(|path| format!(" + {0}.shared_{0}()", name_of(path))).collect();
    format!("scope {name};\n\n{bound}\npub const shared_{name} := fn() -> u64 {{\n    return 1{uses};\n}};\n")
}

/// The files below `HOME`.
fn files() -> Vec<(&'static str, String)> {
    let build = || "scope build;\n".to_owned();
    vec![
        (LOOSE, source("loose", &["sibling"])),
        ("projects/sibling.nl", source("sibling", &[])),
        ("projects/unasked.nl", source("unasked", &["loose"])),
        ("projects/src/main.nl", source("main", &[])),
        ("projects/alpha/build.nl", build()),
        (PARTS, source("parts", &[])),
        (PARTS_USERS[0], source("main", &["parts"])),
        (DEEP, source("tree", &["parts"])),
        (DEPENDENCY, source("dependency", &[])),
        ("projects/alpha/vendor/thing/neighbour.nl", source("neighbour", &["vendor/thing/dependency"])),
        ("projects/alpha/out/generated.nl", source("generated", &["parts"])),
        ("projects/alpha/tools/maker/build.nl", build()),
        (NESTED, source("maker", &["parts"])),
        ("projects/alpha/tools/maker/parts.nl", source("parts", &[])),
        ("projects/alpha/tools/checkout/.git/HEAD", String::new()),
        (CHECKOUT, source("theirs", &["parts"])),
        ("projects/beta/build.nl", build()),
        (BETA, source("main", &["helper"])),
        ("projects/beta/helper.nl", source("helper", &[])),
        ("projects/beta/examples/one/build.nl", build()),
        ("projects/beta/examples/one/src/main.nl", source("one", &["helper"])),
    ]
}

/// Two files of the toolchain, one the other's user, and an importer of it in a project, which no other test has.
const SHELF: &str = "/toolchain/std/shelf.nl";
const SHELF_USER: &str = "/toolchain/std/ledger.nl";
const SHELF_IMPORTER: &str = "projects/beta/reader.nl";

fn shelf_files() -> Vec<(&'static str, String)> {
    vec![
        (SHELF, source("shelf", &[])),
        (SHELF_USER, source("ledger", &["std/shelf"])),
        (SHELF_IMPORTER, source("reader", &["std/shelf"])),
    ]
}

/// A name that starts with `/` is a path already.
fn path(name: &str) -> PathBuf {
    Path::new(HOME).join(name)
}

fn uri(name: &str) -> String {
    format!("file://{}", path(name).display())
}

fn text(name: &str) -> String {
    let found = files().into_iter().chain(shelf_files()).find(|(path, _)| *path == name);
    found.unwrap_or_else(|| panic!("`{name}` is a file of these tests")).1
}

/// The home directory with its files, three links around it and `HOME` naming it.
fn home() -> Platform {
    let platform = script_platform(&[]);
    for (name, text) in files() {
        platform.files.write(&path(name), text.as_bytes()).expect("the file writes");
    }
    let links = [
        ("projects", "projects/alpha/around"),
        ("projects/alpha", "projects/alpha/src/again"),
        ("projects/alpha/src/world", "world"),
    ];
    for (target, link) in links {
        platform.files.symlink(&path(target), &path(link)).expect("the link is made");
    }
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("HOME".to_owned(), HOME.to_owned())], 1);
    Platform { environment: Arc::new(environment), ..platform }
}

/// `name` with the unknown name `shared_` used in it, and the byte behind that.
fn with_unknown(name: &str) -> (String, usize) {
    let text = text(name).replace("    return 1", "    shared_;\n    return 1");
    let at = text.find("shared_;").expect("it stands") + "shared_".len();
    (text, at)
}

fn run(script: Script, platform: &Platform) -> Transcript {
    let transcript = script.run(platform, Seed(0));
    transcript.crash_free();
    transcript
}

/// The scopes whose `shared_` names a completion in `name` offers with an import, asked twice, since one request reads
/// a part of the names. The name of a scope the file imports is written through that and stands apart.
fn scopes_offered(platform: &Platform, name: &str) -> BTreeSet<String> {
    scopes_offered_beside(platform, &[], name)
}

/// `scopes_offered` with the files `open` open before.
fn scopes_offered_beside(platform: &Platform, open: &[&str], name: &str) -> BTreeSet<String> {
    let (text, at) = with_unknown(name);
    let mut script = Script::new();
    for document in open {
        script.open(&uri(document), 1, &self::text(document));
    }
    script.open(&uri(name), 1, &text);
    let place = json!({ "textDocument": { "uri": uri(name) }, "position": position(&text, at) });
    script.request("textDocument/completion", place.clone());
    let asked = script.request("textDocument/completion", place);
    let transcript = run(script, platform);
    let items = transcript.result(asked)["items"].as_array().expect("completion items").clone();
    let outside =
        items.iter().filter(|item| item["additionalTextEdits"].as_array().is_some_and(|edits| !edits.is_empty()));
    let shared = outside.filter(|item| item["label"].as_str().is_some_and(|label| label.starts_with("shared_")));
    shared.filter_map(|item| item["labelDetails"]["description"].as_str()).map(str::to_owned).collect()
}

/// The files with a use or the declaration of `name`, asked in the last of the `open` documents, each once by its name
/// here.
fn files_referring(platform: &Platform, open: &[&str], name: &str) -> Result<BTreeSet<String>, String> {
    let asked_in = open.last().expect("the document asked in is open");
    let mut script = Script::new();
    for document in open {
        script.open(&uri(document), 1, &text(document));
    }
    let text = text(asked_in);
    let at = text.find(name).expect("the name stands in the document");
    let [_, _, _, asked] = script.place(&uri(asked_in), &text, at);
    let transcript = run(script, platform);
    let found = transcript.response(asked).map_err(str::to_owned)?;
    let uris = found.as_array().expect("locations").iter().filter_map(|location| location["uri"].as_str());
    let home = format!("{HOME}/");
    let paths = uris.filter_map(|uri| uri.strip_prefix("file://"));
    Ok(paths.map(|path| path.strip_prefix(&home).unwrap_or(path).to_owned()).collect())
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

/// What the designer reported: a file somewhere, and the server finds other projects.
#[test]
fn r442_a_file_outside_any_project_is_offered_the_toolchain_alone() {
    let platform = home();
    assert_eq!(scopes_offered(&platform, LOOSE), set(&[]));

    let loose = text(LOOSE);
    let mut script = Script::new();
    script.open(&uri(LOOSE), 1, &loose);
    let import = loose.replace("scope \"sibling\"", "scope \"\"");
    script.edit(&uri(LOOSE), 2, &loose, &import);
    let at = import.find("scope \"\"").expect("it stands") + "scope \"".len();
    let place = json!({ "textDocument": { "uri": uri(LOOSE) }, "position": position(&import, at) });
    let asked = script.request("textDocument/completion", place);
    let transcript = run(script, &platform);
    let items = transcript.result(asked)["items"].as_array().expect("completion items").clone();
    let paths: BTreeSet<String> = items.iter().filter_map(|item| item["label"].as_str()).map(str::to_owned).collect();
    let is_std = |path: &String| path == "std" || path.starts_with("std/") || path == "language/";
    assert!(!paths.is_empty());
    assert!(paths.iter().all(is_std), "an import's path offers the toolchain: {paths:?}");
}

#[test]
fn r442_an_unknown_name_outside_any_project_is_not_looked_for_in_the_projects_below() {
    let titles = |name: &str| {
        let text = text(name).replace("    return 1", "    let found := shared_helper();\n    return 1");
        let mut script = Script::new();
        script.open(&uri(name), 1, &text);
        let asked = script.actions(&uri(name));
        let transcript = run(script, &home());
        let actions = transcript.result(asked).as_array().expect("code actions").clone();
        let titles = actions.iter().filter_map(|action| action["title"].as_str());
        titles.filter(|title| title.contains("helper")).map(str::to_owned).collect::<Vec<String>>()
    };
    assert_eq!(titles(LOOSE), Vec::<String>::new());
    assert_eq!(titles("projects/beta/examples/one/src/main.nl"), Vec::<String>::new(), "a project of its own");
}

/// A written import still reaches the file beside it, and the uses are those of the program alone.
#[test]
fn r442_a_file_outside_any_project_is_a_program_of_its_own() {
    let platform = home();
    let mut script = Script::new();
    script.open(&uri(LOOSE), 1, &text(LOOSE));
    let transcript = run(script, &platform);
    assert_eq!(transcript.diagnostics(&uri(LOOSE)), Vec::<Value>::new());

    let referring = |open: &[&str], name: &str| files_referring(&platform, open, name);
    assert_eq!(referring(&[LOOSE], "shared_loose"), Ok(set(&[LOOSE])), "`unasked.nl` uses it and is not open");
    let both = set(&[LOOSE, "projects/sibling.nl"]);
    assert_eq!(referring(&[LOOSE], "shared_sibling"), Ok(both));
    let own = set(&["projects/sibling.nl"]);
    assert_eq!(
        referring(&[LOOSE, "projects/sibling.nl"], "shared_sibling"),
        Ok(own),
        "its importer is another program"
    );
}

/// The imports of a loose file resolve from its own directory, whether a file that imports it from another one is open
/// before it, after it or not at all, and whether they would name something else from there.
#[test]
fn r442_an_open_loose_file_is_checked_over_itself_beside_its_importer() {
    let (importer, imported) = ("loose/importer.nl", "loose/sub/imported.nl");
    let importer_text = "scope importer;\n\nconst imported := scope \"sub/imported\";\n";
    let imported_text = source("imported", &["helper"]);
    for other in [None, Some("scope helper;\n")] {
        let platform = home();
        let helper = source("helper", &[]);
        let mut written = vec![(importer, importer_text), (imported, &imported_text), ("loose/sub/helper.nl", &helper)];
        written.extend(other.map(|other| ("loose/helper.nl", other)));
        for (name, text) in written {
            platform.files.write(&path(name), text.as_bytes()).expect("the file writes");
        }
        let (first, second) = ((importer, importer_text), (imported, imported_text.as_str()));
        for opened in [vec![second], vec![first, second], vec![second, first]] {
            let mut script = Script::new();
            for (name, text) in &opened {
                script.open(&uri(name), 1, text);
            }
            let shown = run(script, &platform).diagnostics(&uri(imported));
            assert_eq!(shown, Vec::<Value>::new(), "{opened:?} with `loose/helper.nl` {other:?}");
        }
    }
}

/// A file of the toolchain is answered over its folder there, also while a project's file that imports it is open: no
/// name of that project is offered, and the uses beside it are found.
#[test]
fn r442_a_file_of_the_toolchain_is_answered_over_its_own_folder() {
    let platform = home();
    for (name, text) in shelf_files() {
        platform.files.write(&path(name), text.as_bytes()).expect("the file writes");
    }
    for open in [&[][..], &[SHELF_IMPORTER]] {
        assert_eq!(scopes_offered_beside(&platform, open, SHELF), set(&["std/ledger"]), "beside {open:?}");
        let users = files_referring(&platform, &[open, &[SHELF]].concat(), "shared_shelf");
        assert_eq!(users, Ok(set(&[SHELF, SHELF_USER])), "beside {open:?}");
    }
}

#[test]
fn r442_a_file_deep_in_a_project_resolves_and_is_offered_its_projects_files() {
    let platform = home();
    let mut script = Script::new();
    script.open(&uri(DEEP), 1, &text(DEEP));
    let transcript = run(script, &platform);
    assert_eq!(transcript.diagnostics(&uri(DEEP)), Vec::<Value>::new(), "`scope \"parts\"` is the project root's");
    assert_eq!(scopes_offered(&platform, DEEP), set(&["src/main", "tools/checkout/theirs"]));
    let users = files_referring(&platform, &[PARTS], "shared_parts");
    assert_eq!(users, Ok(set(&[PARTS, PARTS_USERS[0], PARTS_USERS[1], CHECKOUT])), "a repository is no border");
}

/// No walk of the project goes into `vendor/`, but one asked about a file there does.
#[test]
fn r442_a_file_in_vendor_finds_the_uses_beside_it() {
    let users = files_referring(&home(), &[DEPENDENCY], "shared_dependency");
    assert_eq!(users, Ok(set(&[DEPENDENCY, "projects/alpha/vendor/thing/neighbour.nl"])));
}

/// Above a link stands the parent of the directory it leads to, so its files are of the project they are of there. The
/// project's files name such a file by its other path, which the refusal of references says.
#[test]
fn r442_a_file_behind_a_link_is_of_the_project_the_link_leads_into() {
    let platform = home();
    let (behind, deep) = (format!("file://{HOME}/world/deep/tree.nl"), text(DEEP));
    let mut script = Script::new();
    script.open(&behind, 1, &deep);
    let at = deep.find("shared_tree").expect("it is declared");
    let [_, _, _, asked] = script.place(&behind, &deep, at);
    let transcript = run(script, &platform);
    assert_eq!(transcript.diagnostics(&behind), Vec::<Value>::new(), "`scope \"parts\"` is the project root's");
    let refused = transcript.response(asked).expect_err("the project's files name it otherwise");
    assert!(refused.contains("symbolic link"), "{refused}");
    assert!(refused.contains(&format!("{HOME}/{DEEP}")), "{refused}");
}

#[test]
fn r442_a_project_in_a_project_is_its_own() {
    let platform = home();
    assert_eq!(scopes_offered(&platform, NESTED), set(&[]));
    let own = "projects/alpha/tools/maker/parts.nl";
    assert_eq!(files_referring(&platform, &[PARTS, NESTED], "shared_parts"), Ok(set(&[NESTED, own])));
}

/// An open file of a project is checked there although the program of another open file imports it.
#[test]
fn r442_an_imported_file_of_another_project_is_checked_in_its_own() {
    let platform = home();
    let importer = "scope reader;\n\nconst main := scope \"alpha/src/main\";\n";
    let (main, reader) = (PARTS_USERS[0], uri("projects/reader.nl"));
    for main_is_first in [true, false] {
        let mut script = Script::new();
        if main_is_first {
            script.open(&uri(main), 1, &text(main));
        }
        script.open(&reader, 1, importer);
        if !main_is_first {
            script.open(&uri(main), 1, &text(main));
        }
        let transcript = run(script, &platform);
        assert_eq!(transcript.diagnostics(&uri(main)), Vec::<Value>::new(), "first: {main_is_first}");
    }
}

/// What does not list hides no other name from a completion, and references, which could then miss a use, say so.
#[test]
fn r442_a_directory_that_does_not_list_is_left_out_of_what_is_offered() {
    let sealed = path("projects/alpha/sealed");
    let platform = home();
    platform.files.write(&sealed.join("secret.nl"), source("secret", &[]).as_bytes()).expect("the file writes");
    platform.faults.paths_fail(vec![sealed]);
    assert_eq!(scopes_offered(&platform, DEEP), set(&["src/main", "tools/checkout/theirs"]));
    let refused = files_referring(&platform, &[PARTS], "shared_parts").expect_err("the walk is not whole");
    assert!(refused.contains("sealed"), "{refused}");
}

/// A `build.nl` made or closed unsaved while a file is open moves that file.
#[test]
fn r442_a_build_nl_that_comes_makes_the_project_of_an_open_file() {
    let platform = home();
    let (loose, at) = with_unknown(LOOSE);
    let place = json!({ "textDocument": { "uri": uri(LOOSE) }, "position": position(&loose, at) });
    let build = uri("projects/build.nl");
    let mut script = Script::new();
    script.open(&uri(LOOSE), 1, &loose);
    let ask = |script: &mut Script| script.request("textDocument/completion", place.clone());
    let before = ask(&mut script);
    script.open(&build, 1, "scope build;\n");
    let during = ask(&mut script);
    script.close(&build);
    let after = ask(&mut script);
    let transcript = run(script, &platform);
    let offers = |asked: i32| -> BTreeSet<String> {
        let items = transcript.result(asked)["items"].as_array().expect("completion items");
        let scopes = items.iter().filter_map(|item| item["labelDetails"]["description"].as_str());
        scopes.filter(|scope| *scope == "unasked" || scope.starts_with("alpha")).map(str::to_owned).collect()
    };
    assert_eq!([before, during, after].map(offers), [set(&[]), set(&["unasked"]), set(&[])]);
}

/// What the server listed for completions is listed again once a project below comes or goes.
#[test]
fn r442_a_build_nl_that_comes_takes_its_files_out_of_what_was_offered() {
    let platform = home();
    let (text, at) = with_unknown(DEEP);
    let place = json!({ "textDocument": { "uri": uri(DEEP) }, "position": position(&text, at) });
    let build = uri("projects/alpha/tools/checkout/build.nl");
    let mut script = Script::new();
    script.open(&uri(DEEP), 1, &text);
    let ask = |script: &mut Script| {
        script.request("textDocument/completion", place.clone());
        script.request("textDocument/completion", place.clone())
    };
    let before = ask(&mut script);
    script.open(&build, 1, "scope build;\n");
    let during = ask(&mut script);
    script.close(&build);
    let after = ask(&mut script);
    let transcript = run(script, &platform);
    let is_offered = |asked: i32| {
        let items = transcript.result(asked)["items"].as_array().expect("completion items");
        items.iter().any(|item| item["labelDetails"]["description"] == "tools/checkout/theirs")
    };
    assert_eq!([before, during, after].map(is_offered), [true, false, true]);
}

/// References list the files of the project whatever is open: none of `out/`, saved or not, and none of a project below
/// it, where an unsaved file's import would name a file of this one too.
#[test]
fn r442_references_do_not_depend_on_what_is_open() {
    let platform = home();
    let parts = text(PARTS);
    let ask = |opened: &[(&str, String)]| {
        let mut script = Script::new();
        for (name, text) in opened {
            script.open(&uri(name), 1, text);
        }
        script.open(&uri(PARTS), 1, &parts);
        let at = parts.find("shared_parts").expect("it is declared");
        let [_, _, _, asked] = script.place(&uri(PARTS), &parts, at);
        run(script, &platform).result(asked).clone()
    };
    let alone = ask(&[]);
    let using = source("made", &["parts"]);
    for opened in
        ["projects/alpha/out/generated.nl", "projects/alpha/out/made.nl", "projects/alpha/tools/maker/made.nl"]
    {
        let text = if opened.ends_with("generated.nl") { text(opened) } else { using.clone() };
        assert_eq!(ask(&[(opened, text)]), alone, "beside {opened}");
    }
    let of_project = ask(&[("projects/alpha/made.nl", using)]);
    assert_ne!(of_project, alone, "a file of the project counts before it is saved");
}

/// Neither what `HOME` names nor a `src/main.nl` decides: the nearest `build.nl` alone does.
#[test]
fn r442_a_build_nl_alone_makes_a_project() {
    let platform = home();
    let variables = vec![("HOME".to_owned(), format!("{HOME}/projects/alpha"))];
    let at_home =
        Platform { environment: Arc::new(SimulatedEnvironment::new(Vec::new(), variables, 1)), ..platform.clone() };
    assert_eq!(scopes_offered(&at_home, DEEP), set(&["src/main", "tools/checkout/theirs"]));
    platform.files.remove_file(&path("projects/beta/build.nl")).expect("the file is removed");
    let users = files_referring(&platform, &["projects/beta/helper.nl"], "shared_helper");
    assert_eq!(users, Ok(set(&["projects/beta/helper.nl"])), "a `src/main.nl` makes no project");
    platform.files.write(&path("projects/beta/build.nl/one.nl"), b"scope one;\n").expect("the file writes");
    let users = files_referring(&platform, &["projects/beta/helper.nl"], "shared_helper");
    assert_eq!(users, Ok(set(&["projects/beta/helper.nl"])), "nor does a directory `build.nl`");
}

/// `nya check` and `nya query` of a file read the program the server checks it in.
#[test]
fn r442_the_command_line_takes_the_same_project() {
    let platform = home();
    let library = vec![("HOME".to_owned(), HOME.to_owned()), ("NYA_LIB".to_owned(), "/toolchain".to_owned())];
    let platform = Platform { environment: Arc::new(SimulatedEnvironment::new(Vec::new(), library, 1)), ..platform };
    for name in [LOOSE, DEEP, NESTED, BETA] {
        let file = format!("{HOME}/{name}");
        let (code, events) = cli_events(&platform, &["check", &file]);
        assert_eq!(code, 0, "{name}: {events:?}");
    }
    let deep = text(DEEP);
    let line = deep.lines().position(|line| line.contains("parts.shared_parts")).expect("the use stands") + 1;
    let column = deep.lines().nth(line - 1).and_then(|line| line.find("shared_parts")).expect("the use stands") + 1;
    let (code, events) =
        cli_events(&platform, &["query", "definition", "-at", &format!("{HOME}/{DEEP}:{line}:{column}")]);
    assert_eq!(code, 0, "{events:?}");
    assert!(events.iter().any(|event| event.to_string().contains(&format!("{HOME}/{PARTS}"))), "{events:?}");
}

/// The files the overlay's walk takes are those of the disk: it enters no other project beside unsaved texts either.
#[test]
fn r442_a_walk_enters_no_link_and_no_other_project() {
    let platform = home();
    let library = Path::new("/toolchain");
    let projects = frontend::project::Projects::new(platform.files.as_ref(), library);
    let sources = |name: &str| projects.sources(&path(name), &path(name)).expect("the directory lists");
    let expected = [PARTS_USERS[0], DEEP, PARTS, CHECKOUT, "projects/alpha/build.nl"].map(path);
    assert_eq!(sources("projects/alpha").into_iter().collect::<BTreeSet<PathBuf>>(), BTreeSet::from(expected));
    assert_eq!(sources("projects"), Vec::<PathBuf>::new(), "no project's directory");
    let below = projects.sources_below(&path("projects")).expect("the directory lists");
    let named = [LOOSE, "projects/sibling.nl", "projects/src/main.nl", "projects/unasked.nl"].map(path);
    assert_eq!(below.into_iter().collect::<BTreeSet<PathBuf>>(), BTreeSet::from(named), "a directory a user names");
}

/// A revision ends with every open document published at its version, COMPILER_SPEC, LSP and the tool surface, also
/// one whose program the edit left as it was: a client, and a session test, see by it that the revision is settled.
#[test]
fn r081_an_edit_publishes_every_open_document_again_whatever_its_program() {
    let platform = home();
    let (edited, beside) = (LOOSE, "projects/sibling.nl");
    let before = text(edited);
    let after = format!("{before}\n");
    let mut script = Script::new();
    script.open(&uri(edited), 1, &before);
    script.open(&uri(beside), 1, &text(beside));
    script.edit(&uri(edited), 2, &before, &after);
    let transcript = run(script, &platform);
    let versions = |name: &str| -> Vec<Option<i64>> {
        let published = transcript.publishes().filter(|params| params["uri"] == uri(name).as_str());
        published.map(|params| params["version"].as_i64()).collect()
    };
    assert_eq!(versions(edited).last(), Some(&Some(2)), "the edited document at its new version");
    let beside_versions = versions(beside);
    assert!(beside_versions.len() >= 2, "the other document, which stands alone, again: {beside_versions:?}");
    assert!(beside_versions.iter().all(|version| *version == Some(1)), "at its own version: {beside_versions:?}");
}
