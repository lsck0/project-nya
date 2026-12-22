//! P2's gate for the language server, R-005, its completion after `value.`, R-146, its agreement with `nya query` and
//! the database it publishes for `nya query` to attach to, R-351, in process over seeded simulated sessions and over a
//! real `nya lsp`, and a query's `stale` answer, R-340.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness::jobs::{Executor, ThreadExecutor};
use harness::sim::{Faults, Platform, ProcessCommand, Seed, SeededTest, seeded_run};
use lsp_server::{Connection, Message, Notification, Request};
use serde_json::{Value, json};

use crate::{
    INITIALIZE_ID, ROOT_URI, SOURCE_PATH, SOURCE_URI, Session, check_diagnostics, cli_events, edits_apply,
    platform_with_std, platform_with_std_faulted, position, position_json, range_start,
};

/// A user type with a user operator, `Price.(_ + _)`, a function used twice and a local of the user type.
const PRICES: &str = "scope main;

pub const Price := struct {
    cents: u64;
};

pub const Price.(_ + _) := fn(left: Price, right: Price) -> Price {
    return .{ cents = left.cents + right.cents };
};

pub const origin := fn() -> Price {
    return .{ cents = 0 };
};

pub const doubled := fn() -> u64 {
    let total := origin() + origin();
    return total.cents;
};
";
const BROKEN: &str = "scope main;

pub const broken := fn() -> u64 {
    return true;
};
";
const CLEAN: &str = "scope main;

pub const broken := fn() -> u64 {
    return 1;
};
";
const UNFORMATTED: &str = "scope main;

pub const sum := fn() -> u64 {
  return 1+2;
};
";
const FORMATTED: &str = "scope main;

pub const sum := fn() -> u64 {
    return 1 + 2;
};
";
/// Fields, value and pointer receivers, an associated function, a batch attached to `Slice` and a `distinct` that
/// inherits `Entity`'s attachments and attaches one of its own.
const ENTITIES: &str = "scope main;

pub const Entity := struct {
    health: u32;
    armor: u32;
};

pub const Entity.damage := fn(entity: *mut Entity, amount: u32) {
    entity.health = entity.health - amount;
};

pub const Entity.is_alive := fn(entity: *Entity) -> b8 {
    return entity.health > 0;
};

pub const Entity.spawn := fn(health: u32) -> Entity {
    return .{ health, armor = 0 };
};

pub const Slice.heal := fn(entities: Slice(*mut Entity), amount: u32) {};

pub const Guard := distinct Entity;

pub const Guard.patrol := fn(guard: *Guard) -> u32 {
    return 1;
};

pub const probe := fn(entity: *mut Entity, entities: Slice(*mut Entity), guard: *mut Guard) -> b8 {
    entity.damage(1);
    entities.heal(1);
    return guard.is_alive();
};
";
const SEVERITY_ERROR: u64 = 1;
const SEVERITY_WARNING: u64 = 2;

/// One diagnostic as the LSP sees it: start, end, severity and message.
type DiagnosticKey = ((u32, u32), (u32, u32), u64, String);

fn lsp_diagnostic_key(diagnostic: &Value) -> DiagnosticKey {
    let end = &diagnostic["range"]["end"];
    let end = (
        u32::try_from(end["line"].as_u64().expect("an end line")).expect("fits u32"),
        u32::try_from(end["character"].as_u64().expect("an end character")).expect("fits u32"),
    );
    let severity = diagnostic["severity"].as_u64().expect("a published diagnostic has a severity");
    let message = diagnostic["message"].as_str().expect("a published diagnostic has a message").to_owned();
    (range_start(&diagnostic["range"]), end, severity, message)
}

/// A `nya check` diagnostic event as the LSP must publish it: its primary span 0-based, its severity's number.
fn check_diagnostic_key(diagnostic: &Value) -> DiagnosticKey {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic has spans");
    let primary = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
    let zero_based = |field: &str| {
        u32::try_from(primary[field].as_u64().expect("a span position") - 1).expect("a span position fits u32")
    };
    let severity = match diagnostic["severity"].as_str() {
        Some("error") => SEVERITY_ERROR,
        Some("warning") => SEVERITY_WARNING,
        other => panic!("a diagnostic severity of {other:?}"),
    };
    let message = diagnostic["message"].as_str().expect("a diagnostic has a message").to_owned();
    ((zero_based("line"), zero_based("column")), (zero_based("end_line"), zero_based("end_column")), severity, message)
}

/// The published diagnostics equal `nya check`'s for the same text, compared as sorted sets.
fn diagnostics_assert_equal(published: &[Value], checked: &[Value]) {
    let mut published: Vec<DiagnosticKey> = published.iter().map(lsp_diagnostic_key).collect();
    let mut checked: Vec<DiagnosticKey> = checked.iter().map(check_diagnostic_key).collect();
    published.sort();
    checked.sort();
    assert_eq!(published, checked, "the server publishes nya check's diagnostics");
}

