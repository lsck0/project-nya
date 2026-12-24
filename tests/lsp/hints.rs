//! The inlay hints of R-437 through the scripted client: the type behind a `let`, the names of a call's arguments, the
//! edit that writes a type, and the setting that switches each kind off.

use fuzz::session::{Script, edits_apply, position};
use harness::sim::Seed;
use serde_json::{Value, json};

use crate::script_platform;

const MAIN_URI: &str = "file:///project/main.nl";
const SHAPES_URI: &str = "file:///project/shapes.nl";
const FORMS: &str = "scope forms;

pub const Form := struct {
    sides: u32;
};
";
const PANELS: &str = "scope panels;

pub const Panel := struct {
    height: u32;
};
";
const SHAPES: &str = "scope shapes;

const forms := scope \"forms\";
const panels := scope \"panels\";

pub const Box := struct {
    width: u32;
    height: u64;
};

pub const square := fn(side: u64) -> Box {
    return .{ width = 1, height = side };
};

pub const area := fn(box: Box, scale: u64) -> u64 {
    return box.height * scale;
};

pub const grow := fn(height: u64) -> u64 {
    return height;
};

pub const skip := fn(_: u64) -> u64 {
    return 1;
};

const Hidden := struct {
    width: u32;
};

pub const form_of := fn() -> forms.Form {
    return .{ sides = 1 };
};

pub const panel_of := fn() -> panels.Panel {
    return .{ height = 1 };
};

pub const hidden_of := fn() -> Hidden {
    return .{ width = 1 };
};
";
const MAIN: &str = "scope main;

const shapes := scope \"shapes\";

const measure := fn(scale: u64) -> u64 {
    let box := shapes.square(3);
    let area := shapes.area(box, 2);
    let same := shapes.area(box, scale);
    return area + same;
};
";
const TYPE_KIND: u64 = 1;
const PARAMETER_KIND: u64 = 2;

fn whole(text: &str) -> Value {
    json!({ "start": position(text, 0), "end": position(text, text.len()) })
}

/// The hints of `range` in `text`, opened as `main.nl` by a client whose `nya.hints` are `settings`.
fn hints(text: &str, range: Value, settings: Value) -> Vec<Value> {
    let files = [("main.nl", text), ("shapes.nl", SHAPES), ("forms.nl", FORMS), ("panels/index.nl", PANELS)];
    let platform = script_platform(&files);
    let mut script = Script::new();
    script.notify("workspace/didChangeConfiguration", json!({ "settings": { "nya": { "hints": settings } } }));
    script.open(MAIN_URI, 1, text);
    let asked =
        script.request("textDocument/inlayHint", json!({ "textDocument": { "uri": MAIN_URI }, "range": range }));
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    transcript.result(asked).as_array().expect("hints are an array").clone()
}

/// A hint's text, whether its label is one string or parts.
fn label(hint: &Value) -> String {
    match &hint["label"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["value"].as_str()).collect(),
        other => panic!("a hint's label of {other}"),
    }
}

fn labels(hints: &[Value], kind: u64) -> Vec<String> {
    hints.iter().filter(|hint| hint["kind"] == kind).map(label).collect()
}

#[test]
fn r437_a_let_shows_its_type_after_its_name() {
    let hints = hints(MAIN, whole(MAIN), json!({}));
    assert_eq!(labels(&hints, TYPE_KIND), [": shapes.Box", ": u64", ": u64"]);
    let after_name = MAIN.find("box :=").expect("it stands") + "box".len();
    assert_eq!(hints[0]["position"], position(MAIN, after_name));
}

#[test]
fn r437_a_hint_leads_to_the_declaration_of_its_type() {
    let hints = hints(MAIN, whole(MAIN), json!({}));
    let parts = hints[0]["label"].as_array().expect("a type's label has parts");
    let location = parts.iter().find_map(|part| part.get("location")).expect("a part leads to `Box`");
    assert_eq!(location["uri"], SHAPES_URI);
    assert_eq!(location["range"]["start"], position(SHAPES, SHAPES.find("Box :=").expect("it stands")));
}

