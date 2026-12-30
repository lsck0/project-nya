//! What the server answers about one place, R-005, R-146, R-351, through the scripted client: across files, beside
//! unsaved text, in a file that does not parse yet, and past symbolic links.

use std::path::Path;
use std::sync::Arc;

use frontend::project::Projects;
use fuzz::session::{Script, Transcript, position};
use harness::sim::{FileSystem, RealFileSystem, Seed};
use lsp::document::{Documents, Overlay};
use serde_json::{Value, json};

use crate::script_platform;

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

/// A location's file and where it starts.
fn starts(locations: &Value) -> Vec<(String, Value)> {
    let locations = locations.as_array().expect("locations");
    locations
        .iter()
        .map(|location| (location["uri"].as_str().unwrap_or_default().to_owned(), location["range"]["start"].clone()))
        .collect()
}

fn labels(items: &Value) -> Vec<(&str, &str)> {
    let items = items["items"].as_array().expect("completion items");
    items
        .iter()
        .map(|item| (item["label"].as_str().unwrap_or_default(), item["detail"].as_str().unwrap_or_default()))
        .collect()
}

#[test]
fn a_place_answers_with_its_function_and_the_declaration_in_another_file() {
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let called = byte(MAIN, "shapes.twice", "twice");
    let [hover, completion, definition, _] = script.place(MAIN_URI, MAIN, called);
    let [parameter, ..] = script.place(MAIN_URI, MAIN, byte(MAIN, "twice(box.", "box"));
    let [nothing, _, nowhere, unused] = script.place(MAIN_URI, MAIN, 0);
    let transcript = run(script);
    let hover = transcript.result(hover);
    assert_eq!(
        hover["contents"],
        json!({ "kind": "plaintext", "value": "pub const twice := fn(value: u64) -> u64\n\ndeclared at shapes.nl:8:11" })
    );
    assert_eq!(hover["range"]["start"], position(MAIN, called));
    assert_eq!(transcript.result(parameter)["contents"]["value"], "box: shapes.Box");
    let of_scope = [("Box", "type"), ("twice", "fn(value: u64) -> u64")];
    assert_eq!(labels(transcript.result(completion)), of_scope, "a scope's public names");
    let declared = &transcript.result(definition);
    assert_eq!(declared["uri"], SHAPES_URI);
    assert_eq!(declared["range"]["start"], position(SHAPES, byte(SHAPES, "twice :=", "twice")));
    for empty in [nothing, nowhere, unused] {
        assert_eq!(transcript.result(empty), &Value::Null, "no name stands on the scope line");
    }
}

#[test]
fn references_reach_the_importers_that_are_not_open_and_read_the_open_ones_as_edited() {
    let declared = byte(SHAPES, "twice :=", "twice");
    let used = "shapes.twice";
    let declaration = (SHAPES_URI.to_owned(), position(SHAPES, declared));
    let use_in = |text: &str| (MAIN_URI.to_owned(), position(text, byte(text, used, "twice")));
    let mut script = Script::new();
    script.open(SHAPES_URI, 1, SHAPES);
    let [.., closed] = script.place(SHAPES_URI, SHAPES, declared);
    let edited = MAIN.replace("scope main;\n", "scope main;\n\n\n");
    script.open(MAIN_URI, 1, &edited);
    let [.., open] = script.place(SHAPES_URI, SHAPES, declared);
    let transcript = run(script);
    assert_eq!(starts(transcript.result(closed)), [declaration.clone(), use_in(MAIN)]);
    assert_eq!(starts(transcript.result(open)), [declaration, use_in(&edited)]);
}

#[test]
fn completion_offers_the_fields_while_the_statement_is_written() {
    let fields = [("width", "u32"), ("height", "u64")];
    let statements = ["return box.", "return box.he", "let wide := box.\n    return wide;", "return shapes.twice(box."];
    for statement in statements {
        let text = MAIN.replace("return shapes.twice(box.height);", statement);
        let mut script = Script::new();
        script.open(MAIN_URI, 1, MAIN);
        script.edit(MAIN_URI, 2, MAIN, &text);
        let [_, completion, ..] = script.place(MAIN_URI, &text, byte(&text, "box.", ".") + 1);
        let transcript = run(script);
        assert_eq!(labels(transcript.result(completion)), fields, "after {statement:?}");
    }
}