/// The labels of a completion answer in the order an editor shows them: by `sortText`, else by position.
fn completion_labels(result: &Value) -> Vec<String> {
    let items = match result {
        Value::Array(items) => items.clone(),
        Value::Object(list) => list["items"].as_array().expect("a completion list has items").clone(),
        other => panic!("a completion answer of {other}"),
    };
    let mut keyed: Vec<(String, usize, String)> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let label = item["label"].as_str().expect("a completion item has a label").to_owned();
            let sort = item["sortText"].as_str().map_or_else(String::new, str::to_owned);
            (sort, index, label)
        })
        .collect();
    keyed.sort();
    keyed.into_iter().map(|(_, _, label)| label).collect()
}

fn index_of(labels: &[String], label: &str) -> usize {
    labels.iter().position(|candidate| candidate == label).unwrap_or_else(|| panic!("`{label}` is offered: {labels:?}"))
}

/// Every `(uri, range)` a definition or references answer names: `Location`, `Location[]` or `LocationLink[]`.
fn locations(result: &Value) -> Vec<(String, Value)> {
    let items = match result {
        Value::Array(items) => items.clone(),
        Value::Object(_) => vec![result.clone()],
        other => panic!("a location answer of {other}"),
    };
    items
        .iter()
        .map(|item| match item.get("targetUri") {
            Some(uri) => (uri.as_str().expect("a link's uri").to_owned(), item["targetSelectionRange"].clone()),
            None => (item["uri"].as_str().expect("a location's uri").to_owned(), item["range"].clone()),
        })
        .collect()
}

/// Puts `text` at `SOURCE_PATH` on the simulated disk, so a test can make the disk disagree with the open buffer and
/// only the buffer's text can give the published diagnostics.
fn source_write(platform: &Platform, text: &str) {
    platform.files.write(Path::new(SOURCE_PATH), text.as_bytes()).expect("the simulated file system writes");
}

fn session_on(text: &str) -> Session {
    let mut session = Session::start();
    session.open(SOURCE_URI, text);
    session
}

#[test]
fn r005_diagnostics_published_on_open_equal_check() {
    let platform = platform_with_std(Seed(0));
    let checked = check_diagnostics(&platform, BROKEN);
    assert_eq!(checked.len(), 1, "`return true` from a u64 function is one error: {checked:?}");
    source_write(&platform, CLEAN);
    let transcript = session_on(BROKEN).run(&platform);
    diagnostics_assert_equal(&transcript.diagnostics_last(SOURCE_URI), &checked);
}

#[test]
fn r005_diagnostics_published_on_change() {
    let platform = platform_with_std(Seed(0));
    source_write(&platform, BROKEN);
    let mut session = session_on(BROKEN);
    session.change(SOURCE_URI, 2, CLEAN);
    let transcript = session.run(&platform);
    assert_eq!(transcript.diagnostics_last(SOURCE_URI), Vec::<Value>::new(), "the fixed buffer clears the error");

    let checked = check_diagnostics(&platform, BROKEN);
    assert_eq!(checked.len(), 1, "`return true` from a u64 function is one error: {checked:?}");
    source_write(&platform, CLEAN);
    let mut session = session_on(CLEAN);
    session.change(SOURCE_URI, 2, BROKEN);
    let transcript = session.run(&platform);
    diagnostics_assert_equal(&transcript.diagnostics_last(SOURCE_URI), &checked);
}

#[test]
fn r005_formatting_edits_give_nya_formats_text() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(UNFORMATTED);
    let options = json!({ "tabSize": 4, "insertSpaces": true });
    let id = session
        .request("textDocument/formatting", json!({ "textDocument": { "uri": SOURCE_URI }, "options": options }));
    let transcript = session.run(&platform);
    let edits = transcript.result(id).as_array().expect("formatting answers edits").clone();
    assert_eq!(edits_apply(UNFORMATTED, &edits), FORMATTED, "four spaces and a spaced infix operator, R-004");
}

#[test]
fn r005_document_symbols_name_each_declaration() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(PRICES);
    let id = session.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": SOURCE_URI } }));
    let transcript = session.run(&platform);
    let symbols = symbols_flatten(transcript.result(id));
    let line_of = |needle: &str| position(PRICES, needle, 0, 0).0;
    // The operator's name is the server's to spell, `Price.(_ + _)` or `+`, so it is keyed by its `+`; the field
    // `cents` is a child a hierarchical answer may carry.
    let cents = ("cents".to_owned(), line_of("cents: u64"));
    let mut named: Vec<(String, u32)> = symbols
        .iter()
        .map(|(name, line)| (if name.contains('+') { "+".to_owned() } else { name.clone() }, *line))
        .filter(|symbol| *symbol != cents)
        .collect();
    named.sort();
    let mut expected: Vec<(String, u32)> = [
        ("Price", line_of("Price :=")),
        ("+", line_of("Price.(_ + _) :=")),
        ("origin", line_of("origin :=")),
        ("doubled", line_of("doubled :=")),
    ]
    .into_iter()
    .map(|(name, line)| (name.to_owned(), line))
    .collect();
    expected.sort();
    assert_eq!(
        named, expected,
        "each declaration once on its line, the operator's included, `cents` aside: {symbols:?}"
    );
}