#[test]
fn r437_the_edits_write_the_types() {
    let hints = hints(MAIN, whole(MAIN), json!({ "arguments": false }));
    let edits: Vec<Value> =
        hints.iter().flat_map(|hint| hint["textEdits"].as_array().expect("a `let` takes its type").clone()).collect();
    let written = MAIN
        .replace("box := ", "box: shapes.Box = ")
        .replace("area := ", "area: u64 = ")
        .replace("same := ", "same: u64 = ");
    assert_eq!(edits_apply(MAIN, &json!(edits)), written);
}

#[test]
fn r437_no_hint_where_the_text_names_the_type() {
    let text = MAIN.replace("let area := shapes.area(box, 2);", "let area: u64 = shapes.area(box, 2);").replace(
        "let same := shapes.area(box, scale);",
        "let same := u64.(box.width);\n    let text := \"a\";\n    let sure := true;",
    );
    let hints = hints(&text, whole(&text), json!({}));
    assert_eq!(labels(&hints, TYPE_KIND), [": shapes.Box"]);
}

#[test]
fn r437_arguments_show_the_names_of_their_parameters() {
    let hints = hints(MAIN, whole(MAIN), json!({}));
    assert_eq!(labels(&hints, PARAMETER_KIND), ["side:", "scale:"], "`box` and `scale` say their names already");
    let first = hints.iter().find(|hint| hint["kind"] == PARAMETER_KIND).expect("an argument's hint");
    assert_eq!(first["position"], position(MAIN, MAIN.find("3);").expect("it stands")));
}

#[test]
fn r437_a_literal_of_a_named_type_has_no_hint() {
    for literal in ["shapes.Box.{ width = 1, height = 3 }", "(shapes.Box.{ width = 1, height = 3 })"] {
        let text = MAIN.replace("shapes.square(3)", literal);
        assert_eq!(labels(&hints(&text, whole(&text), json!({})), TYPE_KIND), [": u64", ": u64"], "{literal}");
    }
}

#[test]
fn r437_an_argument_that_says_its_parameter_has_no_hint() {
    let text = MAIN.replace("return area + same;", "return area + same + shapes.grow(box.height) + shapes.skip(5);");
    let shown = labels(&hints(&text, whole(&text), json!({})), PARAMETER_KIND);
    assert_eq!(shown, ["side:", "scale:"], "a member of the name says it, and `_` is no name");
}

#[test]
fn r437_an_argument_written_with_its_name_has_no_hint() {
    let text = MAIN.replace("shapes.square(3)", "shapes.square(side = 3)");
    assert_eq!(labels(&hints(&text, whole(&text), json!({})), PARAMETER_KIND), ["scale:"]);
}

#[test]
fn an_edit_imports_a_directorys_index_by_the_directorys_path() {
    let text = MAIN.replace("shapes.square(3)", "shapes.panel_of()").replace("(box, ", "(shapes.square(1), ");
    let hints = hints(&text, whole(&text), json!({ "arguments": false }));
    assert_eq!(label(&hints[0]), ": panels.Panel");
    let written = text
        .replace("box := ", "box: panels.Panel = ")
        .replace("const shapes :=", "const panels := scope \"panels\";\nconst shapes :=");
    assert_eq!(edits_apply(&text, &hints[0]["textEdits"]), written);
}

#[test]
fn r437_an_edit_brings_the_import_its_type_needs() {
    let text = MAIN.replace("shapes.square(3)", "shapes.form_of()").replace("(box, ", "(shapes.square(1), ");
    let hints = hints(&text, whole(&text), json!({ "arguments": false }));
    assert_eq!(label(&hints[0]), ": forms.Form");
    let written = text
        .replace("let box := ", "let box: forms.Form = ")
        .replace("const shapes :=", "const forms := scope \"forms\";\nconst shapes :=");
    assert_eq!(edits_apply(&text, &hints[0]["textEdits"]), written);
}