/// A body with a value of a later phase, a character, answers for what stands before that and says nothing of the
/// rest; its references, which could be too few, are refused.
#[test]
fn a_body_of_a_later_phase_answers_for_what_was_checked() {
    let text = MAIN.replace("    return", "    let tall := box.height;\n    let letter := 'a';\n    return");
    let mut script = Script::new();
    script.open(MAIN_URI, 1, &text);
    let [hover, _, definition, uses] =
        script.place(MAIN_URI, &text, byte(&text, "box.height;\n    let letter", "height"));
    let [after, _, nowhere, _] = script.place(MAIN_URI, &text, byte(&text, "twice(box", "twice"));
    let transcript = run(script);
    assert_eq!(transcript.result(hover)["contents"]["value"], "height: u64\n\ndeclared at shapes.nl:5:5");
    assert_eq!(transcript.result(definition)["uri"], SHAPES_URI);
    assert_eq!(transcript.response(uses), Err("not supported yet: P3, which main.nl:5:7 needs"));
    assert_eq!((transcript.result(after), transcript.result(nowhere)), (&Value::Null, &Value::Null));
}

#[test]
fn a_document_that_is_not_open_is_refused() {
    let mut script = Script::new();
    script.open(MAIN_URI, 1, MAIN);
    let refused = script.place(SHAPES_URI, SHAPES, 0);
    let transcript = run(script);
    for id in refused {
        assert_eq!(transcript.response(id), Err(format!("`{SHAPES_URI}` is not open").as_str()));
    }
}

/// The files references read are those of `nya query references`: the walk beside unsaved texts enters no link either.
#[test]
fn a_projects_files_leave_out_symbolic_links() {
    let files = Arc::new(RealFileSystem::new());
    let project = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp_links");
    let (main, links) = (project.join("main.nl"), ["alias.nl", "loop"].map(|name| project.join(name)));
    files.write(&main, MAIN.as_bytes()).expect("the file writes");
    for (link, target) in links.iter().zip([&main, &project]) {
        std::os::unix::fs::symlink(target, link).expect("the link is made");
    }
    let overlay = Overlay::new(files.clone(), &Documents::new());
    let found = Projects::new(&overlay, Path::new("/toolchain")).sources_below(&project);
    for path in links.iter().chain([&main]) {
        files.remove_file(path).expect("the file is removed");
    }
    assert_eq!(found.expect("the project lists"), [main]);
}

#[test]
fn hover_takes_the_first_format_a_client_names() {
    for (formats, value) in [
        (json!(["markdown", "plaintext"]), "```nya\nbox: shapes.Box\n```"),
        (json!(["plaintext", "markdown"]), "box: shapes.Box"),
    ] {
        let mut script =
            Script::with_capabilities(json!({ "textDocument": { "hover": { "contentFormat": formats } } }));
        script.open(MAIN_URI, 1, MAIN);
        let [hover, ..] = script.place(MAIN_URI, MAIN, byte(MAIN, "twice(box.", "box"));
        assert_eq!(run(script).result(hover)["contents"], json!({ "kind": formats[0], "value": value }));
    }
}

const DOCUMENTED: &str = "scope main;

/// The most readings
/// a frame takes.
const LIMIT: u64 = 7;

/// A reading of one sensor.
const Reading := struct {
    /// Where it was taken.
    place: u32;
    value: u64;
};

/// Twice `value`.
const twice := fn(value: u64) -> u64 {
    return value + LIMIT;
};

const read := fn(reading: Reading) -> u64 {
    return twice(reading.value);
};
";

/// The hover's text at `inside` in the one place of `context`.
fn hovered(context: &str, inside: &str) -> String {
    hovered_in(DOCUMENTED, context, inside)
}

