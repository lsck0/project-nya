//! Completion through the scripted client: the names in scope and what a place wants, R-439, and the names of scopes
//! not imported yet with the import they add, R-438, there and as code actions on an unknown name. Those of the
//! toolchain's `bindings/` and `engine/` are the checkout's own files.

use std::path::Path;

use fuzz::checkout::std_write;
use fuzz::session::{SESSION_STD_PATH, Script, edits_apply, position};
use harness::sim::{FileSystem, Platform, RealFileSystem, Seed};
use serde_json::{Value, json};

use crate::script_platform;

const MAIN_URI: &str = "file:///project/main.nl";
const MAIN: &str = "scope main;

const alpha := scope \"alpha\";
const omega := scope \"omega\";

const LIMIT: u64 = 7;

const narrow := fn() -> u8 {
    return 1;
};

const wide := fn(first: u8, second: u64) -> u64 {
    return second;
};
";
const ALPHA: &str = "scope alpha;

pub const alpha_make := fn() -> u64 {
    return 1;
};

const alpha_hidden := fn() -> u64 {
    return 1;
};
";
const MIDDLE: &str = "scope middle;

pub const shared := fn() -> u64 {
    return 1;
};

const middle_hidden := fn() -> u64 {
    return 1;
};
";
const OTHER: &str = "scope shapes;

pub const shared := fn() -> u64 {
    return 2;
};
";
const FILES: &[(&str, &str)] = &[
    ("alpha.nl", ALPHA),
    ("middle.nl", MIDDLE),
    ("omega.nl", "scope omega;\n\npub const omega_make := fn() -> u64 {\n    return 1;\n};\n"),
    ("inner/shapes.nl", OTHER),
];

/// A project whose `panels/` has an `index.nl`, so the directory's path names that file's scope.
const DIRECTORY_FILES: &[(&str, &str)] = &[
    ("alpha.nl", ALPHA),
    ("omega.nl", "scope omega;\n"),
    ("panels/index.nl", "scope panels;\n\npub const panel_make := fn() -> u64 {\n    return 1;\n};\n"),
    ("panels/buttons.nl", "scope buttons;\n"),
];

/// The document with `marked` in place of `return second;` and the items at its `|`, in the order an editor shows
/// them.
fn completed(marked: &str) -> (String, Vec<Value>) {
    completed_among(FILES, marked)
}