/// Every symbol of a document symbol answer with its 0-based line: `SymbolInformation[]`, or `DocumentSymbol[]` with
/// its `children` flattened, a `DocumentSymbol` placed by its `selectionRange`.
fn symbols_flatten(result: &Value) -> Vec<(String, u32)> {
    let mut pending: Vec<&Value> = result.as_array().expect("document symbols are an array").iter().collect();
    let mut symbols = Vec::new();
    while let Some(symbol) = pending.pop() {
        let name = symbol["name"].as_str().expect("a symbol has a name").to_owned();
        let range = symbol.get("selectionRange").unwrap_or(&symbol["location"]["range"]);
        symbols.push((name, range_start(range).0));
        if let Some(children) = symbol.get("children").and_then(Value::as_array) {
            pending.extend(children);
        }
    }
    symbols
}

#[test]
fn r005_hover_shows_the_checked_type() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(PRICES);
    let id = session.at("textDocument/hover", SOURCE_URI, position(PRICES, "total.cents", 0, 0), json!({}));
    let transcript = session.run(&platform);
    let contents = transcript.result(id)["contents"].to_string();
    assert!(contents.contains("Price"), "the hover on `total` shows its type, `Price`: {contents}");
}

#[test]
fn r005_completion_after_a_dot_offers_the_fields() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(PRICES);
    let id = session.at("textDocument/completion", SOURCE_URI, position(PRICES, "total.cents", 0, 6), json!({}));
    let transcript = session.run(&platform);
    let labels = completion_labels(transcript.result(id));
    index_of(&labels, "cents");
}

#[test]
fn r005_definition_and_references_find_the_declaration_and_every_use() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(PRICES);
    let first_use = position(PRICES, "origin()", 0, 0);
    let definition = session.at("textDocument/definition", SOURCE_URI, first_use, json!({}));
    let references = session.at(
        "textDocument/references",
        SOURCE_URI,
        first_use,
        json!({ "context": { "includeDeclaration": false } }),
    );
    let transcript = session.run(&platform);
    let found = locations(transcript.result(definition));
    assert_eq!(found.len(), 1, "one declaration of `origin`: {found:?}");
    assert_eq!(found[0].0, SOURCE_URI);
    assert_eq!(range_start(&found[0].1), position(PRICES, "origin :=", 0, 0), "the definition starts at the name");
    let uses: BTreeSet<(String, (u32, u32))> =
        locations(transcript.result(references)).iter().map(|(uri, range)| (uri.clone(), range_start(range))).collect();
    let expected: BTreeSet<(String, (u32, u32))> = [0, 1]
        .into_iter()
        .map(|occurrence| (SOURCE_URI.to_owned(), position(PRICES, "origin()", occurrence, 0)))
        .collect();
    assert_eq!(uses, expected, "both uses of `origin`, without its declaration");
}

#[test]
fn r005_rename_rewrites_the_declaration_and_every_use() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(PRICES);
    let id = session.at(
        "textDocument/rename",
        SOURCE_URI,
        position(PRICES, "origin :=", 0, 0),
        json!({ "newName": "start" }),
    );
    let transcript = session.run(&platform);
    let workspace_edit = transcript.result(id);
    let edits: Vec<Value> = match workspace_edit.get("documentChanges") {
        Some(changes) => changes
            .as_array()
            .expect("document changes are an array")
            .iter()
            .filter(|change| change["textDocument"]["uri"] == SOURCE_URI)
            .flat_map(|change| change["edits"].as_array().expect("a document change has edits").clone())
            .collect(),
        None => workspace_edit["changes"][SOURCE_URI].as_array().expect("the edits of the open file").clone(),
    };
    assert_eq!(edits_apply(PRICES, &edits), PRICES.replace("origin", "start"), "every `origin` becomes `start`");
}

#[test]
fn r005_semantic_tokens_mark_user_operators() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(PRICES);
    let id = session.request("textDocument/semanticTokens/full", json!({ "textDocument": { "uri": SOURCE_URI } }));
    let transcript = session.run(&platform);
    let legend = &transcript.result(INITIALIZE_ID)["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"];
    let token_types: Vec<&str> =
        legend.as_array().expect("the server's legend lists token types").iter().filter_map(Value::as_str).collect();
    let data: Vec<u64> = transcript.result(id)["data"]
        .as_array()
        .expect("semantic tokens carry data")
        .iter()
        .map(|number| number.as_u64().expect("token data are numbers"))
        .collect();
    assert_eq!(data.len() % 5, 0, "tokens come in fives");
    let mut line = 0;
    let mut character = 0;
    let mut tokens = Vec::new();
    for token in data.chunks(5) {
        if token[0] > 0 {
            character = 0;
        }
        line += token[0];
        character += token[1];
        let kind = usize::try_from(token[3]).expect("a token type index fits usize");
        tokens.push(((line, character), token[2], token_types[kind]));
    }
    let (plus_line, plus_character) = position(PRICES, "() + origin", 0, 3);
    let plus = tokens
        .iter()
        .find(|token| token.0 == (u64::from(plus_line), u64::from(plus_character)))
        .unwrap_or_else(|| panic!("the user operator `+` of `Price.(_ + _)` has a token: {tokens:?}"));
    assert_eq!((plus.1, plus.2), (1, "operator"), "one character, an operator token");
}