#[test]
fn r437_a_type_the_file_cannot_name_has_no_edit() {
    let text = MAIN.replace("shapes.square(3)", "shapes.hidden_of()").replace("(box, ", "(shapes.square(1), ");
    let hints = hints(&text, whole(&text), json!({ "arguments": false }));
    assert!(label(&hints[0]).ends_with("Hidden"), "the type is shown: {}", label(&hints[0]));
    assert!(hints[0].get("textEdits").is_none(), "`Hidden` is private to `shapes`");
}

/// `asm`, P8's, is the last part of a body to land: what stands before it has its hints and what stands behind it
/// none, neither a guess nor an error.
#[test]
fn r437_what_waits_for_a_later_phase_has_no_hint() {
    let text = MAIN.replace("    let area :=", "    asm(.x86_64)[out low: u32 = eax] { \"rdtsc\" }\n    let area :=");
    let shown: Vec<String> = hints(&text, whole(&text), json!({})).iter().map(label).collect();
    assert_eq!(shown, [": shapes.Box", "side:"]);
}

#[test]
fn r437_each_kind_is_switched_off_by_itself() {
    let types_alone = hints(MAIN, whole(MAIN), json!({ "arguments": false }));
    assert_eq!((labels(&types_alone, TYPE_KIND).len(), labels(&types_alone, PARAMETER_KIND).len()), (3, 0));
    let arguments_alone = hints(MAIN, whole(MAIN), json!({ "types": false }));
    assert_eq!((labels(&arguments_alone, TYPE_KIND).len(), labels(&arguments_alone, PARAMETER_KIND).len()), (0, 2));
}

#[test]
fn r437_only_the_asked_range_is_answered() {
    let start = MAIN.find("    let area").expect("it stands");
    let end = MAIN.find("    let same").expect("it stands");
    let range = json!({ "start": position(MAIN, start), "end": position(MAIN, end) });
    let hints: Vec<String> = hints(MAIN, range, json!({})).iter().map(label).collect();
    assert_eq!(hints, [": u64", "scale:"]);
}

#[test]
fn r437_patterns_and_loops_show_the_types_of_their_names() {
    let text = "scope main;

const Reading := union { value: u64; missing; };

const total := fn(reading: Reading, count: u32) -> u64 {
    for index in 0..count {
        index;
    }
    return switch reading {
        case .value(found) { found }
        case .missing { 0 }
    };
};
";
    let hints = hints(text, whole(text), json!({}));
    assert_eq!(labels(&hints, TYPE_KIND), [": u32", ": u64"]);
    assert!(hints.iter().all(|hint| hint.get("textEdits").is_none()), "neither name takes a written type");
}

/// The hint of a generic type leads to its declaration, and a type that only `meta` spells is shown and never written.
#[test]
fn r437_a_hint_of_a_generic_type_leads_to_its_declaration() {
    let text = "scope main;\n\nconst Held := struct(T: type) {\n    start: T;\n};\n\n\
        const read := fn(held: Held(u8), array: Array(u8, 4)) {\n    let kept := held;\n    let items := array.items;\n};\n";
    let shown = hints(text, whole(text), Value::Null);
    assert_eq!(labels(&shown, TYPE_KIND), [": Held(u8)", ": meta.storage(u8, 4)"]);
    let leads = |hint: &Value| {
        let parts = hint["label"].as_array().expect("a type's label is parts").iter();
        parts.filter_map(|part| part["location"]["range"]["start"]["line"].as_u64()).collect::<Vec<_>>()
    };
    assert_eq!(leads(&shown[0]), [2]);
    assert!(shown[0]["textEdits"].is_array(), "{}", shown[0]);
    assert!(shown[1]["textEdits"].is_null(), "{}", shown[1]);
}