fn hovered_in(text: &str, context: &str, inside: &str) -> String {
    let platform = script_platform(&[("main.nl", text)]);
    let mut script = Script::new();
    script.open(MAIN_URI, 1, text);
    let [hover, ..] = script.place(MAIN_URI, text, byte(text, context, inside));
    let transcript = script.run(&platform, Seed(0));
    transcript.crash_free();
    transcript.result(hover)["contents"]["value"].as_str().expect("a hover has a text").to_owned()
}

#[test]
fn r439_hover_shows_a_declaration_with_its_text_and_place() {
    let function = hovered("return twice(", "twice");
    for part in ["const twice := fn(value: u64) -> u64", "Twice `value`.", "main.nl:15"] {
        assert!(function.contains(part), "{part:?} in {function:?}");
    }
    assert!(!function.contains("return"), "a function's body is not shown: {function:?}");
    let constant = hovered("value + LIMIT", "LIMIT");
    for part in ["const LIMIT: u64 = 7", "The most readings\na frame takes.", "value 7", "main.nl:5"] {
        assert!(constant.contains(part), "{part:?} in {constant:?}");
    }
}

#[test]
fn r439_hover_shows_a_types_size_and_a_fields_text() {
    let declared = hovered("reading: Reading", "Reading");
    for part in ["place: u32;", "A reading of one sensor.", "size 16", "alignment 8", "main.nl:8"] {
        assert!(declared.contains(part), "{part:?} in {declared:?}");
    }
    let field = hovered("    place: u32", "place");
    for part in ["place: u32", "Where it was taken.", "main.nl:10"] {
        assert!(field.contains(part), "{part:?} in {field:?}");
    }
    assert_eq!(hovered("return value +", "value"), "value: u64");
}

#[test]
fn r122_hover_shows_a_padded_name_without_its_padding() {
    let padded = DOCUMENTED
        .replace("const twice := fn(value:", "const twi\\   ce := fn(val\\ ue:")
        .replace("    place:", "    pla\\   ce:")
        .replace("const Reading", "const Read\\ ing");
    let function = hovered_in(&padded, "return twice(", "twice");
    assert!(function.contains("const twice := fn(value: u64) -> u64"), "{function:?}");
    let declared = hovered_in(&padded, "reading: Reading", "Reading");
    assert!(declared.contains("const Reading := struct {"), "{declared:?}");
    assert!(declared.contains("\n    place: u32;"), "{declared:?}");
    let field = hovered_in(&padded, "pla\\   ce: u32", "ce");
    assert!(field.contains("place: u32"), "{field:?}");
}

/// `asm`, P8's, is the last part of a body to land, and `$T` is P5's: what stands before the first answers, and what
/// stands behind it, or needs the second, is left out, neither a guess nor an error.
#[test]
fn r439_what_waits_for_a_later_phase_is_left_out() {
    let waiting = "    asm(.x86_64)[out low: u32 = eax] { \"rdtsc\" }\n    return";
    let text = MAIN.replace("    return", &format!("    let tall := box.height;\n{waiting}"));
    let ask = |text: &str, at: usize, method: &str| {
        let mut script = Script::new();
        script.open(MAIN_URI, 1, text);
        let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(text, at) });
        let asked = script.request(method, place);
        run(script).result(asked).clone()
    };
    let before = ask(&text, byte(&text, "tall := box.height", "height"), "textDocument/hover");
    assert!(before["contents"]["value"].as_str().is_some_and(|shown| shown.contains("height: u64")), "{before}");
    assert_eq!(ask(&text, byte(&text, "twice(box", "twice"), "textDocument/hover"), Value::Null);

    let fields = |context: &str| labels(&ask(&text, byte(&text, context, ".") + 1, "textDocument/completion")).len();
    assert_eq!([fields("tall := box."), fields("twice(box.")], [2, 0]);

    let generic = "const any := fn($T: type) -> u64 {\n    return 1;\n};\n";
    let text = MAIN.replace("shapes.twice(box.height)", "any(") + generic;
    assert_eq!(ask(&text, byte(&text, "any(", "(") + 1, "textDocument/signatureHelp"), Value::Null);
}

const GENERIC: &str = "scope main;

const Held := struct(T: type) {
    start: *T;
    count: u64;
};