#[test]
fn r146_completion_after_a_dot_lists_fields_then_attached_functions() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(ENTITIES);
    let id = session.at("textDocument/completion", SOURCE_URI, position(ENTITIES, "entity.damage(1)", 0, 7), json!({}));
    let transcript = session.run(&platform);
    let labels = completion_labels(transcript.result(id));
    let last_field = index_of(&labels, "health").max(index_of(&labels, "armor"));
    let first_function = index_of(&labels, "damage").min(index_of(&labels, "is_alive"));
    assert!(last_field < first_function, "the fields come before the attached functions: {labels:?}");
    for absent in ["spawn", "heal", "patrol"] {
        assert!(!labels.iter().any(|label| label == absent), "`{absent}` takes no `Entity` receiver: {labels:?}");
    }
}

#[test]
fn r146_completion_offers_batch_and_inherited_attachments() {
    let platform = platform_with_std(Seed(0));
    let mut session = session_on(ENTITIES);
    let batch =
        session.at("textDocument/completion", SOURCE_URI, position(ENTITIES, "entities.heal(1)", 0, 9), json!({}));
    let guard =
        session.at("textDocument/completion", SOURCE_URI, position(ENTITIES, "guard.is_alive()", 0, 6), json!({}));
    let transcript = session.run(&platform);
    let labels = completion_labels(transcript.result(batch));
    index_of(&labels, "heal");
    for absent in ["damage", "is_alive", "spawn"] {
        assert!(!labels.iter().any(|label| label == absent), "a `Slice` finds only `Slice`'s `{absent}`: {labels:?}");
    }
    // R-033 gives a distinct type its base's attached functions; whether it also offers the base's fields is not
    // decided, so only the attachments are asserted.
    let labels = completion_labels(transcript.result(guard));
    for inherited in ["damage", "is_alive"] {
        index_of(&labels, inherited);
    }
    index_of(&labels, "patrol");
    for absent in ["spawn", "heal"] {
        assert!(!labels.iter().any(|label| label == absent), "`{absent}` takes no `Guard` receiver: {labels:?}");
    }
}

/// The answer of `nya query <words>`: every event but the summary.
fn query_answer(platform: &Platform, words: &[&str]) -> Vec<Value> {
    query_run(platform, words).0
}