/// `completed` in a project of `files`.
fn completed_among(files: &[(&str, &str)], marked: &str) -> (String, Vec<Value>) {
    let marked = MAIN.replace("return second;", marked);
    let at = marked.find('|').expect("the cursor is marked");
    let text = marked.replace('|', "");
    let platform = script_platform(&[files, &[("main.nl", MAIN)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    script.edit(MAIN_URI, 2, MAIN, &text);
    let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
    let asked = script.request("textDocument/completion", place);
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let mut items = transcript.result(asked)["items"].as_array().expect("a completion list").clone();
    items.sort_by_key(|item| item["sortText"].as_str().unwrap_or_default().to_owned());
    (text, items)
}

/// The labels offered in an import whose path is written as far as `path`, in a project of `files`.
fn paths_offered(files: &[(&str, &str)], path: &str) -> Vec<String> {
    let line = format!("const new := scope \"{path}");
    let text = MAIN.replace("const alpha := scope \"alpha\";", &format!("{line}\";"));
    let platform = script_platform(&[files, &[("main.nl", MAIN)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let at = text.find(&line).expect("it stands") + line.len();
    let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
    let asked = script.request("textDocument/completion", place);
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let items = transcript.result(asked)["items"].as_array().expect("a completion list").clone();
    labels(&items).into_iter().map(str::to_owned).collect()
}

fn labels(items: &[Value]) -> Vec<&str> {
    items.iter().filter_map(|item| item["label"].as_str()).collect()
}

fn item<'items>(items: &'items [Value], label: &str) -> &'items Value {
    let found = items.iter().find(|item| item["label"] == label);
    found.unwrap_or_else(|| panic!("`{label}` is offered: {:?}", labels(items)))
}

/// Whether `item` is the name `label` of the scope at `path`, named beside the label.
fn is_from(item: &Value, label: &str, path: &str) -> bool {
    item["label"] == label && item["labelDetails"]["description"] == path
}

/// The document once `item` is accepted.
fn accepted(text: &str, item: &Value) -> String {
    let mut edits = item["additionalTextEdits"].as_array().cloned().unwrap_or_default();
    edits.push(item["textEdit"].clone());
    edits_apply(text, &json!(edits))
}

#[test]
fn r438_an_accepted_name_adds_its_import_in_its_place() {
    let (text, items) = completed("return sha|");
    let middle = items.iter().find(|item| is_from(item, "shared", "middle"));
    let expected = text
        .replace("return sha", "return middle.shared")
        .replace("const omega :=", "const middle := scope \"middle\";\nconst omega :=");
    assert_eq!(accepted(&text, middle.expect("`middle` has the name")), expected);
}

#[test]
fn r438_every_scope_with_the_name_is_offered_and_no_private_name() {
    let (_, items) = completed("return sha|");
    let shared: Vec<&Value> = items.iter().filter(|item| item["label"] == "shared").collect();
    assert_eq!(shared.len(), 2, "`middle` and `inner/shapes` have the name");
    let (_, items) = completed("return mid|");
    assert!(!labels(&items).contains(&"middle_hidden"), "a private name is never offered: {:?}", labels(&items));
}

#[test]
fn r438_an_imported_scopes_names_are_written_through_its_import() {
    let (text, items) = completed("return alph|");
    let made = item(&items, "alpha_make");
    assert_eq!(labels(&items).iter().filter(|label| **label == "alpha_make").count(), 1, "one way to write it");
    assert!(made.get("additionalTextEdits").is_none(), "the file has the import");
    assert_eq!(accepted(&text, made), text.replace("return alph", "return alpha.alpha_make"));
    assert!(!labels(&items).contains(&"alpha_hidden"));
}

#[test]
fn r438_stds_scopes_are_offered_with_their_import() {
    let (text, items) = completed("return println|");
    let printed = items.iter().find(|item| is_from(item, "println", "std/io"));
    let expected = text
        .replace("return println", "return io.println")
        .replace("scope \"omega\";", "scope \"omega\";\nconst io := scope \"std/io\";");
    assert_eq!(accepted(&text, printed.expect("`std/io` has the name")), expected);
}

/// The statement behind the `:` of an `if` or a `case` may call a function, and no type stands there.
#[test]
fn a_function_is_offered_behind_a_colon_that_a_statement_follows() {
    for written in
        ["if second == 1: alph|", "if let .some(found) := second: alph|", "switch second { case 1 if true: alph|"]
    {
        assert!(labels(&completed(written).1).contains(&"alpha_make"), "{written}");
    }
    for written in ["let made: alph|", "if second == 1 { let made: alph|"] {
        assert!(!labels(&completed(written).1).contains(&"alpha_make"), "{written}");
    }
}

/// The whole `std` is more than one request reads, so the first answers lack names and the index grows with each.
#[test]
fn a_client_that_asks_again_is_offered_all_of_std() {
    const REQUESTS: usize = 40;
    let text = MAIN.replace("return second;", "return println;");
    let at = text.find("println").expect("it stands") + "println".len();
    let platform = script_platform(&[FILES, &[("main.nl", MAIN)]].concat());
    std_write(platform.files.as_ref(), Path::new(SESSION_STD_PATH));
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
    let asked: Vec<i32> = (0..REQUESTS).map(|_| script.request("textDocument/completion", place.clone())).collect();
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let offers = |asked: i32| {
        let items = transcript.result(asked)["items"].as_array().expect("a completion list");
        items.iter().any(|item| is_from(item, "println", "std/io"))
    };
    assert!(offers(asked[REQUESTS - 1]), "`std/io` has the name");
    assert!(asked.iter().all(|&asked| transcript.result(asked)["isIncomplete"] == true), "each says so");
}

/// `script_platform` with files of the checkout's `bindings/` and `engine/` beside its `std/`.
fn toolchain_platform(shipped: &[&str], files: &[(&str, &str)]) -> Platform {
    let platform = script_platform(files);
    for path in shipped {
        let bytes = RealFileSystem::new().read(&Path::new("lib").join(path)).expect("a file of the checkout reads");
        let place = Path::new(SESSION_STD_PATH).with_file_name("").join(path);
        platform.files.write(&place, &bytes).expect("the simulated file system writes");
    }
    platform
}

const SHIPPED: &[&str] = &["bindings/sdl.ni", "engine/window.nl", "engine/ui/index.nl"];
const ALONE: &str = "scope main;

const io := scope \"std/io\";

const main := fn() {
    WRITTEN
};
";

/// The document with `written` in `main` and, in the order an editor shows them, the items behind it once the client
/// asked a second time, as it does while the name grows.
fn completed_with(platform: &Platform, written: &str) -> (String, Vec<Value>) {
    let text = ALONE.replace("WRITTEN", written);
    platform.files.write(Path::new("/project/main.nl"), text.as_bytes()).expect("the document is saved");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let at = text.find(written).expect("it stands") + written.len();
    let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
    script.request("textDocument/completion", place.clone());
    let asked = script.request("textDocument/completion", place);
    let transcript = script.run(platform, Seed(0));
    transcript.crash_free();
    let mut items = transcript.result(asked)["items"].as_array().expect("a completion list").clone();
    items.sort_by_key(|item| item["sortText"].as_str().unwrap_or_default().to_owned());
    (text, items)
}

fn from<'items>(items: &'items [Value], label: &str, path: &str) -> &'items Value {
    let found = items.iter().find(|item| is_from(item, label, path));
    found.unwrap_or_else(|| panic!("`{label}` of `{path}` is offered: {:?}", labels(items)))
}

/// The case the designer reported: a file that imports `std/io` alone, and `SDL` typed in it.
#[test]
fn the_names_of_a_shipped_binding_are_offered_with_its_import() {
    let platform = toolchain_platform(SHIPPED, &[]);
    for written in ["SDL_In", "sdl_in"] {
        let (text, items) = completed_with(&platform, written);
        let expected = text
            .replace("    sdl_in", "    sdl.SDL_Init")
            .replace("    SDL_In", "    sdl.SDL_Init")
            .replace("const io :=", "const sdl := scope \"sdl\";\nconst io :=");
        assert_eq!(accepted(&text, from(&items, "SDL_Init", "sdl")), expected, "{written}");
    }
    let (_, items) = completed_with(&platform, "SDL_Init");
    let outside: Vec<&str> = labels(&items).into_iter().filter(|label| label.starts_with("SDL_Init")).collect();
    assert_eq!(outside[0], "SDL_Init", "the name as written stands before the longer ones: {outside:?}");
}

#[test]
fn the_names_of_the_engine_are_offered_with_their_import() {
    let platform = toolchain_platform(SHIPPED, &[]);
    let (text, items) = completed_with(&platform, "StartOp");
    let described = from(&items, "StartOptions", "engine/window");
    let expected = text
        .replace("    StartOp", "    window.StartOptions")
        .replace("const io :=", "const window := scope \"engine/window\";\nconst io :=");
    assert_eq!(accepted(&text, described), expected);
}

#[test]
fn a_scope_not_imported_is_offered_by_its_own_name() {
    let platform = toolchain_platform(SHIPPED, &[("shapes.nl", OTHER), ("empty.nl", "scope empty;\n")]);
    let import = |text: &str, written: &str, name: &str, path: &str| {
        text.replace(&format!("    {written}\n"), &format!("    {name}\n"))
            .replace("const io :=", &format!("const {name} := scope \"{path}\";\nconst io :="))
    };
    for (written, name, path) in [
        ("sd", "sdl", "sdl"),
        ("wind", "window", "engine/window"),
        ("shap", "shapes", "shapes"),
        // The word being written is no use of the name that the import would clash with.
        ("sdl", "sdl", "sdl"),
        ("window", "window", "engine/window"),
    ] {
        let (text, items) = completed_with(&platform, written);
        let scope = from(&items, name, path);
        assert_eq!(scope["kind"], 9, "a module: {scope}");
        let expected = import(&text, written, name, path);
        let written = accepted(&text, scope);
        // `std/io` stands before `shapes` only in the order of the paths.
        assert!(written.contains(&format!("    {name}\n")), "{written}");
        assert!(written.contains(&format!("const {name} := scope \"{path}\";\n")), "{written}");
        assert_eq!(written.len(), expected.len(), "{written}");
    }
    let (_, items) = completed_with(&platform, "io");
    assert!(!items.iter().any(|item| is_from(item, "io", "std/io")), "the file imports it: {:?}", labels(&items));
    let (_, items) = completed_with(&platform, "empt");
    assert!(!labels(&items).contains(&"empty"), "a scope without a public name gives nothing");
}

/// A file being written may lack a `;`, behind which its outline finds no declaration.
#[test]
fn a_name_behind_a_missing_semicolon_is_offered() {
    let written = "scope signals;\n\npub const signal_first := 1\npub const signal_second := 2;\n";
    let platform = toolchain_platform(SHIPPED, &[("signals.nl", written)]);
    let (_, items) = completed_with(&platform, "signal_");
    assert!(labels(&items).contains(&"signal_first"), "{:?}", labels(&items));
    assert!(labels(&items).contains(&"signal_second"), "{:?}", labels(&items));
}

/// SDL has 2,797 public names, more than one answer offers.
#[test]
fn a_bindings_names_never_hide_those_of_std_and_the_project() {
    let own = "scope signals;\n\npub const SDL_SIGNAL_OF_THE_PROJECT_LONGER_THAN_MOST := 1;\n";
    let platform = toolchain_platform(SHIPPED, &[("signals.nl", own)]);
    let (_, items) = completed_with(&platform, "SDL_");
    from(&items, "SDL_SIGNAL_OF_THE_PROJECT_LONGER_THAN_MOST", "signals");
    assert!(items.len() < 400, "an answer has a bound: {}", items.len());
}

/// One file for the simulated toolchain, `std/walls.nl`.
fn shipped_write(platform: &Platform, path: &str, text: &str) {
    let place = Path::new(SESSION_STD_PATH).with_file_name("").join(path);
    platform.files.write(&place, text.as_bytes()).expect("the simulated file system writes");
}

/// A file of the scope `scope` whose public constants are `names`.
fn constants_file(scope: &str, names: impl IntoIterator<Item = String>) -> String {
    let constants = names.into_iter().map(|name| format!("pub const {name} := 1;\n"));
    format!("scope {scope};\n\n{}", constants.collect::<String>())
}

/// A name's origin weighs more than its length: each name here is shorter than the one before it.
#[test]
fn the_projects_names_stand_before_what_it_imports_and_that_before_the_toolchains() {
    let own = constants_file("own", ["printing_of_the_project".to_owned()]);
    let platform = toolchain_platform(&[], &[("own.nl", &own)]);
    for (path, name) in [("std/walls.nl", "printwa"), ("engine/walls.nl", "printw"), ("bindings/walls.ni", "print")] {
        shipped_write(&platform, path, &constants_file("walls", [name.to_owned()]));
    }
    let (_, items) = completed_with(&platform, "prin");
    let offered = labels(&items);
    let place = |name: &str| offered.iter().position(|label| *label == name);
    let places = ["printing_of_the_project", "println", "printwa", "printw"].map(place);
    assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{offered:?}");
    let bound = items.iter().position(|item| is_from(item, "print", "walls"));
    assert!(bound > places[3], "a binding's name stands last: {offered:?}");
    let (_, items) = completed_with(&platform, "print");
    let exact = items.iter().position(|item| is_from(item, "print", "walls"));
    assert!(
        exact.is_some() && exact < items.iter().position(|item| item["label"] == "println"),
        "the whole name stands first"
    );
}

#[test]
fn the_toolchains_names_never_hide_the_projects() {
    let own = constants_file("own", ["ZEBRA_OF_THE_PROJECT".to_owned()]);
    let platform = toolchain_platform(&[], &[("own.nl", &own)]);
    shipped_write(&platform, "std/walls.nl", &constants_file("walls", (0..300).map(|number| format!("ZE{number}"))));
    let (_, items) = completed_with(&platform, "ZE");
    from(&items, "ZEBRA_OF_THE_PROJECT", "own");
    assert_eq!(items.iter().filter(|item| item["labelDetails"]["description"] == "std/walls").count(), 99);
}

#[test]
fn scopes_leave_most_places_to_names() {
    let scope = |number: usize| {
        let name = format!("zebra_{number}");
        (format!("{name}.nl"), constants_file(&name, ["A".into()]))
    };
    let mut files: Vec<(String, String)> = (0..150).map(scope).collect();
    files.push(("own.nl".into(), constants_file("own", (0..60).map(|number| format!("zebu_{number}")))));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let (_, items) = completed_with(&toolchain_platform(&[], &files), "zeb");
    let count = |start: &str| labels(&items).iter().filter(|label| label.starts_with(start)).count();
    assert_eq!((count("zebra_"), count("zebu_")), (20, 60));
}

#[test]
fn an_imports_path_offers_the_bindings_and_the_engine() {
    let platform = toolchain_platform(SHIPPED, &[]);
    // A platform's own file of a binding is no scope by itself.
    let variant = Path::new(SESSION_STD_PATH).with_file_name("bindings").join("sdl.x86_64-windows.ni");
    platform.files.write(&variant, b"scope sdl;\n").expect("the simulated file system writes");
    let offered = |path: &str| {
        let text = ALONE.replace("scope \"std/io\"", &format!("scope \"{path}\""));
        let mut script = Script::new();
        script.open(MAIN_URI, 1, &text);
        let at = text.find(&format!("scope \"{path}")).expect("it stands") + "scope \"".len() + path.len();
        let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
        let asked = script.request("textDocument/completion", place);
        let transcript = script.run(&platform, Seed(0));
        transcript.crash_free();
        let items = transcript.result(asked)["items"].as_array().expect("a completion list").clone();
        labels(&items).into_iter().map(str::to_owned).collect::<Vec<String>>()
    };
    assert_eq!(offered("s"), ["sdl", "std/"]);
    assert_eq!(offered("en"), ["engine/"]);
    assert_eq!(offered("engine/"), ["ui", "window"]);
    let tools = Path::new(SESSION_STD_PATH).with_file_name("tools").join("shapes.nl");
    platform.files.write(&tools, b"scope shapes;\n").expect("the simulated file system writes");
    assert_eq!(offered("to"), ["tools/"], "a new folder of `lib/` is offered as the others are");
    assert_eq!(offered("tools/"), ["shapes"]);
}

/// Such an import is an error, R-021, so nothing offers it.
#[test]
fn a_scope_the_projects_root_has_too_is_not_offered() {
    let own = [
        ("sdl.nl", "scope sdl;\n\npub const SDL_Init := 1;\n"),
        ("engine/own.nl", "scope own;\n\npub const StartOptions := 1;\n"),
    ];
    let platform = toolchain_platform(SHIPPED, &own);
    for (written, name) in [("SDL_In", "SDL_Init"), ("StartOp", "StartOptions")] {
        let (_, items) = completed_with(&platform, written);
        assert!(!labels(&items).iter().any(|label| label.starts_with(name)), "{:?}", labels(&items));
    }
}

#[test]
fn an_unknown_name_of_a_binding_and_of_the_engine_is_imported_by_a_code_action() {
    let platform = toolchain_platform(SHIPPED, &[]);
    for (written, title) in [
        ("let begun := SDL_Init(32);", "import `sdl` and write `sdl.SDL_Init`"),
        ("let shown: StartOptions = 1;", "import `engine/window` and write `window.StartOptions`"),
    ] {
        let text = ALONE.replace("WRITTEN", written);
        let mut script = Script::new();
        script.open(MAIN_URI, 1, &text);
        let first = script.actions(MAIN_URI);
        let asked = script.actions(MAIN_URI);
        let transcript = script.run(&platform, Seed(0));
        transcript.crash_free();
        assert!(transcript.result(first).is_array());
        let actions = transcript.result(asked).as_array().expect("actions are an array");
        assert!(actions.iter().any(|action| action["title"] == title), "{written}: {actions:?}");
    }
}

#[test]
fn r438_the_preludes_names_need_no_import() {
    let (text, items) = completed("let shown: Stri|");
    let strings: Vec<&Value> = items.iter().filter(|item| item["label"] == "String").collect();
    assert_eq!(strings.len(), 1, "every file sees the prelude's name as it is: {:?}", labels(&items));
    assert_eq!(accepted(&text, strings[0]), text.replace("Stri", "String"));
}

#[test]
fn r438_the_first_import_stands_under_the_scope_line() {
    let text = "scope main;\n\nconst read := fn() -> u64 {\n    return sha\n};\n";
    let platform = script_platform(&[FILES, &[("main.nl", text)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, text);
    let at = text.find("sha").expect("it stands") + "sha".len();
    let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(text, at) });
    let asked = script.request("textDocument/completion", place);
    let transcript = script.run(&platform, Seed(0));
    let list = transcript.result(asked);
    assert_eq!(list["isIncomplete"], true, "a client asks again as the name grows");
    let items = list["items"].as_array().expect("a completion list");
    let middle = items.iter().find(|item| is_from(item, "shared", "middle")).expect("`middle` has the name");
    let expected = text
        .replace("scope main;", "scope main;\n\nconst middle := scope \"middle\";")
        .replace("return sha", "return middle.shared");
    assert_eq!(accepted(text, middle), expected);
}

/// `asm`, P8's, is the last part of a body to land. The checker says nothing of a name behind it, so nothing is
/// offered to import for it, neither a guess nor an error.
#[test]
fn r438_a_name_behind_a_later_phase_is_not_called_unknown() {
    let waiting = "asm(.x86_64)[out low: u32 = eax] { \"rdtsc\" }\n    return shared();";
    let text = MAIN.replace("return second;", waiting);
    let platform = script_platform(&[FILES, &[("main.nl", &text)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let asked = script.actions(MAIN_URI);
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    assert_eq!(transcript.result(asked), &json!([]));
}

#[test]
fn r438_a_taken_name_takes_its_directorys_before_it() {
    let text = MAIN.replace("LIMIT", "shapes").replace("return second;", "return sha");
    let platform = script_platform(&[FILES, &[("main.nl", &text)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let at = text.find("return sha").expect("it stands") + "return sha".len();
    let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
    let asked = script.request("textDocument/completion", place);
    let transcript = script.run(&platform, Seed(0));
    let items = transcript.result(asked)["items"].as_array().expect("a completion list");
    let inner = items.iter().find(|item| is_from(item, "shared", "inner/shapes"));
    let written = accepted(&text, inner.expect("`inner/shapes` has the name"));
    assert!(written.contains("const inner_shapes := scope \"inner/shapes\";"), "{written}");
    assert!(written.contains("return inner_shapes.shared"), "{written}");
}

#[test]
fn r438_an_unknown_name_offers_each_scope_that_has_it() {
    let text = MAIN.replace("return second;", "return shared() + alpha.alpha_make() + omega.omega_make();");
    let platform = script_platform(&[FILES, &[("main.nl", &text)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let asked = script.actions(MAIN_URI);
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let actions = transcript.result(asked).as_array().expect("actions are an array").clone();
    let fixed: Vec<String> =
        actions.iter().map(|action| edits_apply(&text, &action["edit"]["changes"][MAIN_URI])).collect();
    let through = |name: &str, path: &str, before: &str| {
        let import = format!("const {name} := scope \"{path}\";\nconst {before} :=");
        text.replace("return shared()", &format!("return {name}.shared()"))
            .replace(&format!("const {before} :="), &import)
    };
    assert_eq!(fixed, [through("shapes", "inner/shapes", "omega"), through("middle", "middle", "omega")]);
}

#[test]
fn a_name_of_a_directorys_index_is_imported_by_the_directorys_path() {
    let (text, items) = completed_among(DIRECTORY_FILES, "return panel_m|");
    let made = item(&items, "panel_make");
    assert!(is_from(made, "panel_make", "panels"), "the scope is the directory's: {made}");
    let expected = text
        .replace("return panel_m", "return panels.panel_make")
        .replace("scope \"omega\";", "scope \"omega\";\nconst panels := scope \"panels\";");
    assert_eq!(accepted(&text, made), expected);
}

#[test]
fn a_code_action_imports_a_directorys_index_by_the_directorys_path() {
    let text = MAIN.replace("return second;", "return panel_make();");
    let platform = script_platform(&[DIRECTORY_FILES, &[("main.nl", &text)]].concat());
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let asked = script.actions(MAIN_URI);
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    let actions = transcript.result(asked).as_array().expect("actions are an array").clone();
    let fixed: Vec<String> =
        actions.iter().map(|action| edits_apply(&text, &action["edit"]["changes"][MAIN_URI])).collect();
    let expected = text
        .replace("return panel_make()", "return panels.panel_make()")
        .replace("scope \"omega\";", "scope \"omega\";\nconst panels := scope \"panels\";");
    assert_eq!(fixed, [expected]);
}

#[test]
fn an_imports_path_offers_a_directory_with_an_index_and_never_the_index() {
    let offered = |path: &str| paths_offered(DIRECTORY_FILES, path);
    assert_eq!(offered("pan"), ["panels", "panels/"]);
    assert_eq!(offered("panels/"), ["buttons"]);
}

#[test]
fn r439_the_names_in_scope_come_with_the_wanted_type_first() {
    let (_, items) = completed("let third := second;\n    return |");
    let labels = labels(&items);
    let place = |label: &str| {
        labels.iter().position(|found| *found == label).unwrap_or_else(|| panic!("`{label}` is offered: {labels:?}"))
    };
    for wanted in ["second", "third", "LIMIT", "wide"] {
        for other in ["first", "narrow", "alpha", "switch"] {
            assert!(place(wanted) < place(other), "`{wanted}` gives a `u64` and `{other}` does not: {labels:?}");
        }
    }
}

/// The name the cursor stands for is then the body's last statement, which the document does not hold.
#[test]
fn an_empty_body_offers_the_names_in_scope() {
    for marked in ["|", "return second;\n};\n\nconst quiet := fn() {\n    |"] {
        let (_, items) = completed(marked);
        assert!(labels(&items).contains(&"LIMIT"), "`{marked}`: {:?}", labels(&items));
    }
}

/// Wherever the cursor stands in a padded name, the names offered are those of the joined one and take its whole place.
#[test]
fn r122_a_padded_name_is_offered_joined_and_completed_as_a_whole() {
    let padded = r"si\   z\ ed";
    let complete = |name: String| completed(&format!("let siz\\   ed: u64 = 1;\n    return {name};"));
    for at in 0..=padded.len() {
        let (before, after) = padded.split_at(at);
        let (text, items) = complete(format!("{before}|{after}"));
        let given: String = before.chars().filter(char::is_ascii_alphabetic).collect();
        let (_, expected) = complete(format!("{given}|{}", &"sized"[given.len()..]));
        assert_eq!(labels(&items), labels(&expected), "`{before}|{after}`");
        let edit = &item(&items, "sized")["textEdit"];
        let start = position(&text, text.find(padded).expect("the name stands"));
        let end = position(&text, text.find(padded).expect("the name stands") + padded.len());
        assert_eq!(edit["range"], json!({ "start": start, "end": end }), "`{before}|{after}`");
    }
}

/// Behind a `\` that no name follows yet, the place ends with the `\` or at the cursor.
#[test]
fn r122_a_name_whose_padding_is_being_written_takes_no_line_and_no_word_behind_it() {
    for (marked, expected) in [
        (r"return LI\|", "return LIMIT"),
        (r"return LI\  |", "return LIMIT"),
        (r"return LI|\  ;", "return LIMIT  ;"),
        (r"return LI\ | ;", "return LIMIT ;"),
        ("return LI\\  |\n    let other := 1;", "return LIMIT\n    let other := 1;"),
        ("return LI\\|\n    other;", "return LIMIT\n    other;"),
        (r"return LI\| + 1;", "return LIMIT + 1;"),
        (r"return LI\ | == 1 and true;", "return LIMIT == 1 and true;"),
        (r"if LI\ | and true { }", "if LIMIT and true { }"),
        (r"if L|I\  and true { }", "if LIMIT  and true { }"),
        (r"return LI\|(1);", "return LIMIT(1);"),
    ] {
        let (text, items) = completed(marked);
        let accepted = accepted(&text, item(&items, "LIMIT"));
        assert!(accepted.contains(&format!("    {expected}\n")), "`{marked}`: {accepted}");
    }
}

#[test]
fn r439_the_preludes_forms_are_offered() {
    let (_, items) = completed("|");
    for form in ["if", "for", "while"] {
        assert!(labels(&items).contains(&form), "`{form}` is offered: {:?}", labels(&items));
    }
}

#[test]
fn r439_a_later_name_is_not_in_scope() {
    let (_, items) = completed("let early := second;\n    let middle := |;\n    let late := second;\n    return late;");
    let labels = labels(&items);
    assert!(labels.contains(&"early"), "{labels:?}");
    assert!(!labels.contains(&"late") && !labels.contains(&"middle"), "{labels:?}");
}

#[test]
fn r439_a_scopes_public_names_stand_after_its_dot() {
    let (text, items) = completed("return alpha.|");
    assert_eq!(labels(&items), ["alpha_make"]);
    assert_eq!(accepted(&text, &items[0]), text.replace("return alpha.", "return alpha.alpha_make"));
}

#[test]
fn r439_an_imports_path_offers_directories_and_files() {
    let offered = |path: &str| paths_offered(FILES, path);
    assert_eq!(offered(""), ["alpha", "build", "inner/", "language/", "middle", "omega", "std/"]);
    assert_eq!(offered("inner/"), ["shapes"]);
    assert_eq!(offered("std/i"), ["io"]);
}

#[test]
fn r439_variants_arguments_and_fields_stand_where_they_go() {
    let source = "scope main;

const Shape := union { round: u64; flat; };

const Size := struct {
    width: u64;
    height: u64;
};

const draw := fn(shape: Shape, size: Size, times: u64 = 1) -> u64 {
    return 1;
};

const main := fn() -> u64 {
    return draw(WRITTEN);
};
";
    let offered = |written: &str| {
        let text = source.replace("WRITTEN", written);
        let platform = script_platform(&[("main.nl", &text)]);
        let mut script = Script::new();
        script.open(MAIN_URI, 1, &text);
        let at = text.find(&format!("draw({written}")).expect("it stands") + "draw(".len() + written.len();
        let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
        let asked = script.request("textDocument/completion", place);
        let transcript = script.run(&platform, Seed(0));
        let items = transcript.result(asked)["items"].as_array().expect("a completion list").clone();
        labels(&items).into_iter().map(str::to_owned).collect::<Vec<String>>()
    };
    assert_eq!(offered("."), ["round", "flat"]);
    assert_eq!(offered(".flat, .{ width = 1, "), ["height"]);
    assert!(offered(".flat, .{ width = 1, height = 2 }, ").contains(&"times = ".to_owned()));
}