const same := fn(value: $T) -> T {
    return value;
};

const read := fn(bytes: Slice(*u8), held: Held(u8)) -> u64 {
    let count := held.count;
    return same(count);
};
";

/// A generic type has no size of its own, its instances have; a parameter reads as its author wrote it, and a value's
/// fields have the types its arguments give them.
#[test]
fn a_generic_declaration_answers_with_its_parameters_names() {
    let ask = |text: &str, at: usize, method: &str| {
        let platform = script_platform(&[("main.nl", text)]);
        let mut script = Script::new();
        script.open(MAIN_URI, 1, text);
        let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(text, at) });
        let asked = script.request(method, place);
        let transcript = script.run(&platform, Seed(0));
        transcript.crash_free();
        transcript.result(asked).clone()
    };
    let hover = |context: &str, inside: &str| {
        let answer = ask(GENERIC, byte(GENERIC, context, inside), "textDocument/hover");
        answer["contents"]["value"].as_str().expect("a hover has a text").to_owned()
    };
    for (context, name) in [("bytes: Slice", "Slice"), ("held: Held", "Held")] {
        let shown = hover(context, name);
        assert!(shown.contains("declared at") && !shown.contains("size "), "{shown:?}");
    }
    assert!(hover("start: *T", "start").starts_with("start: *T"), "{:?}", hover("start: *T", "start"));

    let help = ask(GENERIC, byte(GENERIC, "same(count)", "(") + 1, "textDocument/signatureHelp");
    assert_eq!(help["signatures"][0]["label"], "same(value: $T) -> $T");
    let typed = GENERIC.replace("fn(value: $T) -> T", "fn(first: u8, T: type, value: T) -> T");
    let typed = typed.replace("same(count)", "same(1, u64, count)");
    let help = ask(&typed, byte(&typed, "same(1, u64", "u64"), "textDocument/signatureHelp");
    assert_eq!(help["signatures"][0]["label"], "same(first: u8, T: type, value: $T) -> $T");
    assert_eq!(help["activeParameter"], 1, "{help}");
    let members = ask(GENERIC, byte(GENERIC, "held.count", ".") + 1, "textDocument/completion");
    assert_eq!(labels(&members), [("start", "*u8"), ("count", "u64")]);
    let names = GENERIC.replace("return same(count)", "return sam");
    let names = ask(&names, byte(&names, "return sam", "sam") + 3, "textDocument/completion");
    assert!(labels(&names).contains(&("same", "fn(value: $T) -> $T")), "{names}");
}

#[test]
fn r439_signature_help_marks_the_parameter_being_written() {
    let source = "scope main;

const pick := fn(value: u32) -> u32 {
    return value;
};

const pick := fn(first: u64, second: u64) -> u64 {
    return first;
};

const read := fn() -> u64 {
    return WRITTEN
};
";
    let help = |written: &str| {
        let text = source.replace("WRITTEN", written);
        let platform = script_platform(&[("main.nl", &text)]);
        let mut script = Script::new();
        script.open(MAIN_URI, 1, &text);
        let at = byte(&text, written, written) + written.len();
        let place = json!({ "textDocument": { "uri": MAIN_URI }, "position": position(&text, at) });
        let asked = script.request("textDocument/signatureHelp", place);
        let transcript = script.run(&platform, Seed(0));
        transcript.crash_free();
        transcript.result(asked).clone()
    };
    let first = help("pick(");
    let shown = |help: &Value| -> Vec<String> {
        let signatures = help["signatures"].as_array().expect("signatures are an array").iter();
        signatures.filter_map(|signature| signature["label"].as_str().map(str::to_owned)).collect()
    };
    assert_eq!(shown(&first), ["pick(value: u32) -> u32", "pick(first: u64, second: u64) -> u64"]);
    assert_eq!((&first["activeSignature"], &first["activeParameter"]), (&json!(0), &json!(0)));
    let second = help("pick(pick(1), ");
    assert_eq!((&second["activeSignature"], &second["activeParameter"]), (&json!(1), &json!(1)));
    assert_eq!(help("pick(1)"), Value::Null, "the cursor stands behind the call");
}