/// Every value an answer holds, depth first.
fn values(answer: &[Value]) -> Vec<&Value> {
    let mut pending: Vec<&Value> = answer.iter().collect();
    let mut found = Vec::new();
    while let Some(value) = pending.pop() {
        found.push(value);
        match value {
            Value::Object(fields) => pending.extend(fields.values()),
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    found
}

/// The spans of `SOURCE_PATH` an answer holds, as 1-based lines and columns.
fn query_spans(answer: &[Value]) -> BTreeSet<(u64, u64)> {
    values(answer)
        .into_iter()
        .filter(|value| value["file"].as_str().is_some_and(|file| file.ends_with("main.nl")))
        .filter_map(|span| Some((span["line"].as_u64()?, span["column"].as_u64()?)))
        .collect()
}

fn one_based((line, character): (u32, u32)) -> (u64, u64) {
    (u64::from(line) + 1, u64::from(character) + 1)
}

fn at(location: (u32, u32)) -> String {
    let (line, column) = one_based(location);
    format!("{SOURCE_PATH}:{line}:{column}")
}

/// The stable symbols `nya query` names, R-025, for `total`'s type and for `origin`, and the type's name as `PRICES`
/// writes it.
const TOTAL_TYPE: &str = "main.Price";
const TOTAL_TYPE_NAME: &str = "Price";
const ORIGIN: &str = "main.origin() -> main.Price";
/// A `symbols` pattern that matches the one declaration `origin` and no other name of `PRICES`.
const SYMBOL_PATTERN: &str = "origin";

/// The 1-based lines of the document symbols named `name`, the server's answer to `textDocument/documentSymbol`.
fn document_symbol_lines(result: &Value, name: &str) -> BTreeSet<u64> {
    symbols_flatten(result)
        .into_iter()
        .filter(|(symbol, _)| symbol == name)
        .map(|(_, line)| u64::from(line) + 1)
        .collect()
}

#[test]
fn r351_query_answers_equal_the_language_servers() {
    let platform = platform_with_std(Seed(0));
    source_write(&platform, PRICES);
    let first_use = position(PRICES, "origin()", 0, 0);
    let total = position(PRICES, "total.cents", 0, 0);
    let mut session = session_on(PRICES);
    let definition = session.at("textDocument/definition", SOURCE_URI, first_use, json!({}));
    let references = session.at(
        "textDocument/references",
        SOURCE_URI,
        first_use,
        json!({ "context": { "includeDeclaration": false } }),
    );
    let hover = session.at("textDocument/hover", SOURCE_URI, total, json!({}));
    let symbols = session.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": SOURCE_URI } }));
    let transcript = session.run(&platform);

    let answer = query_answer(&platform, &["query", "type", "-at", &at(total)]);
    let types: BTreeSet<&str> = values(&answer).into_iter().filter_map(Value::as_str).collect();
    assert!(types.contains(TOTAL_TYPE), "nya query type names `total`'s type, `{TOTAL_TYPE}`: {answer:?}");
    let hovered = transcript.result(hover)["contents"].to_string();
    assert!(hovered.contains(TOTAL_TYPE_NAME), "the hover shows the type nya query names: {hovered}");

    let served = locations(transcript.result(definition));
    assert_eq!(served.len(), 1, "one declaration of `origin`: {served:?}");
    let mut queried = query_spans(&query_answer(&platform, &["query", "definition", "-at", &at(first_use)]));
    queried.remove(&one_based(first_use));
    let served: BTreeSet<(u64, u64)> = [one_based(range_start(&served[0].1))].into_iter().collect();
    assert_eq!(queried, served, "nya query's definition span, the `-at` use aside, is the server's");

    let declaration_line = one_based(position(PRICES, "origin :=", 0, 0)).0;
    let queried: BTreeSet<(u64, u64)> = query_spans(&query_answer(&platform, &["query", "references", ORIGIN]))
        .into_iter()
        .filter(|span| span.0 != declaration_line)
        .collect();
    let served: BTreeSet<(u64, u64)> =
        locations(transcript.result(references)).iter().map(|(_, range)| one_based(range_start(range))).collect();
    assert_eq!(queried, served, "nya query's references are the server's");

    let answer = query_answer(&platform, &["query", "symbols", SYMBOL_PATTERN]);
    assert!(
        values(&answer).iter().any(|value| value.as_str() == Some(ORIGIN)),
        "`{SYMBOL_PATTERN}` finds `{ORIGIN}`: {answer:?}"
    );
    let queried: BTreeSet<u64> = query_spans(&answer).into_iter().map(|(line, _)| line).collect();
    let served = document_symbol_lines(transcript.result(symbols), SYMBOL_PATTERN);
    assert_eq!(served, [declaration_line].into_iter().collect(), "the server's symbol `origin` is on its line");
    assert_eq!(queried, served, "nya query symbols places `origin` where the server's document symbols do");
}

/// Frames each message as the protocol's stdio transport does: a `Content-Length` header, a blank line, the body.
fn stdio_frame(messages: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for message in messages {
        let body = message.to_string();
        bytes.extend_from_slice(format!("Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
    }
    bytes
}

/// The bodies of the framed messages in `bytes`.
fn stdio_unframe(mut bytes: &[u8]) -> Vec<Value> {
    let mut messages = Vec::new();
    while !bytes.is_empty() {
        let header_end =
            bytes.windows(4).position(|window| window == b"\r\n\r\n").expect("a header ends in a blank line");
        let header = std::str::from_utf8(&bytes[..header_end]).expect("a header is ASCII");
        let length: usize = header
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .expect("a header names its length")
            .parse()
            .expect("a length is a number");
        let body = &bytes[header_end + 4..header_end + 4 + length];
        messages.push(serde_json::from_slice(body).expect("a body is JSON"));
        bytes = &bytes[header_end + 4 + length..];
    }
    messages
}

/// What R-005 names the server for, each a capability its `initialize` answer announces.
const CAPABILITIES: &[&str] = &[
    "textDocumentSync",
    "documentFormattingProvider",
    "documentSymbolProvider",
    "hoverProvider",
    "completionProvider",
    "definitionProvider",
    "referencesProvider",
    "renameProvider",
    "semanticTokensProvider",
];

#[test]
fn r005_nya_lsp_serves_the_protocol_over_stdio() {
    let platform = Platform::real();
    let nya = platform.environment.variable("NYA_BIN").expect("./ci builds nya into NYA_BIN");
    let input = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp_stdio").join("input");
    let initialize = json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": { "processId": null, "rootUri": null, "capabilities": {} },
    });
    let script = [
        initialize,
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "shutdown" }),
        json!({ "jsonrpc": "2.0", "method": "exit" }),
    ];
    platform.files.write(&input, &stdio_frame(&script)).expect("the script is written");
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: "sh".into(),
            arguments: vec![
                "-c".to_owned(),
                "exec \"$0\" lsp < \"$1\"".to_owned(),
                nya,
                input.to_string_lossy().into_owned(),
            ],
            directory: None,
            environment: Vec::new(),
        })
        .expect("nya lsp runs");
    platform.files.remove_file(&input).expect("the script is removed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(0), "nya lsp exits 0 after shutdown and exit, R-337: {stderr}");
    let responses: Vec<Value> =
        stdio_unframe(&output.stdout).into_iter().filter(|message| message.get("id").is_some()).collect();
    assert_eq!(responses.len(), 2, "one answer to initialize and one to shutdown: {responses:?}");
    assert_eq!((&responses[0]["id"], &responses[1]["id"]), (&json!(0), &json!(1)), "answered in order");
    let capabilities = &responses[0]["result"]["capabilities"];
    for capability in CAPABILITIES {
        let announced = &capabilities[*capability];
        assert!(!announced.is_null() && *announced != false, "initialize announces `{capability}`: {capabilities}");
    }
    assert_eq!(responses[1]["result"], Value::Null, "shutdown answers null: {}", responses[1]);
    assert!(responses[1].get("error").is_none(), "shutdown succeeds: {}", responses[1]);
}

/// `PRICES` with an unfinished declaration after it, so the file does not parse and every position before the break is
/// that of `PRICES`.
const UNPARSED_SUFFIX: &str = "\npub const unfinished := fn(\n";

/// Drives a real `nya lsp` in `$1` through the fifo `input` while it runs: it opens `main.nl` from `open.frames`, waits
/// for the answer to request 1 and for a socket under `out/database/`, prints its path and mode, and runs
/// `nya query type -at $2`; then saves `unparsed.nl` over `main.nl`, sends `break.frames`, waits for the answer to
/// request 2, and runs `nya query type -at $2` and `nya query definition -at $3`; then sends `close.frames` and prints
/// the server's exit code. Each section starts with a `== <name>` line, each query's output ends with `code <n>`. It
/// waits 30 s at most for each step, stops the server and removes `$1` on every exit.
const ATTACHED_SCRIPT: &str = r#"nya=$0 dir=$1 type_at=$2 definition_at=$3 server=
trap 'if [ -n "$server" ]; then kill "$server" 2>/dev/null; fi; rm -rf "$dir"' EXIT
trap '' PIPE
cd "$dir" || exit 92
mkfifo input || exit 93
"$nya" lsp < input > lsp.out 2> lsp.err &
server=$!
exec 3> input
wait_for() {
    tries=0
    until eval "$1"; do
        kill -0 "$server" 2>/dev/null || { echo "== gone"; cat lsp.err; exit 90; }
        tries=$((tries + 1))
        [ "$tries" -lt 300 ] || { echo "== timeout $1"; exit 91; }
        sleep 0.1
    done
}
query() { echo "== $1"; shift; "$nya" query "$@" -format json; echo "code $?"; }
cat open.frames >&3
wait_for 'grep -q "\"id\":1[,}]" lsp.out'
wait_for '[ -n "$(find out/database -type s 2>/dev/null)" ]'
socket=$(find out/database -type s | head -n 1)
echo "== socket"
echo "$socket"
stat -c %a "$socket"
query warm type -at "$type_at"
cat unparsed.nl > main.nl
cat break.frames >&3
wait_for 'grep -q "\"id\":2[,}]" lsp.out'
query stale type -at "$type_at"
query stale_definition definition -at "$definition_at"
cat close.frames >&3
exec 3>&-
status=0
wait "$server" || status=$?
server=
echo "== exit"
echo "$status"
"#;

/// The sections `ATTACHED_SCRIPT` printed, by name, each its lines.
fn sections(output: &str) -> BTreeMap<String, Vec<String>> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current = String::new();
    for line in output.lines() {
        if let Some(name) = line.strip_prefix("== ") {
            current = name.to_owned();
            found.insert(current.clone(), Vec::new());
        } else {
            found.entry(current.clone()).or_default().push(line.to_owned());
        }
    }
    found
}

/// A query section's events, after checking that it exited 0 and ended in its summary.
fn query_section(found: &BTreeMap<String, Vec<String>>, name: &str) -> (Vec<Value>, Value) {
    let lines = found.get(name).unwrap_or_else(|| panic!("the script reached `{name}`: {found:?}"));
    let (code, events) = lines.split_last().expect("a query section ends in its code");
    assert_eq!(code, "code 0", "nya query answers in `{name}`: {lines:?}");
    let mut events: Vec<Value> = events
        .iter()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("a JSON line in `{name}`: {line}")))
        .collect();
    let summary = events.pop().expect("a query writes its summary");
    assert_eq!((summary["event"].as_str(), summary["command"].as_str()), (Some("summary"), Some("query")));
    (events, summary)
}

/// The words of `summary` that say how `nya query` ran, R-351: `attached` to a server's database or `cold`. R-336 names
/// no field for it, so every string value of the summary is read.
fn database_modes(summary: &Value) -> Vec<&str> {
    values(std::slice::from_ref(summary))
        .into_iter()
        .filter_map(Value::as_str)
        .filter(|text| *text == "attached" || *text == "cold")
        .collect()
}

/// Whether a run's events flag its answer `stale`, R-340: a `stale` member that is true, or the word as a value. R-336
/// names no field for it.
fn stale_flagged(events: &[Value]) -> bool {
    values(events)
        .into_iter()
        .any(|value| value.get("stale") == Some(&Value::Bool(true)) || value.as_str() == Some("stale"))
}

/// Runs `ATTACHED_SCRIPT` over `PRICES` in `name` under the target's temporary directory and returns its sections.
fn attached_run(name: &str) -> BTreeMap<String, Vec<String>> {
    let platform = Platform::real();
    let nya = platform.environment.variable("NYA_BIN").expect("./ci builds nya into NYA_BIN");
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let source = directory.join("main.nl");
    let uri = format!("file://{}", source.display());
    let root = format!("file://{}", directory.display());
    let write = |name: &str, bytes: &[u8]| platform.files.write(&directory.join(name), bytes).expect("written");
    let notification = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "method": method, "params": params });
    let request = |id: i32, method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    let total = position(PRICES, "total.cents", 0, 0);
    let first_use = position(PRICES, "origin()", 0, 0);
    let unparsed = format!("{PRICES}{UNPARSED_SUFFIX}");
    let initialize = json!({
        "processId": null, "rootUri": root, "capabilities": {},
        "workspaceFolders": [{ "uri": root, "name": "project" }],
    });
    write("main.nl", PRICES.as_bytes());
    write("unparsed.nl", unparsed.as_bytes());
    write(
        "open.frames",
        &stdio_frame(&[
            request(0, "initialize", initialize),
            notification("initialized", json!({})),
            notification(
                "textDocument/didOpen",
                json!({ "textDocument": { "uri": uri, "languageId": "nya", "version": 1, "text": PRICES } }),
            ),
            request(
                1,
                "textDocument/hover",
                json!({ "textDocument": { "uri": uri }, "position": position_json(total) }),
            ),
        ]),
    );
    write(
        "break.frames",
        &stdio_frame(&[
            notification(
                "textDocument/didChange",
                json!({ "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": unparsed }] }),
            ),
            request(2, "textDocument/documentSymbol", json!({ "textDocument": { "uri": uri } })),
        ]),
    );
    write("close.frames", &stdio_frame(&[request(3, "shutdown", Value::Null), notification("exit", Value::Null)]));
    let location = |(line, column): (u64, u64)| format!("{}:{line}:{column}", source.display());
    let output = platform
        .processes
        .run(&ProcessCommand {
            program: "sh".into(),
            arguments: vec![
                "-c".to_owned(),
                ATTACHED_SCRIPT.to_owned(),
                nya,
                directory.to_string_lossy().into_owned(),
                location(one_based(total)),
                location(one_based(first_use)),
            ],
            directory: None,
            environment: Vec::new(),
        })
        .expect("the script runs");
    let found = sections(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(output.code, Some(0), "the script runs to its end: {found:?}");
    assert_eq!(found.get("exit"), Some(&vec!["0".to_owned()]), "nya lsp exits 0 after shutdown and exit, R-337");
    found
}

#[test]
fn r351_query_attaches_to_a_running_servers_owner_only_database() {
    let found = attached_run("lsp_attached");

    let socket = found.get("socket").unwrap_or_else(|| panic!("the server published a socket: {found:?}"));
    assert!(socket[0].starts_with("out/database/"), "the socket is under out/database/: {socket:?}");
    assert_eq!(socket[1], "600", "the socket is owner-only, R-353: {socket:?}");

    let (warm, summary) = query_section(&found, "warm");
    assert!(
        values(&warm).iter().any(|value| value.as_str() == Some(TOTAL_TYPE)),
        "`total` is `{TOTAL_TYPE}`: {warm:?}"
    );
    assert_eq!(database_modes(&summary), vec!["attached"], "the query attached to the server: {summary}");
    assert!(!stale_flagged(&warm) && !stale_flagged(&[summary]), "a file that parses answers fresh: {warm:?}");
}

#[test]
fn r340_query_on_a_file_that_does_not_parse_answers_stale_from_its_last_tree() {
    let found = attached_run("lsp_stale");
    let (stale, summary) = query_section(&found, "stale");
    assert!(
        values(&stale).iter().any(|value| value.as_str() == Some(TOTAL_TYPE)),
        "the last tree that parsed answers: {stale:?}"
    );
    assert_eq!(database_modes(&summary), vec!["attached"], "the query attached to the server: {summary}");
    assert!(stale_flagged(&stale) || stale_flagged(&[summary]), "an answer from an older tree is `stale`: {stale:?}");

    let (definition, summary) = query_section(&found, "stale_definition");
    assert!(
        query_spans(&definition).contains(&one_based(position(PRICES, "origin :=", 0, 0))),
        "the last tree that parsed leads `origin()` to its declaration: {definition:?}"
    );
    assert!(stale_flagged(&definition) || stale_flagged(&[summary]), "the answer is `stale`: {definition:?}");
}

/// How long a live client waits for one answer: a guard against a server that never answers, never a pace.
const LIVE_WAIT: Duration = Duration::from_secs(60);

/// A client of `cli::language_server` while it runs, so `nya query` can run between two of its messages.
struct LiveClient {
    connection: Connection,
    next_id: i32,
}

impl LiveClient {
    fn notify(&self, method: &str, params: Value) {
        let message = Message::Notification(Notification { method: method.to_owned(), params });
        self.connection.sender.send(message).expect("the server reads while it runs");
    }

    /// Sends a request and waits for its answer, dropping the notifications and server requests that come first.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let message = Message::Request(Request { id: id.into(), method: method.to_owned(), params });
        self.connection.sender.send(message).expect("the server reads while it runs");
        loop {
            match self.connection.receiver.recv_timeout(LIVE_WAIT) {
                Ok(Message::Response(response)) if response.id == id.into() => {
                    let response = serde_json::to_value(&response).expect("a response serializes");
                    assert!(response.get("error").is_none(), "`{method}` failed: {response}");
                    return response["result"].clone();
                }
                Ok(_) => {}
                Err(error) => panic!("the server answers `{method}`: {error}"),
            }
        }
    }
}

/// Runs `cli::language_server` on `platform` as one job and `client` as another, on two workers, so the server serves
/// while `client` runs `nya query`; `initialize` comes before `client`, `shutdown` and `exit` after it. The protocol is
/// request and answer, so the outcome does not depend on how the two workers interleave; the server and each command
/// schedule their own jobs on the platform's seeded `SimulatedExecutor`.
fn live_session<Answer: Send + 'static>(
    platform: &Platform,
    client: impl FnOnce(&mut LiveClient) -> Answer + Send + 'static,
) -> Answer {
    let (server, connection) = Connection::memory();
    let exit_code = Arc::new(Mutex::new(None));
    let answer = Arc::new(Mutex::new(None));
    let (server_platform, server_exit, client_answer) = (platform.clone(), exit_code.clone(), answer.clone());
    ThreadExecutor::new(2).run(Box::new(move |spawner| {
        spawner.spawn(Box::new(move |_| {
            let code = cli::language_server(server, &server_platform);
            *server_exit.lock().expect("the exit code's lock") = Some(code);
        }));
        let mut live = LiveClient { connection, next_id: INITIALIZE_ID };
        live.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": ROOT_URI,
                "workspaceFolders": [{ "uri": ROOT_URI, "name": "project" }],
                "capabilities": {},
            }),
        );
        live.notify("initialized", json!({}));
        let result = client(&mut live);
        live.request("shutdown", Value::Null);
        live.notify("exit", Value::Null);
        *client_answer.lock().expect("the answer's lock") = Some(result);
    }));
    let code = exit_code.lock().expect("the exit code's lock").take();
    assert_eq!(code, Some(0), "the server exits 0 after shutdown and exit, R-337");
    answer.lock().expect("the answer's lock").take().expect("the client ran to its end")
}

/// `nya <words>` on `platform`: its answer, every event but the summary, and the summary.
fn query_run(platform: &Platform, words: &[&str]) -> (Vec<Value>, Value) {
    let (code, mut events) = cli_events(platform, words);
    assert_eq!(code, 0, "nya {words:?} answers: {events:?}");
    let summary = events.pop().expect("a command writes its summary last");
    assert_eq!(summary["event"], "summary", "the last event is the summary: {summary}");
    (events, summary)
}

/// The four kinds of `nya query` P2 brings, R-340, over `PRICES`.
fn query_words() -> [Vec<String>; 4] {
    let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect::<Vec<String>>();
    [
        words(&["query", "type", "-at", &at(position(PRICES, "total.cents", 0, 0))]),
        words(&["query", "definition", "-at", &at(position(PRICES, "origin()", 0, 0))]),
        words(&["query", "references", ORIGIN]),
        words(&["query", "symbols", SYMBOL_PATTERN]),
    ]
}

fn queries_run(platform: &Platform) -> Vec<(Vec<Value>, Value)> {
    query_words()
        .iter()
        .map(|words| query_run(platform, &words.iter().map(String::as_str).collect::<Vec<&str>>()))
        .collect()
}

/// Slow reads only: they change when an answer comes, never what it is.
const SLOW_READS: Faults = Faults { read_slow_per_mille: 100, ..Faults::NONE };

#[test]
fn r351_query_attaches_in_seeded_simulated_sessions() {
    let test = SeededTest::new("lsp", "r351_query_attaches_in_seeded_simulated_sessions", 16);
    let declaration = one_based(position(PRICES, "origin :=", 0, 0));
    let uses: BTreeSet<(u64, u64)> =
        (0..2).map(|occurrence| one_based(position(PRICES, "origin()", occurrence, 0))).collect();
    seeded_run(&test, |seed| {
        let platform = platform_with_std_faulted(seed, SLOW_READS);
        source_write(&platform, PRICES);
        let total = position(PRICES, "total.cents", 0, 0);
        let query_platform = platform.clone();
        let attached = live_session(&platform, move |client| {
            let document = json!({ "uri": SOURCE_URI, "languageId": "nya", "version": 1, "text": PRICES });
            client.notify("textDocument/didOpen", json!({ "textDocument": document }));
            let params = json!({ "textDocument": { "uri": SOURCE_URI }, "position": position_json(total) });
            client.request("textDocument/hover", params);
            queries_run(&query_platform)
        });
        let cold = queries_run(&platform);
        let kinds = ["type", "definition", "references", "symbols"];
        for (kind, ((answer, summary), (cold_answer, cold_summary))) in kinds.iter().zip(attached.iter().zip(&cold)) {
            if database_modes(summary) != ["attached"] {
                return Err(format!("`{kind}` attached to the running server's database: {summary}"));
            }
            if database_modes(cold_summary) != ["cold"] {
                return Err(format!("`{kind}` after the server's exit runs cold: {cold_summary}"));
            }
            if answer != cold_answer {
                return Err(format!("`{kind}` answers alike attached and cold: {answer:?} against {cold_answer:?}"));
            }
            if stale_flagged(answer) {
                return Err(format!("`{kind}` on a file that parses answers fresh: {answer:?}"));
            }
        }
        let strings = |answer: &[Value]| -> BTreeSet<String> {
            values(answer).into_iter().filter_map(Value::as_str).map(str::to_owned).collect()
        };
        if !strings(&attached[0].0).contains(TOTAL_TYPE) {
            return Err(format!("`total` is `{TOTAL_TYPE}`: {:?}", attached[0].0));
        }
        if !query_spans(&attached[1].0).contains(&declaration) {
            return Err(format!("`origin()` leads to its declaration: {:?}", attached[1].0));
        }
        let references: BTreeSet<(u64, u64)> =
            query_spans(&attached[2].0).into_iter().filter(|span| span.0 != declaration.0).collect();
        if references != uses {
            return Err(format!("the references of `origin` are its two uses: {references:?}"));
        }
        let symbol_lines: BTreeSet<u64> = query_spans(&attached[3].0).into_iter().map(|(line, _)| line).collect();
        if !strings(&attached[3].0).contains(ORIGIN) || symbol_lines != [declaration.0].into_iter().collect() {
            return Err(format!("`{SYMBOL_PATTERN}` finds `{ORIGIN}` on its line alone: {:?}", attached[3].0));
        }
        Ok(())
    });
}
