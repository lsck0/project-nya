//! P2's gate for the language server, R-005, its completion after `value.`, R-146, its agreement with `nya query` and
//! the database it publishes for `nya query` to attach to, R-351, in process over seeded simulated sessions and over a
//! real `nya lsp`, and a query's `stale` answer, R-340. P5's gate over macros: hover shows a macro use's expansion,
//! R-272; completion inside a `meta.Code` operand expands the call once speculatively and is cancelled with its
//! request, R-255; an edit expands again only the uses its key reaches, R-274; and a native macro that traps or never
//! ends, run in the macro host, is a diagnostic at its use while the server answers on, R-345. Each such session runs
//! inside one trace session, so the executions of `expansion` and `macro_code` are counted from its span beginnings,
//! COMPILER_SPEC, Tracing. P5's harness column: compile time code evaluated as `nya build` evaluates it, the macro host
//! process of R-081, completion inside a macro operand, R-255, `build.nl` fixtures alike in the server and the build, a
//! git import it never fetches, R-286, and the latency of R-312 in the simulated session suite. P5's gate for the
//! server: compile time code evaluated as `nya build` does with no `Builder` request carried out, no fetch and one
//! active target, R-081, and `nya check` attached to its database, R-351. A wall-time clause runs only in `cargo xtask
//! ci full` on the reference machine; off it the same session runs on a smaller corpus, so every test still fails while
//! the server does not answer.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fuzz::checkout::std_write;
use fuzz::session::crash_absent_assert;
use harness::jobs::{Executor, Spawner, ThreadExecutor};
use harness::log::Level;
use harness::sim::{
    Child, Clock, Environment, FaultKind, Faults, FileSystem, GitEntry, GitFaults, Platform, ProcessCommand,
    ProcessOutput, Processes, Random, RealClock, RealEnvironment, RealProcesses, Seed, SeededTest, SimulatedClock,
    SimulatedConsole, SimulatedEnvironment, SimulatedGitRemote, directory_files, seeded_run, wall_time_clause_runs,
};
use harness::trace::{SessionOptions, session_begin};
use lsp_server::{Connection, Message, Notification, Request, RequestId};
use serde_json::{Value, json};

use crate::inputs;

use crate::{
    EXIT_SUCCESS, INITIALIZE_ID, LIBRARY_PATH, ROOT_URI, SOURCE_PATH, SOURCE_URI, STD_PATH, Session, Transcript,
    check_diagnostics, cli_events, edits_apply, platform_with_std, platform_with_std_faulted, position, position_json,
    range_start,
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
fn a_program_gets_the_context_once_an_edit_names_it() {
    let platform = platform_with_std(Seed(0));
    let without = "scope main;\n\nconst main := fn() {\n};\n";
    let with = "scope main;\n\n#context.State\nconst Game := struct { level: u32 = 7; };\n\n\
                const main := fn() {\n    let level := context.state.level;\n};\n";
    source_write(&platform, without);
    let mut session = session_on(without);
    session.change(SOURCE_URI, 2, with);
    let transcript = session.run(&platform);
    assert_eq!(transcript.diagnostics_last(SOURCE_URI), Vec::<Value>::new());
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
    let labels = completion_labels(transcript.result(guard));
    let last_field = index_of(&labels, "health").max(index_of(&labels, "armor"));
    for function in ["damage", "is_alive", "patrol"] {
        assert!(last_field < index_of(&labels, function), "the base's fields come before `{function}`: {labels:?}");
    }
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

/// Drives a real `nya lsp` in `$1` as `ATTACHED_SCRIPT` does: once it has answered request 1 over `open.frames`, it may
/// hold `$2` bytes more of address space than it holds then. It takes `more.frames`, whose requests are 2 and 3, and
/// `close.frames`, and the script prints the messages and exits with the server's code.
const REFUSED_SCRIPT: &str = r#"nya=$0 dir=$1 more_bytes=$2 server=
trap 'if [ -n "$server" ]; then kill "$server" 2>/dev/null; fi; rm -rf "$dir"' EXIT
trap '' PIPE
cd "$dir" || exit 92
mkfifo input || exit 93
"$nya" lsp -compiler_threads 2 < input > lsp.out 2> lsp.err &
server=$!
exec 3> input
wait_for() {
    tries=0
    until grep -q "\"id\":$1[,}]" lsp.out; do
        kill -0 "$server" 2>/dev/null || break
        tries=$((tries + 1))
        [ "$tries" -lt 200 ] || { cat lsp.err >&2; exit 91; }
        sleep 0.1
    done
}
cat open.frames >&3
wait_for 1
read -r pages _ < "/proc/$server/statm"
"$NYA_PRLIMIT" --pid "$server" --as=$((pages * $(getconf PAGESIZE) + more_bytes)): || exit 94
cat more.frames >&3
wait_for 2
wait_for 3
cat close.frames >&3
exec 3>&-
status=0
wait "$server" || status=$?
server=
cat lsp.out
cat lsp.err >&2
exit "$status"
"#;

/// The text of the file whose check needs more than the limit leaves.
fn functions_text(count: usize) -> String {
    let functions = (0..count)
        .map(|index| format!("const value_{index} := fn(left: u64) -> u64 {{\n    return left + {index};\n}};\n\n"));
    format!("scope big;\n\n{}", functions.collect::<String>())
}

/// A server that `REFUSED_SCRIPT` drives in `directory`, over `SMALL` in `main.nl`.
struct RefusedServer {
    directory: PathBuf,
}

impl RefusedServer {
    const SMALL: &str = "scope main;\n\nconst value := fn(left: u64) -> u64 {\n    return left;\n};\n";

    fn uri(&self, name: &str) -> String {
        format!("file://{}", self.directory.join(name).display())
    }

    fn opened(&self, name: &str, text: &str) -> Value {
        let document = json!({ "uri": self.uri(name), "languageId": "nya", "version": 1, "text": text });
        json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": { "textDocument": document } })
    }

    /// A hover over the name of the first function of `SMALL`, or of a text that begins as it does.
    fn hover(&self, id: i32, name: &str) -> Value {
        let position = json!({ "line": 2, "character": 8 });
        let params = json!({ "textDocument": { "uri": self.uri(name) }, "position": position });
        json!({ "jsonrpc": "2.0", "id": id, "method": "textDocument/hover", "params": params })
    }

    /// What the server wrote where it may hold `more_bytes` more once `main.nl` is checked. `more` holds the requests 2
    /// and 3 of the script, the last a hover over `main.nl`, which the server answers whatever became of what stands
    /// before, and it exits 0. mimalloc reserves nothing ahead, so that a text of a few MB meets the limit.
    fn messages(&self, more_bytes: u64, more: &[Value]) -> Vec<Value> {
        let platform = Platform::real();
        let nya = platform
            .environment
            .variable("NYA_BIN")
            .expect("NYA_BIN is unset: `cargo xtask test lsp` builds nya and sets it");
        let write =
            |name: &str, bytes: &[u8]| platform.files.write(&self.directory.join(name), bytes).expect("written");
        let initialize = json!({ "processId": null, "rootUri": self.uri(""), "capabilities": {} });
        let open = [
            json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": initialize }),
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            self.opened("main.nl", Self::SMALL),
            self.hover(1, "main.nl"),
        ];
        let close =
            [json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown" }), json!({ "jsonrpc": "2.0", "method": "exit" })];
        write("main.nl", Self::SMALL.as_bytes());
        write("open.frames", &stdio_frame(&open));
        write("more.frames", &stdio_frame(more));
        write("close.frames", &stdio_frame(&close));
        let directory = self.directory.to_string_lossy();
        let arguments = ["60", "bash", "-c", REFUSED_SCRIPT, &nya, &directory, &more_bytes.to_string()];
        let command = crate::process::core_limited(&ProcessCommand {
            program: "timeout".into(),
            arguments: arguments.map(str::to_owned).to_vec(),
            directory: None,
            environment: vec![("MIMALLOC_ARENA_RESERVE".to_owned(), "0".to_owned())],
        });
        let output = platform.processes.run(&command).expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.code, Some(0), "nya lsp with {more_bytes} bytes more: {stderr}");
        let messages = stdio_unframe(&output.stdout);
        for id in 0..=4 {
            let answer = messages.iter().find(|message| message["id"] == id);
            assert!(answer.is_some(), "no answer to request {id} with {more_bytes} bytes more: {stderr}");
        }
        let next = messages.iter().find(|message| message["id"] == 3).expect("found above");
        assert!(next["result"]["contents"].to_string().contains("u64"), "the next request is answered: {next}");
        messages
    }
}

/// Memory the machine refuses ends that check alone, Failure modes 9: the server says so at the file, answers the next
/// request, and exits 0 after `exit`.
#[test]
fn a_check_refused_its_memory_ends_alone_and_the_next_request_is_answered() {
    const BIG_FUNCTIONS: usize = 20_000;
    let server = RefusedServer { directory: Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp_refused") };
    let big = functions_text(BIG_FUNCTIONS);
    let mut refusals = 0;
    for more_bytes in [4_u64 << 20, 32 << 20, 96 << 20] {
        let more = [server.opened("big.nl", &big), server.hover(2, "big.nl"), server.hover(3, "main.nl")];
        let messages = server.messages(more_bytes, &more);
        for published in messages.iter().filter(|message| message["method"] == "textDocument/publishDiagnostics") {
            let refused = published.to_string().matches("internal error: no memory for ").count();
            assert!(refused <= 1, "the check went on after a refusal and met {refused}, with {more_bytes} bytes more");
            refusals += refused;
        }
    }
    assert!(refusals > 0, "no check was refused memory");
}

/// A message larger than the machine has room for is answered as refused and skipped, and the next one is read. A
/// document whose change was skipped is closed, so that nothing answers from the text before it.
#[test]
fn a_message_refused_its_memory_is_answered_and_the_next_one_is_read() {
    const COMMENT_BYTES: usize = 140 << 20;
    let server = RefusedServer { directory: Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp_message_refused") };
    let big = format!("scope big;\n\n// {}\n", "x".repeat(COMMENT_BYTES));
    let opened = server.opened("big.nl", &big);
    let length = opened.to_string().len();
    let document = json!({ "uri": server.uri("other.nl"), "version": 2 });
    let change = json!({ "textDocument": document, "contentChanges": [{ "text": big }] });
    let changed = json!({ "jsonrpc": "2.0", "method": "textDocument/didChange", "params": change });
    let other = server.opened("other.nl", "scope other;\n\nconst value := 1;\n");
    let more = [opened, other, changed, server.hover(2, "other.nl"), server.hover(3, "main.nl")];
    let messages = server.messages(4 << 20, &more);
    let hovered = messages.iter().find(|message| message["id"] == 2).expect("the hover is answered");
    assert!(hovered.get("error").is_some(), "the document of the skipped change is closed: {hovered}");
    let refused = messages.iter().find(|message| message.get("error").is_some()).expect("the message is refused");
    assert_eq!(refused["id"], Value::Null);
    let error = refused["error"]["message"].as_str().expect("an error has a message");
    let uri = json!(server.uri("big.nl"));
    let skipped = format!("the machine refuses memory for a message of {length} bytes");
    assert_eq!(error, format!("{skipped}, and {uri} is closed until the client opens it again"));
    let shown = messages.iter().find(|message| message["params"]["uri"] == uri).expect("its document says so");
    assert_eq!(shown["params"]["diagnostics"][0]["message"], error);
}

/// A source whose room the machine refuses, and the server's reserve too, ends the check that reads it as refused
/// memory and not as an unreadable file. No byte of it is on the disk.
#[test]
fn a_refused_read_of_a_source_ends_its_check_alone() {
    const SOURCE_BYTES: u64 = 300 << 20;
    let server = RefusedServer { directory: Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp_read_refused") };
    let path = server.directory.join("huge.nl");
    let platform = Platform::real();
    platform.files.write(&path, b"").expect("written");
    let size = SOURCE_BYTES.to_string();
    let arguments = ["-s", &size, &path.to_string_lossy()].map(str::to_owned).to_vec();
    let truncate = ProcessCommand { program: "truncate".into(), arguments, directory: None, environment: Vec::new() };
    assert_eq!(platform.processes.run(&truncate).expect("truncate runs").code, Some(0));
    let importer = server.opened("importer.nl", "scope importer;\n\nconst huge := scope \"huge\";\n");
    let messages = server.messages(4 << 20, &[importer, server.hover(2, "importer.nl"), server.hover(3, "main.nl")]);
    let named = format!("internal error: no memory for {SOURCE_BYTES} bytes");
    assert!(messages.iter().any(|message| message.to_string().contains(&named)), "{messages:?}");
}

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
    let nya = platform
        .environment
        .variable("NYA_BIN")
        .expect("NYA_BIN is unset: `cargo xtask test lsp` builds nya and sets it");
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
        .run(&crate::process::core_limited(&ProcessCommand {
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
        }))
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
    crash_absent_assert(platform);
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
const SLOW_READS: Faults = Faults::NONE.with(FaultKind::ReadSlow, 100);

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
/// LSP's `RequestCancelled` error code.
const REQUEST_CANCELLED: i64 = -32800;
const EXPANSION_QUERY: &str = "expansion";
const MACRO_CODE_QUERY: &str = "macro_code";

/// What a traced session left: the transcript and the trace's events.
struct Traced {
    transcript: Transcript,
    events: Vec<Value>,
}

impl Traced {
    /// How often the query `name` executed: its span beginnings, COMPILER_SPEC, Tracing.
    fn executions(&self, name: &str) -> i64 {
        let count = self.events.iter().filter(|event| event["ph"] == "B" && event["name"] == name).count();
        i64::try_from(count).expect("a count fits i64")
    }
}

/// A session opening `text` as `main.nl`, whose text also stands at `SOURCE_PATH`.
fn opened(text: &str) -> Session {
    let mut session = Session::start();
    session.open(SOURCE_URI, text);
    session
}

/// Runs `session` over a platform holding `std/` and `text` at `SOURCE_PATH`, inside one trace session.
fn traced_run(session: Session, text: &str) -> Traced {
    let platform: Platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), text.as_bytes()).expect("the simulated file system writes");
    let trace = session_begin(SessionOptions {
        clock: Arc::new(SimulatedClock::new()),
        fault_probe: None,
        log_level: Level::Error,
    });
    let transcript = session.run(&platform);
    let trace: Value = serde_json::from_str(&trace.end().chrome_json("build", Seed(0))).expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace holds traceEvents").clone();
    Traced { transcript, events }
}

/// Every string anywhere in `value`.
fn strings_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings_in(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| strings_in(field, found)),
        _ => {}
    }
}

/// The labels a completion answer offers, a list or a `CompletionList`.
fn completion_labels_in_order(result: &Value) -> Vec<String> {
    let items = result.as_array().or_else(|| result["items"].as_array()).expect("a completion answer lists items");
    items.iter().map(|item| item["label"].as_str().expect("an item has a label").to_owned()).collect()
}

/// `doubled(two)` expands to `two + two`, its operand spliced twice.
const DOUBLED: &str = r#"scope main;

const meta := scope "std/meta";

const doubled := fn($value: meta.Code) -> meta.Code {
    return quote {
        $value + $value
    };
};

const four := fn() -> u32 {
    let two: u32 = 2;
    return doubled(two);
};
"#;

#[test]
fn r272_hover_on_a_macro_use_shows_its_expansion() {
    let mut session = opened(DOUBLED);
    let use_site = position(DOUBLED, "doubled(two)", 0, 0);
    let hover = session.at("textDocument/hover", SOURCE_URI, use_site, json!({}));
    let traced = traced_run(session, DOUBLED);
    assert_eq!(traced.transcript.diagnostics_last(SOURCE_URI), Vec::<Value>::new(), "the program checks clean");
    let answer = traced.transcript.result(hover);
    let mut shown = Vec::new();
    strings_in(&answer["contents"], &mut shown);
    let message = "the hover shows the expansion, the operand spliced twice in both places";
    assert!(shown.iter().any(|text| text.contains("two + two")), "{message}: {answer}");
    assert_eq!(range_start(&answer["range"]), use_site, "the hover spans the use");
}

/// A `meta.Code` operand cut off after `settings.`, the cursor there.
const OPERAND: &str = r#"scope main;

const meta := scope "std/meta";

const Settings := struct {
    width: u32;
    title: String;
};

const shown := fn($value: meta.Code) -> meta.Code {
    return quote {
        $value
    };
};

const main := fn() {
    let settings: Settings = .{ width = 640, title = "nya" };
    shown(settings.);
};
"#;

fn operand_cursor() -> (u32, u32) {
    position(OPERAND, "settings.);", 0, "settings.".len())
}

#[test]
fn r255_completion_inside_a_code_operand_expands_once_speculatively() {
    let only_opened = traced_run(opened(OPERAND), OPERAND);
    let mut session = opened(OPERAND);
    let completion = session.at("textDocument/completion", SOURCE_URI, operand_cursor(), json!({}));
    let completed = traced_run(session, OPERAND);
    let labels = completion_labels_in_order(completed.transcript.result(completion));
    for field in ["width", "title"] {
        assert!(labels.iter().any(|label| label == field), "the operand completes `Settings.{field}`: {labels:?}");
    }
    let added = completed.executions(EXPANSION_QUERY) - only_opened.executions(EXPANSION_QUERY);
    assert_eq!(added, 1, "the request runs one speculative expansion, a placeholder at the cursor");
}

/// The client queues the whole script before the server reads its first message, so the `$/cancelRequest` stands in
/// the server's queue right behind the completion it names, before that request's job can start.
#[test]
fn r255_completion_inside_a_code_operand_is_cancelled_with_its_request() {
    let only_opened = traced_run(opened(OPERAND), OPERAND);
    let mut fresh = opened(OPERAND);
    let fresh_completion = fresh.at("textDocument/completion", SOURCE_URI, operand_cursor(), json!({}));
    let fresh = traced_run(fresh, OPERAND);
    let mut session = opened(OPERAND);
    let cancelled = session.at("textDocument/completion", SOURCE_URI, operand_cursor(), json!({}));
    session.notify("$/cancelRequest", json!({ "id": cancelled }));
    let next = session.at("textDocument/completion", SOURCE_URI, operand_cursor(), json!({}));
    let traced = traced_run(session, OPERAND);
    let response = traced.transcript.responses.get(&cancelled).expect("the cancelled request is answered");
    assert_eq!(response["error"]["code"].as_i64(), Some(REQUEST_CANCELLED), "it is `RequestCancelled`: {response}");
    assert!(response.get("result").is_none_or(Value::is_null), "a cancelled request carries no result: {response}");
    let labels = completion_labels_in_order(traced.transcript.result(next));
    let fresh_labels = completion_labels_in_order(fresh.transcript.result(fresh_completion));
    assert_eq!(labels, fresh_labels, "the next completion equals a fresh session's");
    let added = traced.executions(EXPANSION_QUERY) - only_opened.executions(EXPANSION_QUERY);
    assert_eq!(added, 1, "the cancelled request expanded nothing; the next one expanded once");
}

/// A macro reaching `factor`, used in two functions.
const KEYED_USES: &str = r#"scope main;

const meta := scope "std/meta";

const factor := fn() -> u64 {
    return 3;
};

const scaled := fn($value: u64) -> meta.Code {
    let times := factor();
    return quote {
        $value * $times
    };
};

const six := fn() -> u64 {
    return scaled(2);
};

const fifteen := fn() -> u64 {
    return scaled(5);
};
"#;

#[test]
fn r274_edit_expands_again_only_its_own_use_and_a_helper_edit_every_use() {
    let edited = |from: &str, to: &str| {
        let text = KEYED_USES.replacen(from, to, 1);
        let mut session = opened(KEYED_USES);
        session.change(SOURCE_URI, 2, &text);
        traced_run(session, KEYED_USES)
    };
    let only_opened = traced_run(opened(KEYED_USES), KEYED_USES);
    let use_edit = edited("scaled(2)", "scaled(4)");
    let helper_edit = edited("return 3;", "return 4;");
    for (traced, case) in
        [(&only_opened, "the program"), (&use_edit, "the use edit"), (&helper_edit, "the helper edit")]
    {
        assert_eq!(traced.transcript.diagnostics_last(SOURCE_URI), Vec::<Value>::new(), "{case} checks clean");
    }
    let added = |traced: &Traced| {
        [EXPANSION_QUERY, MACRO_CODE_QUERY]
            .map(|query| (query, traced.executions(query) - only_opened.executions(query)))
    };
    let message = "an edit of one use's input expands that use again and compiles nothing";
    assert_eq!(added(&use_edit), [(EXPANSION_QUERY, 1), (MACRO_CODE_QUERY, 0)], "{message}");
    let message = "an edit of a helper the macro reaches compiles it again and expands both uses again";
    assert_eq!(added(&helper_edit), [(EXPANSION_QUERY, 2), (MACRO_CODE_QUERY, 1)], "{message}");
}

/// A native macro indexing past its array, used once in `fifth`.
const TRAPPING: &str = r#"scope main;

const meta := scope "std/meta";

const lookup := fn(index: u64) -> u32 {
    let values: u32[3] = .{ 1, 2, 3 };
    return values[index];
};

const picked := fn($index: u64) -> meta.Code {
    let value := lookup(index);
    return quote {
        $value
    };
};

const fifth := fn() -> u32 {
    return picked(5);
};
"#;

/// A native macro looping without end, used once in `fifth`.
const ENDLESS: &str = r#"scope main;

const meta := scope "std/meta";

const spin := fn() -> meta.Code {
    let mut turns: u64 = 0;
    while turns < 1 limit none {
        turns = turns * 1;
    }
    return quote {
        0
    };
};

const fifth := fn() -> u64 {
    return spin();
};
"#;

/// Opens `source`, asks a hover on `fifth` after it, and asserts one error published at `use_site`'s line, the macro
/// compiled to native code once, which the macro host ran, the hover answered and the server exiting 0, which
/// `Session::run` asserts; returns the error's message.
fn one_error_and_the_server_answers_on(source: &str, use_site: &str, case: &str) -> String {
    let mut session = opened(source);
    let hover = session.at("textDocument/hover", SOURCE_URI, position(source, "fifth", 0, 0), json!({}));
    let traced = traced_run(session, source);
    let published = traced.transcript.diagnostics_last(SOURCE_URI);
    assert_eq!(published.len(), 1, "{case} publishes one diagnostic: {published:?}");
    assert_eq!(published[0]["severity"].as_u64(), Some(SEVERITY_ERROR), "{case}: the diagnostic is an error");
    assert_eq!(range_start(&published[0]["range"]).0, position(source, use_site, 0, 0).0, "{case}: at the use");
    let message = format!("{case}: the macro ran as native code, compiled once, never in the interpreter alone");
    assert_eq!(traced.executions(MACRO_CODE_QUERY), 1, "{message}");
    traced.transcript.result(hover);
    published[0]["message"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn r345_trapping_native_macro_in_the_language_server_is_a_diagnostic_and_it_answers_on() {
    one_error_and_the_server_answers_on(TRAPPING, "picked(5)", "an out of bounds index in a native macro");
}

#[test]
fn r345_endless_native_macro_in_the_language_server_is_a_diagnostic_and_it_answers_on() {
    let message = one_error_and_the_server_answers_on(ENDLESS, "spin();", "an endless loop in a native macro");
    let message = message.to_lowercase();
    assert!(message.contains("step") && message.contains("budget"), "the error is the step budget's: {message}");
}
const ROOT: &str = inputs::PROJECT_ROOT;
/// The server's job and the script's.
const SESSION_THREADS: usize = 2;
/// How long the client waits for one answer before it calls the server hung.
const ANSWER_WAIT: Duration = Duration::from_secs(120);
/// LSP's `CompletionItemKind.Field`.
const COMPLETION_KIND_FIELD: u64 = 5;
/// LSP's `DiagnosticSeverity.Error`.
const NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;

// ------------------------------------------------------------------------------------------------------- the session

/// `inputs::project_platform` over `files` with `clock`, the session's: the real one where a test measures latency.
fn platform_with(files: &[(String, Vec<u8>)], clock: Arc<dyn Clock>) -> Platform {
    Platform { clock, ..inputs::project_platform(files) }
}

fn project(files: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
    files.iter().map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec())).collect()
}

fn uri(path: &str) -> String {
    inputs::file_uri(path)
}

/// The client side of one session: requests answered in turn, every `publishDiagnostics` kept by its file and the
/// document version it was computed for.
struct Client {
    connection: Connection,
    clock: Arc<dyn Clock>,
    next_id: i32,
    /// When the last notification went out, which a diagnostics wait measures from.
    notified_ns: u64,
    published: Vec<Published>,
}

/// One `publishDiagnostics`: its file, the document version it names, `None` where it names none, and its diagnostics.
struct Published {
    file: String,
    version: Option<u64>,
    diagnostics: Vec<Value>,
}

impl Client {
    fn receive(&mut self, waiting_for: &str) -> Message {
        match self.connection.receiver.recv_timeout(ANSWER_WAIT) {
            Ok(message) => message,
            Err(error) => panic!("the server gave no {waiting_for}: {error}"),
        }
    }

    fn keep(&mut self, notification: Notification) {
        if notification.method == "textDocument/publishDiagnostics" {
            let file = notification.params["uri"].as_str().unwrap_or_default().to_owned();
            let version = notification.params["version"].as_u64();
            let diagnostics = notification.params["diagnostics"].as_array().cloned().unwrap_or_default();
            self.published.push(Published { file, version, diagnostics });
        }
    }

    /// The request's result and the time from sending it to its answer.
    fn request(&mut self, method: &str, params: Value) -> (Value, u64) {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        let started = self.clock.now_ns();
        let request = Request::new(id.clone(), method.to_owned(), params);
        self.connection.sender.send(Message::Request(request)).expect("the server's channel is open");
        loop {
            match self.receive(method) {
                Message::Response(response) if response.id == id => {
                    let elapsed = self.clock.now_ns() - started;
                    match response.response_result {
                        Ok(result) => return (result, elapsed),
                        Err(error) => panic!("{method} failed: {} {}", error.code, error.message),
                    }
                }
                Message::Notification(notification) => self.keep(notification),
                Message::Request(_) | Message::Response(_) => {}
            }
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.notified_ns = self.clock.now_ns();
        let notification = Notification::new(method.to_owned(), params);
        self.connection.sender.send(Message::Notification(notification)).expect("the server's channel is open");
    }

    fn open(&mut self, path: &str, text: &str) {
        let document = json!({ "uri": uri(path), "languageId": "nya", "version": 1, "text": text });
        self.notify("textDocument/didOpen", json!({ "textDocument": document }));
    }

    /// A whole-text change, the sync kind every client supports.
    fn change(&mut self, path: &str, version: u64, text: &str) {
        let document = json!({ "uri": uri(path), "version": version });
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": document, "contentChanges": [{ "text": text }] }),
        );
    }

    fn save(&mut self, path: &str) {
        self.notify("textDocument/didSave", json!({ "textDocument": { "uri": uri(path) } }));
    }

    /// The diagnostics published for `path` at document `version` and the time since the last notification. Every
    /// publish for `path` before it, one for an older version or a second one for this version, is dropped, so a
    /// server publishing more than once per edit is timed to the publish the step waits for and never answers the
    /// next step with a stale one.
    fn diagnostics(&mut self, path: &str, version: u64) -> (Vec<Value>, u64) {
        self.diagnostics_nth(path, version, 1)
    }

    /// The `nth` publish for `path` at `version`, counted from 1, as `diagnostics` takes the first.
    fn diagnostics_nth(&mut self, path: &str, version: u64, nth: usize) -> (Vec<Value>, u64) {
        let wanted = uri(path);
        let mut seen = 0;
        loop {
            while let Some(index) = self.published.iter().position(|published| published.file == wanted) {
                let published = self.published.remove(index);
                if published.version == Some(version) {
                    seen += 1;
                    if seen == nth {
                        return (published.diagnostics, self.clock.now_ns() - self.notified_ns);
                    }
                }
            }
            match self.receive("publishDiagnostics") {
                Message::Notification(notification) => self.keep(notification),
                Message::Request(_) | Message::Response(_) => {}
            }
        }
    }

    fn position(path: &str, line: usize, character: usize) -> Value {
        json!({ "textDocument": { "uri": uri(path) }, "position": { "line": line, "character": character } })
    }

    fn hover(&mut self, path: &str, line: usize, character: usize) -> (Value, u64) {
        self.request("textDocument/hover", Self::position(path, line, character))
    }

    /// The labels of the completion items of kind `Field`, sorted, and the answer's time.
    fn completion_fields(&mut self, path: &str, line: usize, character: usize) -> (Vec<String>, u64) {
        let (result, elapsed) = self.request("textDocument/completion", Self::position(path, line, character));
        let items = result.get("items").unwrap_or(&result).as_array().cloned().unwrap_or_default();
        let mut labels: Vec<String> = items
            .iter()
            .filter(|item| item["kind"].as_u64() == Some(COMPLETION_KIND_FIELD))
            .filter_map(|item| item["label"].as_str().map(str::to_owned))
            .collect();
        labels.sort();
        (labels, elapsed)
    }
}

/// Runs `script` as the client of a server over `platform`, on two workers: the server's job and the script's. The
/// session opens with `initialize` and closes with `shutdown` and `exit`, after which the server returns.
fn session<Output, Script>(platform: &Platform, script: Script) -> Output
where
    Output: Send + 'static,
    Script: FnOnce(&mut Client) -> Output + Send + 'static,
{
    let (server, client) = Connection::memory();
    let server_platform = platform.clone();
    let clock = platform.clock.clone();
    let slot: Arc<Mutex<Option<Output>>> = Arc::default();
    let job_slot = slot.clone();
    ThreadExecutor::new(SESSION_THREADS).run(Box::new(move |spawner: &Spawner| {
        spawner.spawn(Box::new(move |_: &Spawner| {
            cli::language_server(server, &server_platform);
        }));
        let mut client = Client { connection: client, clock, next_id: 0, notified_ns: 0, published: Vec::new() };
        let root = format!("file://{ROOT}");
        let initialize = json!({
            "processId": null,
            "rootUri": root,
            "workspaceFolders": [{ "uri": root, "name": "project" }],
            "capabilities": {},
        });
        client.request("initialize", initialize);
        client.notify("initialized", json!({}));
        let output = script(&mut client);
        client.request("shutdown", Value::Null);
        client.notify("exit", Value::Null);
        *job_slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(output);
    }));
    crash_absent_assert(platform);
    let output = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    output.expect("the session's script ran to its end")
}

/// A diagnostic as both sides compare it: severity, message and 1-based line.
fn server_diagnostic(diagnostic: &Value) -> (u64, String, u64) {
    let severity = diagnostic["severity"].as_u64().unwrap_or(0);
    let message = diagnostic["message"].as_str().unwrap_or_default().to_owned();
    (severity, message, diagnostic["range"]["start"]["line"].as_u64().unwrap_or(u64::MAX) + 1)
}

/// `nya <words> -format json` on `platform`: the exit code and every JSON event.
fn command_events(platform: &Platform, words: &[&str]) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let events =
        String::from_utf8_lossy(&console.output()).lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    (code, events)
}

/// One diagnostic of a command, by its primary span: the span's file, the severity, an error being 1 as in the
/// protocol, the message, the 1-based line, and the whole event as JSON text, its notes included.
type CommandDiagnostic = (String, u64, String, u64, String);

/// `nya <words> -format json` on `platform`: the exit code and each diagnostic.
fn command_diagnostics(platform: &Platform, words: &[&str]) -> (u8, Vec<CommandDiagnostic>) {
    let (code, events) = command_events(platform, words);
    let diagnostics = events
        .iter()
        .filter(|event| event["event"] == "diagnostic")
        .map(|event| {
            let spans = event["spans"].as_array().cloned().unwrap_or_default();
            let span = spans.iter().find(|span| span["primary"] == true).cloned().unwrap_or_default();
            let severity = if event["severity"] == "error" { SEVERITY_ERROR } else { 2 };
            let path = span["file"].as_str().unwrap_or_default().to_owned();
            let message = event["message"].as_str().unwrap_or_default().to_owned();
            (path, severity, message, span["line"].as_u64().unwrap_or(0), event.to_string())
        })
        .collect();
    (code, diagnostics)
}

/// The 99th percentile of `samples`, nearest rank.
fn p99(samples: &mut [u64]) -> u64 {
    samples.sort_unstable();
    let rank = (samples.len() * 99).div_ceil(100).max(1);
    samples[rank - 1]
}

// ------------------------------------------------------------------------------------------------- the 1M corpus

const RECORD_LINE_OFFSET: usize = 2;
const RECORD_COLUMN: usize = "    let doubled := record.".len();
const FOLDED_LINES_AFTER: usize = 2;
/// Behind the `(` of the shortest call, `step_0(`; a longer name's parenthesis stands further right.
const FOLDED_CALL_COLUMN: usize = "    let folded := shifted + step_100(".len();
const DOUBLED_COLUMN: usize = "    let ".len();

fn header_lines(unit: usize) -> usize {
    inputs::unit_header(unit).lines().count()
}

/// The latencies of one seeded session over the corpus, in nanoseconds, per kind.
#[derive(Default)]
struct Latencies {
    completion: Vec<u64>,
    /// Of a completion that offers names of scopes not imported, R-438.
    completion_outside: Vec<u64>,
    signature_help: Vec<u64>,
    hints: Vec<u64>,
    hover: Vec<u64>,
    body_edit: Vec<u64>,
    summary_edit: Vec<u64>,
}

const SESSION_SEED: Seed = Seed(0x0072_3331_3200);
const SESSION_STEPS: usize = 700;
const SESSION_STEP_KINDS: usize = 7;
/// The lines a client shows, whose hints it asks for.
const SHOWN_LINES: usize = 60;
const ANSWER_P99_MS: u64 = 50;
const BODY_EDIT_P99_MS: u64 = 50;
const SUMMARY_EDIT_P99_MS: u64 = 200;

/// Completion, hover, signature help and the hints of the lines shown answer at a p99 under 50 ms, and the open file's
/// diagnostics arrive at a p99 under 50 ms after a body edit and under 200 ms after a summary change, on the 1M-line
/// corpus in a seeded session; every answer is the right one whatever the machine, and the times are held on the
/// reference machine, R-312.
#[test]
fn r312_completion_hover_and_diagnostics_p99_on_the_1m_corpus() {
    let platform = platform_with(&inputs::corpus_files(false), Arc::new(RealClock::new()));
    let path = format!("src/unit_{}.nl", inputs::OPEN_UNIT);
    let latencies = session(&platform, move |client| {
        let mut random = Random::from_seed(SESSION_SEED);
        let mut extras = vec![0; inputs::CORPUS_FUNCTIONS];
        let mut added: Vec<String> = Vec::new();
        let header = header_lines(inputs::OPEN_UNIT);
        let mut version = 1;
        client.open(&path, &inputs::unit_text(inputs::OPEN_UNIT, &extras, &added));
        assert_eq!(client.diagnostics(&path, 1).0, Vec::<Value>::new(), "the corpus checks clean");
        let mut latencies = Latencies::default();
        for step in 0..SESSION_STEPS {
            let function = random.below(inputs::CORPUS_FUNCTIONS as u64) as usize;
            let record_line = header + function * inputs::FUNCTION_LINES + RECORD_LINE_OFFSET;
            match step % SESSION_STEP_KINDS {
                0 => {
                    let (fields, elapsed) = client.completion_fields(&path, record_line, RECORD_COLUMN);
                    assert_eq!(fields, ["left", "right"], "completion after `record.` in step_{function}");
                    latencies.completion.push(elapsed);
                }
                1 => {
                    let (hover, elapsed) = client.hover(&path, record_line, DOUBLED_COLUMN);
                    let contents = hover["contents"]["value"].as_str().unwrap_or_default();
                    assert!(contents.contains("u64"), "hover on `doubled` in step_{function} gives {hover}");
                    latencies.hover.push(elapsed);
                }
                2 => {
                    // `record`, half written: every scope's public names are asked for that start as it does.
                    let place = Client::position(&path, record_line, RECORD_COLUMN - "cord.".len());
                    let (found, elapsed) = client.request("textDocument/completion", place);
                    let labels = completion_labels_in_order(&found);
                    assert!(
                        labels.contains(&"record".to_owned()),
                        "the local is offered in step_{function}: {labels:?}"
                    );
                    latencies.completion_outside.push(elapsed);
                }
                3 => {
                    let place = Client::position(&path, record_line + FOLDED_LINES_AFTER, FOLDED_CALL_COLUMN);
                    let (help, elapsed) = client.request("textDocument/signatureHelp", place);
                    let label = help["signatures"][0]["label"].as_str().unwrap_or_default();
                    // The call of `step_0` stands at another column.
                    assert!(function == 0 || label.contains("value: u64"), "help in step_{function} gives {help}");
                    latencies.signature_help.push(elapsed);
                }
                4 => {
                    let first = record_line.saturating_sub(SHOWN_LINES / 2);
                    let range = json!({
                        "start": { "line": first, "character": 0 },
                        "end": { "line": first + SHOWN_LINES, "character": 0 },
                    });
                    let asked = json!({ "textDocument": { "uri": uri(&path) }, "range": range });
                    let (hints, elapsed) = client.request("textDocument/inlayHint", asked);
                    assert!(hints.as_array().is_some_and(|hints| !hints.is_empty()), "the `let`s have hints: {hints}");
                    latencies.hints.push(elapsed);
                }
                5 => {
                    extras[function] = random.below(1000) + 1;
                    version += 1;
                    client.change(&path, version, &inputs::unit_text(inputs::OPEN_UNIT, &extras, &added));
                    let (diagnostics, elapsed) = client.diagnostics(&path, version);
                    assert_eq!(diagnostics, Vec::<Value>::new(), "a body edit of step_{function} checks clean");
                    latencies.body_edit.push(elapsed);
                }
                _ => {
                    let count = added.len();
                    added.push(format!("const added_{count} := fn() -> u64 {{\n    return {count};\n}};\n\n"));
                    version += 1;
                    client.change(&path, version, &inputs::unit_text(inputs::OPEN_UNIT, &extras, &added));
                    let (diagnostics, elapsed) = client.diagnostics(&path, version);
                    assert_eq!(diagnostics, Vec::<Value>::new(), "adding added_{count} checks clean");
                    latencies.summary_edit.push(elapsed);
                }
            }
        }
        latencies
    });
    let Latencies { completion, completion_outside, hover, signature_help, hints, mut body_edit, mut summary_edit } =
        latencies;
    let mut answers = [completion, completion_outside, hover, signature_help, hints];
    let steps = answers.iter().chain([&body_edit, &summary_edit]).map(Vec::len);
    assert_eq!(steps.collect::<Vec<usize>>(), [SESSION_STEPS / SESSION_STEP_KINDS; SESSION_STEP_KINDS]);
    if !wall_time_clause_runs("r312_completion_hover_and_diagnostics_p99_on_the_1m_corpus", &Platform::real()) {
        return;
    }
    let milliseconds = |samples: &mut Vec<u64>| p99(samples) / NANOSECONDS_PER_MILLISECOND;
    let answered = answers.each_mut().map(milliseconds);
    assert!(
        answered.iter().all(|p99| *p99 < ANSWER_P99_MS),
        "p99 {answered:?} ms of fields, names, hover, signature help and hints"
    );
    let body = milliseconds(&mut body_edit);
    assert!(body < BODY_EDIT_P99_MS, "diagnostics after a body edit at p99 {body} ms");
    let summary = milliseconds(&mut summary_edit);
    assert!(summary < SUMMARY_EDIT_P99_MS, "diagnostics after a summary change at p99 {summary} ms");
}

const SUBSCRIBED_EDITS: usize = 100;
const SUBSCRIBED_EDIT_MS: u64 = 50;

/// A body edit saved in the project of `benches/language_server_edit`, `inputs::corpus_files(true)`, whose `build.nl`
/// subscribes to every declaration, publishes the open file's diagnostics under 50 ms, the loop rerunning for the one
/// declaration that changed, R-312, R-260. The server publishes the edit's diagnostics once for the change and once
/// more when the save's loop ends, changed or not, COMPILER_SPEC, The message loop (compiler side); the time runs from
/// the save to that second publish of the edit's version.
#[test]
fn r312_body_edit_with_build_loop_subscribed_to_every_declaration_under_50_ms() {
    let platform = platform_with(&inputs::corpus_files(true), Arc::new(RealClock::new()));
    let path = format!("src/unit_{}.nl", inputs::OPEN_UNIT);
    let mut elapsed = session(&platform, move |client| {
        let mut random = Random::from_seed(SESSION_SEED);
        let mut extras = vec![0; inputs::CORPUS_FUNCTIONS];
        client.open(&path, &inputs::unit_text(inputs::OPEN_UNIT, &extras, &[]));
        assert_eq!(client.diagnostics(&path, 1).0, Vec::<Value>::new(), "the subscribed corpus checks clean");
        (0..SUBSCRIBED_EDITS)
            .map(|edit| {
                let function = random.below(inputs::CORPUS_FUNCTIONS as u64) as usize;
                extras[function] = random.below(1000) + 1;
                let version = edit as u64 + 2;
                client.change(&path, version, &inputs::unit_text(inputs::OPEN_UNIT, &extras, &[]));
                client.save(&path);
                let (diagnostics, elapsed) = client.diagnostics_nth(&path, version, 2);
                assert_eq!(diagnostics, Vec::<Value>::new(), "edit {edit} of step_{function} checks clean");
                elapsed
            })
            .collect::<Vec<u64>>()
    });
    assert_eq!(elapsed.len(), SUBSCRIBED_EDITS, "every edit was answered");
    if !wall_time_clause_runs(
        "r312_body_edit_with_build_loop_subscribed_to_every_declaration_under_50_ms",
        &Platform::real(),
    ) {
        return;
    }
    let slowest = p99(&mut elapsed) / NANOSECONDS_PER_MILLISECOND;
    assert!(slowest < SUBSCRIBED_EDIT_MS, "diagnostics after a subscribed body edit at p99 {slowest} ms");
}

// ------------------------------------------------------------------------------------------- the macro host process

/// Processes that start each child the server asks for as the real `nya` that `NYA_BIN` names, which `cargo xtask ci`
/// builds, record every start, and kill a child just before the `kill_at`th write to any child, counted from 1, as a
/// crash would, COMPILER_SPEC, Failure modes, macro host death.
struct HostProcesses {
    nya: PathBuf,
    kill_at: Option<u64>,
    writes: Arc<AtomicU64>,
    killed: Arc<AtomicU64>,
    started: Mutex<Vec<PathBuf>>,
}

impl HostProcesses {
    fn new(kill_at: Option<u64>) -> Self {
        let nya = RealEnvironment::new()
            .variable("NYA_BIN")
            .expect("NYA_BIN is unset: `cargo xtask test lsp` builds nya and sets it");
        Self {
            nya: PathBuf::from(nya),
            kill_at,
            writes: Arc::default(),
            killed: Arc::default(),
            started: Mutex::default(),
        }
    }

    fn started(&self) -> Vec<PathBuf> {
        self.started.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn killed(&self) -> u64 {
        self.killed.load(Ordering::SeqCst)
    }
}

impl Processes for HostProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{}: the server runs no process to its end", command.program.display()),
        ))
    }

    fn spawn(&self, command: &ProcessCommand) -> io::Result<Box<dyn Child>> {
        self.started.lock().unwrap_or_else(PoisonError::into_inner).push(command.program.clone());
        let real = ProcessCommand {
            program: self.nya.clone(),
            arguments: command.arguments.clone(),
            directory: command.directory.clone(),
            environment: command.environment.clone(),
        };
        let child = RealProcesses {}.spawn(&real)?;
        Ok(Box::new(KillingChild {
            child,
            kill_at: self.kill_at,
            writes: self.writes.clone(),
            killed: self.killed.clone(),
        }))
    }
}

struct KillingChild {
    child: Box<dyn Child>,
    kill_at: Option<u64>,
    writes: Arc<AtomicU64>,
    killed: Arc<AtomicU64>,
}

impl Child for KillingChild {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let write = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        if self.kill_at == Some(write) {
            self.child.kill()?;
            self.killed.fetch_add(1, Ordering::SeqCst);
        }
        self.child.write_all(bytes)
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.child.read(buffer)
    }

    fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }
}

/// A platform over `files` whose processes are `processes`; the server starts the macro host from the platform's
/// own executable path, which `processes` maps to `NYA_BIN`.
fn platform_with_host(files: &[(&str, &str)], processes: Arc<HostProcesses>) -> Platform {
    Platform { processes, ..platform_with(&project(files), Arc::new(RealClock::new())) }
}

/// The severity and 1-based line of each diagnostic, sorted.
fn severity_lines(diagnostics: &[Value]) -> Vec<(u64, u64)> {
    let mut lines: Vec<(u64, u64)> =
        diagnostics.iter().map(server_diagnostic).map(|(severity, _, line)| (severity, line)).collect();
    lines.sort_unstable();
    lines
}

const NATIVE_MACROS: &str = r#"scope main;

const meta := scope "std/meta";

const trapping := fn() -> meta.Code {
    unreachable();
};

const looping := fn() -> meta.Code {
    loop limit none {}
};

const forty_two := fn() -> meta.Code {
    let value: u64 = 42;
    return quote { $value };
};

const TRAPPED: u64 = trapping();
const LOOPED: u64 = looping();
const ANSWER: u64 = forty_two();

const answer := fn() -> u64 {
    return ANSWER;
};
"#;

/// The 1-based lines of the two failing uses and of `answer`'s `return`.
const TRAPPED_LINE: u64 = 18;
const LOOPED_LINE: u64 = 19;
const ANSWER_RETURN_LINE: usize = 23;

/// A trapping and a looping native macro in `nya lsp` each give one error at its use, inside the one macro host the
/// server started from its own executable, which survives both, and the server answers on: a hover after them, and the
/// same two errors after an edit that adds a working use, R-081, R-274, R-345.
#[test]
fn r081_trapping_and_looping_native_macros_are_diagnostics_in_one_macro_host() {
    let processes = Arc::new(HostProcesses::new(None));
    let platform = platform_with_host(&[("src/main.nl", NATIVE_MACROS)], processes.clone());
    let executable = platform.environment.executable_path().expect("the simulated executable path");
    let (opened, hover, edited) = session(&platform, |client| {
        client.open("src/main.nl", NATIVE_MACROS);
        let (opened, _) = client.diagnostics("src/main.nl", 1);
        let (hover, _) = client.hover("src/main.nl", ANSWER_RETURN_LINE - 1, "    return ".len());
        let edited_text = format!("{NATIVE_MACROS}\nconst AGAIN: u64 = forty_two();\n");
        client.change("src/main.nl", 2, &edited_text);
        let (edited, _) = client.diagnostics("src/main.nl", 2);
        (opened, hover, edited)
    });
    let expected = vec![(SEVERITY_ERROR, TRAPPED_LINE), (SEVERITY_ERROR, LOOPED_LINE)];
    assert_eq!(severity_lines(&opened), expected, "one error at each failing use: {opened:?}");
    let contents = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(contents.contains("u64"), "the server answers a hover after them: {hover}");
    assert_eq!(severity_lines(&edited), expected, "the same errors after the edit: {edited:?}");
    assert_eq!(processes.started(), vec![executable], "one macro host, started from nya itself, never restarted");
    assert_eq!(processes.killed(), 0);
}

const HOST_DEATH: &str = r#"scope main;

const meta := scope "std/meta";

const forty_two := fn() -> meta.Code {
    let value: u64 = 42;
    return quote { $value };
};

const seven := fn() -> meta.Code {
    let value: u64 = 7;
    return quote { $value };
};

const FIRST: u64 = forty_two();
const SECOND: u64 = seven();
const THIRD: u64 = forty_two() + seven();

const total := fn() -> u64 {
    return FIRST + SECOND + THIRD;
};
"#;

/// The 1-based lines of the three constants that use a macro, and the 1-based line of `total`'s `return`.
const HOST_DEATH_USE_LINES: [u64; 3] = [15, 16, 17];
const TOTAL_RETURN_LINE: usize = 20;
/// The writes to the host a seed may kill it before, counted from 1.
const HOST_DEATH_WRITES_MAX: u64 = 8;

/// The macro host killed at a seeded write, as a crash would, gives one error at the use it was expanding, the
/// server starts it once more and expands the other uses, and it answers a hover after; a seed whose write never
/// comes, if the host takes fewer writes than it draws, kills nothing, gives no error and starts one host. Some seed
/// kills, since the first write always comes; how many writes a session takes is the server's framing, so no count
/// of unkilled seeds is asserted, R-081, COMPILER_SPEC, Failure modes, macro host death.
#[test]
fn r081_macro_host_killed_at_a_seeded_step_is_a_diagnostic_and_restarted() {
    let test = SeededTest::new(
        "lsp",
        "language_server::r081_macro_host_killed_at_a_seeded_step_is_a_diagnostic_and_restarted",
        100,
    );
    let kills = AtomicU64::new(0);
    seeded_run(&test, |seed| {
        let kill_at = Random::from_seed(seed).below(HOST_DEATH_WRITES_MAX) + 1;
        let processes = Arc::new(HostProcesses::new(Some(kill_at)));
        let platform = platform_with_host(&[("src/main.nl", HOST_DEATH)], processes.clone());
        let executable = platform.environment.executable_path().map_err(|error| error.to_string())?;
        let (opened, hover) = session(&platform, |client| {
            client.open("src/main.nl", HOST_DEATH);
            let (opened, _) = client.diagnostics("src/main.nl", 1);
            let (hover, _) = client.hover("src/main.nl", TOTAL_RETURN_LINE - 1, "    return ".len());
            (opened, hover)
        });
        if !hover["contents"]["value"].as_str().unwrap_or_default().contains("u64") {
            return Err(format!("no hover after the host's death: {hover}"));
        }
        let lines = severity_lines(&opened);
        let started = processes.started();
        let one_error_at_a_use =
            matches!(lines.as_slice(), [(SEVERITY_ERROR, line)] if HOST_DEATH_USE_LINES.contains(line));
        match processes.killed() {
            1 if one_error_at_a_use && started == vec![executable.clone(); 2] => {
                kills.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            0 if lines.is_empty() && started == vec![executable.clone()] => Ok(()),
            killed => Err(format!("killed {killed}: the diagnostics {opened:?} and the starts {started:?}")),
        }
    });
    assert!(kills.load(Ordering::SeqCst) > 0, "some seed kills the host");
}

// --------------------------------------------------------------------------------- completion in a macro operand

const MACRO_OPERAND: &str = r#"scope main;

const meta := scope "std/meta";

const Player := struct { health: u64; speed: u64; };

const echoed := fn($value: meta.Code) -> meta.Code {
    return quote { $value };
};

const health_of := fn(player: Player) -> u64 {
    return echoed(player.health);
};
"#;

/// The 0-based line of `return echoed(player.health);`.
const OPERAND_LINE: usize = 11;

/// Completion after `player.` inside a macro's operand offers exactly the operand's fields, through the expansion,
/// R-255, R-272.
#[test]
fn r255_completion_inside_a_macro_operand_offers_the_operand_fields() {
    let platform = platform_with(&project(&[("src/main.nl", MACRO_OPERAND)]), Arc::new(RealClock::new()));
    let typing = MACRO_OPERAND.replace("echoed(player.health)", "echoed(player.)");
    let (clean, fields) = session(&platform, move |client| {
        client.open("src/main.nl", MACRO_OPERAND);
        let (clean, _) = client.diagnostics("src/main.nl", 1);
        client.change("src/main.nl", 2, &typing);
        let (fields, _) = client.completion_fields("src/main.nl", OPERAND_LINE, "    return echoed(player.".len());
        (clean, fields)
    });
    assert_eq!(clean, Vec::<Value>::new(), "the macro and its use check clean");
    assert_eq!(fields, ["health", "speed"], "the operand's fields");
}

// ------------------------------------------------------------------------------- one budget cold, warm, in nya lsp

/// `warm_up` memoizes per instance, so every call in `forever` after the first is a hit. Charged again on each hit,
/// R-080, the budget runs out at a call of `warm_up`, the frames `forever` and `warm_up` on the stack; a hit charging
/// nothing would leave `forever`'s loop alone to run it out, with no `warm_up` frame.
const BUDGET: &str = r#"scope main;

const warm_up := fn($count: u64) -> u64 {
    let mut index: u64 = 0;
    while index < count limit iterations 100_000 {
        index = index + 1;
    }
    return index;
};

const forever := fn() -> u64 {
    let mut total: u64 = 0;
    loop limit none {
        total = total + warm_up(1_000);
    }
};

const STUCK: u64 = forever();
"#;

const STUCK_LINE: u64 = 18;
const CACHE_DIRECTORY: &str = "/project/out/cache";

/// A constant past the step budget fails at the same point cold, warm from `out/cache/` and in `nya lsp`: one error
/// at `STUCK` whose call stack holds `forever` and `warm_up`, the memoized `warm_up` charged again on every hit, with
/// the same message in all three, R-080, R-081.
#[test]
fn r080_budget_error_is_the_same_cold_warm_and_in_the_server() {
    let platform = platform_with(&project(&[("main.nl", BUDGET)]), Arc::new(RealClock::new()));
    let path = format!("{ROOT}/main.nl");
    let (cold_code, cold) = command_diagnostics(&platform, &["check", &path]);
    assert_eq!((cold_code, cold.len()), (1, 1), "cold: one budget error: {cold:?}");
    assert_eq!((cold[0].1, cold[0].3), (SEVERITY_ERROR, STUCK_LINE), "cold: the error is at STUCK: {cold:?}");
    for frame in ["forever", "warm_up"] {
        assert!(cold[0].4.contains(frame), "cold: the call stack holds {frame}: {}", cold[0].4);
    }
    let cached = directory_files(platform.files.as_ref(), Path::new(CACHE_DIRECTORY)).unwrap_or_default();
    assert!(!cached.is_empty(), "the cold run filled out/cache/, so the next run is warm");
    let (warm_code, warm) = command_diagnostics(&platform, &["check", &path]);
    assert_eq!((warm_code, &warm), (cold_code, &cold), "warm equals cold");
    let served = session(&platform, |client| {
        client.open("main.nl", BUDGET);
        client.diagnostics("main.nl", 1).0
    });
    let served: Vec<(u64, String, u64)> = served.iter().map(server_diagnostic).collect();
    assert_eq!(served, vec![(cold[0].1, cold[0].2.clone(), cold[0].3)], "the server equals the build");
}

// -------------------------------------------------------------------------- build.nl fixtures, server and build

const SYSTEMS: &str = "scope systems;\n\nconst System := struct { phase: String; };\n";

const CYCLE_MAIN: &str = r#"scope main;

const meta := scope "std/meta";
const systems := scope "src/systems";

#systems.System.{ phase = "update" }
const tick := fn() {};

const registry := meta.scope_make(.{ ("tick", tick), ("count", meta.tagged_in(registry, systems.System).count) });

const main := fn() {
    registry.tick();
};
"#;

const PLAIN_BUILD: &str = r#"scope build;

const .{ build } := scope "std";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = "game", root = "src/main.nl" });
};
"#;

const PLAIN_MAIN: &str = "scope main;\n\nconst main := fn() {};\n";

const STALE_BUILD: &str = r#"scope build;

const .{ build, meta } := scope "std";
const systems := scope "src/systems";

#systems.System.{ phase = "late" }
const late_tick := fn() {};

const main := fn(builder: *mut build.Builder) {
    let game := build.add_executable(builder, .{ name = "game", root = "src/main.nl", round_limit = 3 });
    let mut checked_count: u64 = 0;
    for message in build.messages(builder, game) {
        switch message {
            case .checked: {
                checked_count = checked_count + 1;
                if checked_count == 1 {
                    let known := meta.tagged(systems.System);
                    build.add_scope(builder, "generated/first", meta.scope_make(.{ ("system_count", known.count) }));
                } else if checked_count == 2 {
                    build.add_scope(builder, "generated/late", meta.scope_make(.{ ("late_tick", late_tick) }));
                }
            };
            case _: {};
        }
    }
};
"#;

const FRAME_BUDGET: &str = r#"scope budget;

const meta := scope "std/meta";

const FrameBounded := struct { bytes_max: u64; };

const FrameBounded.check := fn(bound: *FrameBounded, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if let .function(function) := target.value {
        if function.frame_size_estimate > bound.bytes_max {
            let message := f"a frame of {function.frame_size_estimate} bytes, over {bound.bytes_max}";
            return meta.arena().copy(.{ meta.Diagnostic.error(target.span, message) });
        }
    }
    return .{};
};
"#;

const FRAME_MAIN: &str = r#"scope main;

const budget := scope "src/budget";

#budget.FrameBounded.{ bytes_max = 0 }
const heavy := fn(value: u64) -> u64 {
    let doubled := value * 2;
    return doubled;
};

const main := fn() {
    _ = heavy(1);
};
"#;

/// One fixture: its files, the file whose diagnostics both sides report, the error's 1-based line, the texts its
/// message names, and the 1-based line in that file of a further span the error carries, if any.
struct LoopFixture {
    name: &'static str,
    files: &'static [(&'static str, &'static str)],
    reported: &'static str,
    line: u64,
    named: &'static [&'static str],
    span_line: Option<u64>,
}

/// The 1-based line of the stale fixture's reader, `let known := meta.tagged(systems.System);` in round 1.
const STALE_READER_LINE: u64 = 17;

const LOOP_FIXTURES: &[LoopFixture] = &[
    LoopFixture {
        name: "a cycle through a constructed tagged scope",
        files: &[("build.nl", PLAIN_BUILD), ("src/main.nl", CYCLE_MAIN), ("src/systems.nl", SYSTEMS)],
        reported: "src/main.nl",
        line: 9,
        named: &["registry"],
        span_line: None,
    },
    LoopFixture {
        name: "the stale tagged-set error",
        files: &[("build.nl", STALE_BUILD), ("src/main.nl", PLAIN_MAIN), ("src/systems.nl", SYSTEMS)],
        reported: "build.nl",
        line: 20,
        named: &["System", "generated/late"],
        span_line: Some(STALE_READER_LINE),
    },
    LoopFixture {
        name: "a frame size check",
        files: &[("build.nl", PLAIN_BUILD), ("src/main.nl", FRAME_MAIN), ("src/budget.nl", FRAME_BUDGET)],
        reported: "src/main.nl",
        line: 6,
        named: &["over 0"],
        span_line: None,
    },
];

/// Each `build.nl` fixture gives one error, at the same line with the same message, in `nya build` and in `nya lsp`
/// after a save's loop: a cycle through a constructed tagged scope, R-175, R-243, a scope added after its tag's set was
/// read, R-260, the error naming the tag and the scope and carrying a span at the reader, the round-1 `meta.tagged`
/// read, and a tag check on `meta.Function.frame_size_estimate`, R-160, R-081. The server's diagnostics are the publish
/// after the save's loop, the second at version 1, COMPILER_SPEC, The message loop (compiler side).
#[test]
fn r260_build_loop_fixtures_alike_in_build_and_server() {
    for fixture in LOOP_FIXTURES {
        let platform = platform_with(&project(fixture.files), Arc::new(RealClock::new()));
        let (code, built) = command_diagnostics(&platform, &["build", ROOT]);
        assert_eq!((code, built.len()), (1, 1), "{}: nya build gives one error: {built:?}", fixture.name);
        let (path, severity, message, line, _) = built[0].clone();
        assert_eq!(
            (path, severity, line),
            (format!("{ROOT}/{}", fixture.reported), SEVERITY_ERROR, fixture.line),
            "{}: where nya build reports it",
            fixture.name
        );
        for text in fixture.named {
            assert!(message.contains(text), "{}: the message names `{text}`: {message}", fixture.name);
        }
        let event: Value = serde_json::from_str(&built[0].4).expect("the event is JSON");
        let further: Vec<(String, u64)> = event["spans"]
            .as_array()
            .map(|spans| {
                spans
                    .iter()
                    .filter(|span| span["primary"] != true)
                    .map(|span| {
                        let file = span["file"].as_str().unwrap_or_default().to_owned();
                        (file, span["line"].as_u64().unwrap_or(0))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let reported_file = format!("{ROOT}/{}", fixture.reported);
        let expected: Vec<(String, u64)> =
            fixture.span_line.map(|line| (reported_file.clone(), line)).into_iter().collect();
        assert_eq!(further, expected, "{}: the further spans of the error", fixture.name);
        let reported = fixture.reported;
        let opened = fixture.files.iter().find(|(file, _)| *file == reported).map(|(_, text)| *text).unwrap_or("");
        let served = session(&platform, move |client| {
            client.open(reported, opened);
            client.save(reported);
            client.diagnostics_nth(reported, 1, 2).0
        });
        let served: Vec<(u64, String, u64)> = served.iter().map(server_diagnostic).collect();
        assert_eq!(served, vec![(severity, message, line)], "{}: the server equals the build", fixture.name);
    }
}

// ------------------------------------------------------------------------------------- type constructor identity

/// The arguments the generator draws, each with its canonical key: a float by its bits, so `0.0` and `-0.0` differ, a
/// string and a slice by content, R-289, R-311.
const FLOAT_ARGUMENTS: &[(&str, &str)] =
    &[("0.0", "f0"), ("-0.0", "f-0"), ("0.5", "f0.5"), ("1.5e3", "f1500"), ("1500.0", "f1500"), ("-2.25", "f-2.25")];
const STRING_ARGUMENTS: &[(&str, &str)] = &[("\"\"", "s"), ("\"a\"", "sa"), ("\"ab\"", "sab"), ("\"\\u{61}\"", "sa")];
/// Array contents; two arrays of one content give one slice key.
const SLICE_CONTENTS: &[&str] = &["1, 2", "2, 1", "1, 2, 3"];
const IDENTITY_USES: usize = 4;
const IDENTITY_ARRAYS: usize = 3;

/// One generated program: its declarations after the scope line, and per use its block's index and canonical key.
struct IdentityProgram {
    blocks: Vec<String>,
    uses: Vec<(usize, String)>,
}

fn identity_program(random: &mut Random) -> IdentityProgram {
    let mut blocks = vec![
        "const Filter := struct(cutoff: f64) { gain: f64; };\n".to_owned(),
        "const Named := struct(label: String) { count: u64; };\n".to_owned(),
        "const Table := struct(weights: Slice(*u64)) { total: u64; };\n".to_owned(),
        "const unrelated := fn() -> u64 {\n    return 1;\n};\n".to_owned(),
    ];
    let arrays: Vec<usize> = (0..IDENTITY_ARRAYS).map(|_| random.below(SLICE_CONTENTS.len() as u64) as usize).collect();
    for (index, content) in arrays.iter().enumerate() {
        blocks.push(format!(
            "const WEIGHTS_{index}: u64[{}] = .{{ {} }};\n",
            SLICE_CONTENTS[*content].split(", ").count(),
            SLICE_CONTENTS[*content]
        ));
    }
    let mut uses = Vec::new();
    for use_index in 0..IDENTITY_USES {
        let (type_text, key) = match random.below(3) {
            0 => {
                let (text, key) = FLOAT_ARGUMENTS[random.below(FLOAT_ARGUMENTS.len() as u64) as usize];
                (format!("Filter({text})"), format!("Filter {key}"))
            }
            1 => {
                let (text, key) = STRING_ARGUMENTS[random.below(STRING_ARGUMENTS.len() as u64) as usize];
                (format!("Named({text})"), format!("Named {key}"))
            }
            _ => {
                let array = random.below(IDENTITY_ARRAYS as u64) as usize;
                (format!("Table(WEIGHTS_{array}[..])"), format!("Table {}", SLICE_CONTENTS[arrays[array]]))
            }
        };
        uses.push((blocks.len(), key));
        blocks.push(format!("const use_{use_index} := fn(value: {type_text}) -> u64 {{\n    return 0;\n}};\n"));
    }
    IdentityProgram { blocks, uses }
}

/// The source of `blocks` in `order`, and the 1-based line each block starts at.
fn identity_source(blocks: &[String], order: &[usize]) -> (String, Vec<u64>) {
    let mut source = "scope main;\n\n".to_owned();
    let mut lines = vec![0; blocks.len()];
    let mut line = 3;
    for index in order {
        lines[*index] = line;
        source.push_str(&blocks[*index]);
        source.push('\n');
        line += blocks[*index].lines().count() as u64 + 1;
    }
    (source, lines)
}

const IDENTITY_SOURCE_PATH: &str = "/project/main.nl";
const IDENTITY_FILE: &str = "main.nl";

/// The 0-based column of use `use_index`'s parameter `value`.
fn identity_column(use_index: usize) -> usize {
    format!("const use_{use_index} := fn(").len()
}

/// The stable symbol a cold `nya query type` gives each use's parameter `value`.
fn identity_symbols(source: &str, lines: &[u64], uses: &[(usize, String)]) -> Result<Vec<String>, String> {
    let platform = inputs::project_platform(&project(&[(IDENTITY_FILE, source)]));
    uses.iter()
        .enumerate()
        .map(|(use_index, (block, _))| {
            let at = format!("{IDENTITY_SOURCE_PATH}:{}:{}", lines[*block], identity_column(use_index) + 1);
            let (code, events) = command_events(&platform, &["query", "type", "-at", &at]);
            let symbol = events.iter().find_map(|event| event["type"].as_str().map(str::to_owned));
            match (code, symbol) {
                (0, Some(symbol)) => Ok(symbol),
                (code, _) => Err(format!("query type -at {at} exited {code} with {events:?}")),
            }
        })
        .collect()
}

/// The hover text of each use's parameter `value` in a running session.
fn identity_hovers(client: &mut Client, lines: &[u64], uses: &[(usize, String)]) -> Vec<String> {
    uses.iter()
        .enumerate()
        .map(|(use_index, (block, _))| {
            let line = lines[*block] as usize - 1;
            let (hover, _) = client.hover(IDENTITY_FILE, line, identity_column(use_index));
            hover["contents"]["value"].as_str().unwrap_or_default().to_owned()
        })
        .collect()
}

/// Type constructor calls over float, string and slice arguments keep their identity: equal canonical arguments give
/// one type and different ones two, `0.0` and `-0.0` among them, and every use's type is the same after the
/// metamorphic declaration shuffle, cold, and after an edit elsewhere, both cold and applied incrementally to the
/// warm database of one `nya lsp` session, on 10k seeds, R-071, R-311.
#[test]
fn r071_type_identity_unchanged_by_the_shuffle_and_an_edit_elsewhere() {
    let test = SeededTest::new(
        "lsp",
        "language_server::r071_type_identity_unchanged_by_the_shuffle_and_an_edit_elsewhere",
        10_000,
    );
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let program = identity_program(&mut random);
        let written: Vec<usize> = (0..program.blocks.len()).collect();
        let (source, lines) = identity_source(&program.blocks, &written);
        let symbols = identity_symbols(&source, &lines, &program.uses)?;
        for (first, (_, first_key)) in program.uses.iter().enumerate() {
            for (second, (_, second_key)) in program.uses.iter().enumerate() {
                if (first_key == second_key) != (symbols[first] == symbols[second]) {
                    return Err(format!(
                        "{first_key} and {second_key} give {} and {}",
                        symbols[first], symbols[second]
                    ));
                }
            }
        }
        let mut shuffled = written.clone();
        for index in (1..shuffled.len()).rev() {
            shuffled.swap(index, random.below(index as u64 + 1) as usize);
        }
        let (shuffled_source, shuffled_lines) = identity_source(&program.blocks, &shuffled);
        if identity_symbols(&shuffled_source, &shuffled_lines, &program.uses)? != symbols {
            return Err(format!("the shuffle {shuffled:?} changed a type"));
        }
        let mut edited = program.blocks.clone();
        edited[3] = format!("const unrelated := fn() -> u64 {{\n    return {};\n}};\n", random.below(1000) + 2);
        edited.push("const added := fn() -> f64 {\n    return 0.5;\n};\n".to_owned());
        let order: Vec<usize> = (0..edited.len()).collect();
        let (edited_source, edited_lines) = identity_source(&edited, &order);
        if identity_symbols(&edited_source, &edited_lines, &program.uses)? != symbols {
            return Err("an edit elsewhere changed a type, cold".to_owned());
        }
        let platform = inputs::project_platform(&project(&[(IDENTITY_FILE, &source)]));
        let uses = program.uses.clone();
        let (before, after) = session(&platform, move |client| {
            client.open(IDENTITY_FILE, &source);
            client.diagnostics(IDENTITY_FILE, 1);
            let before = identity_hovers(client, &lines, &uses);
            client.change(IDENTITY_FILE, 2, &edited_source);
            client.diagnostics(IDENTITY_FILE, 2);
            (before, identity_hovers(client, &edited_lines, &uses))
        });
        if before.iter().any(String::is_empty) || before != after {
            return Err(format!("the incremental edit changed a type: {before:?} then {after:?}"));
        }
        Ok(())
    });
}

// ------------------------------------------------------------------------------------------------- git imports

const ENGINE_URL: &str = "https://example.com/someone/engine";
const ENGINE_REPOSITORY: &str = "example.com/someone/engine";
const ENGINE_SOURCE: &str = "scope engine;\n\npub const value := fn() -> u64 {\n    return 1;\n};\n";
const ROOT_IMPORTING_ENGINE: &str = "scope main;\n\nconst engine := scope \"example.com/someone/engine@v1.0.0/engine\";\n\nconst main := fn() {\n    _ = engine.value();\n};\n";
/// The root's import line, 0-based as the protocol counts.
const ENGINE_IMPORT_LINE: u64 = 2;

/// `nya lsp` never fetches: with the engine missing under `vendor/`, the opened root gets one diagnostic at the import
/// naming the repository, whose one fix offers `nya build`, and the remote, which serves the tag, sees no fetch,
/// R-286, R-081.
#[test]
fn r286_the_language_server_never_fetches_and_offers_nya_build_at_the_import() {
    let remote = Arc::new(SimulatedGitRemote::new(Seed(0), GitFaults::NONE));
    let engine = GitEntry::File { bytes: ENGINE_SOURCE.as_bytes().to_vec(), executable: false };
    let commit = remote.commit_add(ENGINE_URL, vec![(b"engine.nl".to_vec(), engine)]);
    remote.tag_set(ENGINE_URL, "v1.0.0", commit);
    let files = project(&[("main.nl", ROOT_IMPORTING_ENGINE), (".git/HEAD", "ref: refs/heads/master\n")]);
    let platform = Platform { git: remote.clone(), ..platform_with(&files, Arc::new(RealClock::new())) };
    let (published, actions) = session(&platform, |client| {
        client.open("main.nl", ROOT_IMPORTING_ENGINE);
        let mut published = client.diagnostics("main.nl", 1).0;
        while published.is_empty() {
            published = client.diagnostics("main.nl", 1).0;
        }
        let context = json!({ "diagnostics": published.clone() });
        let range = published[0]["range"].clone();
        let params = json!({ "textDocument": { "uri": uri("main.nl") }, "range": range, "context": context });
        let (actions, _) = client.request("textDocument/codeAction", params);
        (published, actions)
    });
    assert_eq!(published.len(), 1, "one diagnostic for the missing repository: {published:?}");
    assert_eq!(published[0]["range"]["start"]["line"].as_u64(), Some(ENGINE_IMPORT_LINE), "at the import");
    let message = published[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains(ENGINE_REPOSITORY), "the diagnostic names the repository: {message}");
    let offered: Vec<&Value> = actions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|action| action["title"].as_str().is_some_and(|title| title.contains("nya build")))
        .collect();
    assert_eq!(offered.len(), 1, "one fix offers nya build: {actions}");
    assert_eq!(remote.fetches(), Vec::new(), "the server fetched nothing");
    let vendored = platform.files.read_dir(Path::new("/project/vendor")).unwrap_or_default();
    assert_eq!(vendored, Vec::<std::path::PathBuf>::new(), "nothing is cloned under vendor/");
}
// ------------------------------------------------------------------------------------------------------- platforms

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, and `files`.
fn platform_with_files(files: &[(&str, &str)]) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    for (path, text) in files {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    platform
}

/// The real environment of a project in `directory`, with the checkout's `lib/` as `NYA_LIB`.
struct ProjectEnvironment {
    directory: PathBuf,
    library: String,
}

impl Environment for ProjectEnvironment {
    fn arguments(&self) -> io::Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn variable(&self, name: &str) -> Option<String> {
        if name == "NYA_LIB" { Some(self.library.clone()) } else { RealEnvironment::new().variable(name) }
    }

    fn thread_count(&self) -> usize {
        RealEnvironment::new().thread_count()
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        Ok(self.directory.clone())
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        RealEnvironment::new().executable_path()
    }

    fn temporary_directory(&self) -> PathBuf {
        RealEnvironment::new().temporary_directory()
    }
}

/// The checkout's `lib/` as an absolute path.
fn checkout_library() -> String {
    let checkout = RealEnvironment::new().current_directory().expect("the test runs in the checkout");
    checkout.join("lib").to_string_lossy().into_owned()
}

/// A directory of its own under the target's temporary directory, removed when dropped.
struct ScratchDirectory {
    path: PathBuf,
}

impl ScratchDirectory {
    fn new(name: &str) -> Self {
        let scratch = Self { path: Path::new(env!("CARGO_TARGET_TMPDIR")).join(name) };
        scratch.remove();
        scratch
    }

    /// The real platform, its current directory this one.
    fn platform(&self) -> Platform {
        let environment = ProjectEnvironment { directory: self.path.clone(), library: checkout_library() };
        Platform { environment: Arc::new(environment), ..Platform::real() }
    }

    fn remove(&self) {
        let removed = Platform::real().processes.run(&ProcessCommand {
            program: "rm".into(),
            arguments: vec!["-rf".to_owned(), self.path.to_string_lossy().into_owned()],
            directory: None,
            environment: Vec::new(),
        });
        assert!(removed.is_ok_and(|output| output.code == Some(0)), "{} is removed", self.path.display());
    }
}

impl Drop for ScratchDirectory {
    fn drop(&mut self) {
        let _removed = Platform::real().processes.run(&ProcessCommand {
            program: "rm".into(),
            arguments: vec!["-rf".to_owned(), self.path.to_string_lossy().into_owned()],
            directory: None,
            environment: Vec::new(),
        });
    }
}

/// Every value `value` holds, depth first.
fn values_in(value: &Value) -> Vec<&Value> {
    let mut pending = vec![value];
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

/// Every value held under a key containing `needle` anywhere in `value`.
fn keyed<'value>(value: &'value Value, needle: &str) -> Vec<&'value Value> {
    values_in(value)
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(|fields| fields.iter().filter(|(key, _)| key.contains(needle)).map(|(_, held)| held))
        .collect()
}

/// Whether `text` holds `token` as a word of its own, never as digits inside a longer word such as `u64`.
fn holds_token(text: &str, token: &str) -> bool {
    text.split(|character: char| !(character.is_ascii_alphanumeric() || character == '_')).any(|word| word == token)
}

/// Every file under `directory` of `files`, its subdirectories included, an entry that does not read listed as one.
fn files_under(files: &dyn FileSystem, directory: &Path) -> Vec<PathBuf> {
    let mut pending = vec![directory.to_path_buf()];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        for path in files.read_dir(&directory).unwrap_or_default() {
            if files.read(&path).is_ok() { found.push(path) } else { pending.push(path) }
        }
    }
    found.sort();
    found
}

/// The files a session added to `files`, given every file it held before, but those under the server's own
/// `out/database/` and `out/cache/`, R-351, R-017.
fn files_added_but_the_servers(files: &dyn FileSystem, before: &[PathBuf]) -> Vec<PathBuf> {
    files_under(files, Path::new("/"))
        .into_iter()
        .filter(|path| !before.contains(path))
        .filter(|path| !path.starts_with("/project/out/database") && !path.starts_with("/project/out/cache"))
        .collect()
}

/// Every string `value` holds, joined by newlines.
fn text_of(value: &Value) -> String {
    values_in(value).into_iter().filter_map(Value::as_str).collect::<Vec<&str>>().join("\n")
}

// --------------------------------------------------------------------------------------------- in-process sessions

fn initialize_params(root_uri: &str) -> Value {
    json!({
        "processId": null,
        "rootUri": root_uri,
        "workspaceFolders": [{ "uri": root_uri, "name": "project" }],
        "capabilities": {},
    })
}

fn open_params(uri: &str, text: &str) -> Value {
    json!({ "textDocument": { "uri": uri, "languageId": "nya", "version": 1, "text": text } })
}

fn change_params(uri: &str, version: i32, text: &str) -> Value {
    json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] })
}

fn at_params(uri: &str, position: (u32, u32)) -> Value {
    json!({ "textDocument": { "uri": uri }, "position": position_json(position) })
}

/// A scripted client: `initialize` and `initialized` first, then what the test adds, then `shutdown` and `exit`.
struct RootedSession {
    messages: Vec<Message>,
    next_id: i32,
}

impl RootedSession {
    fn start(root_uri: &str) -> Self {
        let mut session = Self { messages: Vec::new(), next_id: 0 };
        session.request("initialize", initialize_params(root_uri));
        session.notify("initialized", json!({}));
        session
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.messages.push(Message::Notification(Notification { method: method.to_owned(), params }));
    }

    fn request(&mut self, method: &str, params: Value) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        self.messages.push(Message::Request(Request { id: id.into(), method: method.to_owned(), params }));
        id
    }

    /// Runs `cli::language_server` over the queued script to `exit` and reads back everything it sent.
    fn run(mut self, platform: &Platform) -> Transcript {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        let (server, client) = Connection::memory();
        for message in self.messages {
            client.sender.send(message).expect("the server's end is open while the script is queued");
        }
        let Connection { sender, receiver } = client;
        drop(sender);
        let exit_code = cli::language_server(server, platform);
        let mut responses = BTreeMap::new();
        let mut notifications = Vec::new();
        for message in receiver.try_iter() {
            match message {
                Message::Response(response) => {
                    let id: i32 = response.id.to_string().parse().expect("the client's ids are numbers");
                    responses.insert(id, serde_json::to_value(&response).expect("a response serializes"));
                }
                Message::Notification(notification) => {
                    notifications.push(serde_json::to_value(&notification).expect("a notification serializes"));
                }
                Message::Request(_) => {}
            }
        }
        crash_absent_assert(platform);
        assert_eq!(exit_code, EXIT_SUCCESS, "the server exits 0 after shutdown and exit, R-337");
        Transcript { responses, notifications }
    }
}

/// How long a live client waits for one message: a guard against a server that never answers, never a pace.
const PUBLISHING_WAIT: Duration = Duration::from_secs(120);

/// A client of `cli::language_server` while it runs.
struct PublishingClient {
    connection: Connection,
    next_id: i32,
    /// The diagnostics published per URI, newest last.
    published: BTreeMap<String, Vec<Value>>,
}

impl PublishingClient {
    fn notify(&self, method: &str, params: Value) {
        let message = Message::Notification(Notification { method: method.to_owned(), params });
        self.connection.sender.send(message).expect("the server reads while it runs");
    }

    fn receive(&mut self) -> Message {
        let message = match self.connection.receiver.recv_timeout(PUBLISHING_WAIT) {
            Ok(message) => message,
            Err(error) => panic!("the server sends on: {error}"),
        };
        if let Message::Notification(notification) = &message
            && notification.method == "textDocument/publishDiagnostics"
        {
            let uri = notification.params["uri"].as_str().expect("a publish names its URI").to_owned();
            self.published.entry(uri).or_default().push(notification.params.clone());
        }
        message
    }

    /// Sends a request and waits for its answer's result.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let message = Message::Request(Request { id: id.into(), method: method.to_owned(), params });
        self.connection.sender.send(message).expect("the server reads while it runs");
        loop {
            if let Message::Response(response) = self.receive()
                && response.id == id.into()
            {
                let response = serde_json::to_value(&response).expect("a response serializes");
                assert!(response.get("error").is_none(), "`{method}` failed: {response}");
                return response["result"].clone();
            }
        }
    }

    /// Waits for the next diagnostics published for `uri` and returns them.
    fn diagnostics_next(&mut self, uri: &str) -> Vec<Value> {
        let seen = self.published.get(uri).map_or(0, Vec::len);
        while self.published.get(uri).map_or(0, Vec::len) == seen {
            self.receive();
        }
        let published = &self.published[uri][seen];
        published["diagnostics"].as_array().expect("published diagnostics are an array").clone()
    }
}

/// Runs `cli::language_server` on `platform` as one job and `client` as another, on two workers, so the server serves
/// while `client` runs; `initialize` comes before `client`, `shutdown` and `exit` after it.
fn rooted_live_session<Answer: Send + 'static>(
    platform: &Platform,
    root_uri: &str,
    client: impl FnOnce(&mut PublishingClient) -> Answer + Send + 'static,
) -> Answer {
    let (server, connection) = Connection::memory();
    let exit_code = Arc::new(Mutex::new(None));
    let answer = Arc::new(Mutex::new(None));
    let (server_platform, server_exit, client_answer) = (platform.clone(), exit_code.clone(), answer.clone());
    let root_uri = root_uri.to_owned();
    ThreadExecutor::new(2).run(Box::new(move |spawner| {
        spawner.spawn(Box::new(move |_| {
            let code = cli::language_server(server, &server_platform);
            *server_exit.lock().expect("the exit code's lock") = Some(code);
        }));
        let mut live = PublishingClient { connection, next_id: 0, published: BTreeMap::new() };
        live.request("initialize", initialize_params(&root_uri));
        live.notify("initialized", json!({}));
        let result = client(&mut live);
        live.request("shutdown", Value::Null);
        live.notify("exit", Value::Null);
        *client_answer.lock().expect("the answer's lock") = Some(result);
    }));
    crash_absent_assert(platform);
    let code = exit_code.lock().expect("the exit code's lock").take();
    assert_eq!(code, Some(EXIT_SUCCESS), "the server exits 0 after shutdown and exit, R-337");
    answer.lock().expect("the answer's lock").take().expect("the client ran to its end")
}

// ------------------------------------------------------------------------------------------------------------ R-081

const IMPORT_URI: &str = "file:///project/main.nl";
/// A file importing a git package `vendor/` does not hold.
const IMPORT_SOURCE: &str = "scope main;

const engine := scope \"github.com/someone/engine@v1.0.0\";

pub const speed := fn() -> u64 {
    return engine.SPEED;
};
";

/// Processes that run nothing and record every command asked of them, by its program and arguments.
#[derive(Default)]
struct RecordedProcesses {
    commands: Mutex<Vec<String>>,
}

impl Processes for RecordedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let line = format!("{} {}", command.program.display(), command.arguments.join(" "));
        self.commands.lock().expect("the record's lock").push(line);
        Err(io::Error::other("the test's processes run nothing"))
    }
}

/// A git repository's smallest metadata, so `/project` is one and R-286 would fetch its import under `vendor/` as a
/// submodule rather than into the per-user cache.
const GIT_FILES: [(&str, &str); 2] = [
    ("/project/.git/HEAD", "ref: refs/heads/master\n"),
    ("/project/.git/config", "[core]\n\trepositoryformatversion = 0\n\tbare = false\n"),
];

#[test]
fn r081_server_never_fetches_and_reports_a_missing_vendor_repository() {
    let processes = Arc::new(RecordedProcesses::default());
    let [head, config] = GIT_FILES;
    let platform = platform_with_files(&[("/project/main.nl", IMPORT_SOURCE), head, config]);
    let platform = Platform { processes: processes.clone(), ..platform };
    let before = files_under(platform.files.as_ref(), Path::new("/"));
    let mut session = RootedSession::start(ROOT_URI);
    session.notify("textDocument/didOpen", open_params(IMPORT_URI, IMPORT_SOURCE));
    let transcript = session.run(&platform);
    let diagnostics = transcript.diagnostics_last(IMPORT_URI);
    let errors: Vec<&Value> =
        diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == SEVERITY_ERROR).collect();
    assert_eq!(errors.len(), 1, "one error, at the import: {diagnostics:?}");
    let import_line = position(IMPORT_SOURCE, "scope \"github.com", 0, 0).0;
    assert_eq!(errors[0]["range"]["start"]["line"], import_line, "the error stands at the import: {errors:?}");
    assert!(text_of(errors[0]).contains("nya build"), "the diagnostic offers `nya build`, R-286: {errors:?}");
    assert!(!platform.files.exists(Path::new("/project/vendor")), "the server cloned nothing into vendor/");
    let added = files_added_but_the_servers(platform.files.as_ref(), &before);
    assert_eq!(added, Vec::<PathBuf>::new(), "the server fetched nothing, into vendor/ or a per-user cache, R-286");
    let modules = platform.files.read(Path::new("/project/.gitmodules"));
    assert!(modules.is_err(), "the server added no submodule to the repository");
    let started = processes.commands.lock().expect("the record's lock").clone();
    assert_eq!(started, Vec::<String>::new(), "the server starts no process, no git clone or fetch");
}

const BUILD_URI: &str = "file:///project/build.nl";
const MAIN_URI: &str = "file:///project/src/main.nl";
/// A `build.nl` adding an executable and a request with an effect, a copy of a file into `dist/`.
const BUILD_SOURCE: &str = "//! build.nl
scope build;

const .{ build } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = \"ledger\", root = \"src/main.nl\" });
    build.copy_file(builder, \"src/main.nl\", \"dist/main.nl\");
};
";
/// A program whose output shows the value its build gave `AREA`.
const MAIN_SOURCE: &str = "scope main;

const io := scope \"std/io\";

pub const square := fn(value: u64) -> u64 {
    return value * value;
};

pub const AREA: u64 = square(7);

pub const main := fn() {
    if AREA == 49 {
        io.println(\"forty-nine\");
    } else {
        io.println(\"another\");
    }
};
";
/// What `MAIN_SOURCE` prints when its build evaluated `AREA` to 49.
const MAIN_OUTPUT: &str = "forty-nine\n";

#[test]
fn r081_server_values_constants_as_the_build_and_carries_out_no_builder_request() {
    let platform = platform_with_files(&[("/project/build.nl", BUILD_SOURCE), ("/project/src/main.nl", MAIN_SOURCE)]);
    let before = files_under(platform.files.as_ref(), Path::new("/"));
    let mut session = RootedSession::start(ROOT_URI);
    session.notify("textDocument/didOpen", open_params(BUILD_URI, BUILD_SOURCE));
    session.notify("textDocument/didOpen", open_params(MAIN_URI, MAIN_SOURCE));
    let hover = session.request("textDocument/hover", at_params(MAIN_URI, position(MAIN_SOURCE, "AREA:", 0, 0)));
    let transcript = session.run(&platform);
    assert_eq!(transcript.diagnostics_last(BUILD_URI), Vec::<Value>::new(), "build.nl checks in the server");
    assert_eq!(transcript.diagnostics_last(MAIN_URI), Vec::<Value>::new(), "src/main.nl checks in the server");
    let shown = text_of(transcript.result(hover));
    assert!(holds_token(&shown, "49"), "the server evaluates AREA to square(7): {shown}");
    let added = files_added_but_the_servers(platform.files.as_ref(), &before);
    assert_eq!(added, Vec::<PathBuf>::new(), "the server carries out no add_executable and no copy_file");
    let executables = files_under(platform.files.as_ref(), Path::new("/"))
        .into_iter()
        .filter(|path| path.file_stem().is_some_and(|stem| stem == "ledger"))
        .collect::<Vec<PathBuf>>();
    assert_eq!(executables, Vec::<PathBuf>::new(), "no `ledger` executable is written anywhere");

    let scratch = ScratchDirectory::new("lsp_build_value");
    let real = scratch.platform();
    for (path, text) in [("build.nl", BUILD_SOURCE), ("src/main.nl", MAIN_SOURCE)] {
        real.files.write(&scratch.path.join(path), text.as_bytes()).expect("the project is written");
    }
    let (code, events) = cli_events(&real, &["run", &scratch.path.to_string_lossy()]);
    assert_eq!(code, EXIT_SUCCESS, "nya run builds and runs the project: {events:?}");
    let outputs: Vec<&Value> = events.iter().filter(|event| event["event"] == "output").collect();
    assert_eq!(outputs.len(), 1, "one output event: {events:?}");
    assert_eq!(outputs[0]["text"], MAIN_OUTPUT, "the build evaluated AREA to the editor's 49");
    assert!(real.files.exists(&scratch.path.join("dist/main.nl")), "the build carries out the copy the server did not");
}

const TARGET_URI: &str = "file:///project/long_share.nl";
/// A constant that divides by zero only where `c_long` is 4 bytes, on Windows, and is 12 elsewhere, a number the source
/// does not hold.
const TARGET_SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

pub const LONG_SHARE: u64 = 48 / (meta.size_of(c_long) - 4);
";

#[test]
fn r081_server_checks_one_active_target() {
    let platform = platform_with_files(&[("/project/long_share.nl", TARGET_SOURCE)]);
    let mut session = RootedSession::start(ROOT_URI);
    session.notify("textDocument/didOpen", open_params(TARGET_URI, TARGET_SOURCE));
    let hover =
        session.request("textDocument/hover", at_params(TARGET_URI, position(TARGET_SOURCE, "LONG_SHARE", 0, 0)));
    let transcript = session.run(&platform);
    assert_eq!(
        transcript.diagnostics_last(TARGET_URI),
        Vec::<Value>::new(),
        "the server checks the host's target alone, where c_long is 8 bytes"
    );
    let shown = text_of(transcript.result(hover));
    assert!(holds_token(&shown, "12"), "LONG_SHARE is 48 / 4 on the host: {shown}");
}

const EDITED_PATH: &str = "/project/edited.nl";
const EDITED_URI: &str = "file:///project/edited.nl";
/// The declarations a seeded edit sequence rewrites: each slot one declaration by its name, with its variants, one of
/// each an error.
const EDIT_SLOTS: &[(&str, &[&str])] = &[
    ("base", &["pub const base: u64 = 3;", "pub const base: u32 = 3;", "pub const base: u64 = true;"]),
    (
        "grow",
        &[
            "pub const grow := fn(value: u64) -> u64 {\n    return value + base;\n};",
            "pub const grow := fn(value: u64) -> u64 {\n    return value * 2;\n};",
            "pub const grow := fn(value: u64) -> u64 {\n    return value + missing;\n};",
        ],
    ),
    ("LIMIT", &["pub const LIMIT: u64 = grow(4);", "pub const LIMIT: u64 = 10;", "pub const LIMIT: b8 = grow(4);"]),
];
/// Edits per seed of the generated test.
const EDIT_STEPS: usize = 12;

/// The file whose slot `index` holds its variant `chosen[index]`.
fn edited_text(chosen: &[usize]) -> String {
    let declarations: Vec<&str> =
        EDIT_SLOTS.iter().zip(chosen).map(|((_, variants), variant)| variants[*variant]).collect();
    format!("scope main;\n\n{}\n", declarations.join("\n\n"))
}

/// A diagnostic as both sides report it: its 1-based line, whether it is an error, and its message.
type Reported = (u64, bool, String);

fn reported_by_server(diagnostic: &Value) -> Reported {
    let line = diagnostic["range"]["start"]["line"].as_u64().expect("a range starts at a line") + 1;
    let message = diagnostic["message"].as_str().expect("a diagnostic has a message").to_owned();
    (line, diagnostic["severity"] == SEVERITY_ERROR, message)
}

/// The span of a `nya check` diagnostic marked `primary`, R-336.
fn span_primary(diagnostic: &Value) -> &Value {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    let primary: Vec<&Value> = spans.iter().filter(|span| span["primary"] == true).collect();
    assert_eq!(primary.len(), 1, "one span is primary: {diagnostic}");
    primary[0]
}

fn reported_by_check(diagnostic: &Value) -> Reported {
    let line = span_primary(diagnostic)["line"].as_u64().expect("a diagnostic's primary span has a line");
    let message = diagnostic["message"].as_str().expect("a diagnostic has a message").to_owned();
    (line, diagnostic["severity"] == "error", message)
}

#[test]
fn r081_server_equals_check_after_seeded_edits() {
    let test = SeededTest::new("lsp", "language_server::r081_server_equals_check_after_seeded_edits", 16);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut chosen = vec![0; EDIT_SLOTS.len()];
        let opened = edited_text(&chosen);
        let platform = platform_with_files(&[(EDITED_PATH, &opened)]);
        let mut session = RootedSession::start(ROOT_URI);
        session.notify("textDocument/didOpen", open_params(EDITED_URI, &opened));
        for step in 0..EDIT_STEPS {
            let slot = usize::try_from(random.below(EDIT_SLOTS.len() as u64)).expect("a slot fits usize");
            let variant = usize::try_from(random.below(EDIT_SLOTS[slot].1.len() as u64)).expect("fits usize");
            chosen[slot] = variant;
            let version = i32::try_from(step).expect("a step fits i32") + 2;
            session.notify("textDocument/didChange", change_params(EDITED_URI, version, &edited_text(&chosen)));
        }
        let last = edited_text(&chosen);
        let hovers: Vec<(&str, i32)> = EDIT_SLOTS
            .iter()
            .map(|(name, _)| {
                let at = position(&last, &format!("pub const {name}"), 0, "pub const ".len());
                (*name, session.request("textDocument/hover", at_params(EDITED_URI, at)))
            })
            .collect();
        let transcript = session.run(&platform);
        let mut served: Vec<Reported> =
            transcript.diagnostics_last(EDITED_URI).iter().map(reported_by_server).collect();
        served.sort();

        platform.files.write(Path::new(EDITED_PATH), last.as_bytes()).expect("the last revision is saved");
        let (_, events) = cli_events(&platform, &["check", EDITED_PATH]);
        let mut checked: Vec<Reported> =
            events.iter().filter(|event| event["event"] == "diagnostic").map(reported_by_check).collect();
        checked.sort();
        assert_eq!(served, checked, "the server's diagnostics are nya check's for {chosen:?}");

        for (name, hover) in hovers {
            let (line, column) = position(&last, &format!("pub const {name}"), 0, "pub const ".len());
            let at = format!("{EDITED_PATH}:{}:{}", line + 1, column + 1);
            let (_, events) = cli_events(&platform, &["query", "type", "-at", &at]);
            let answer: Vec<Value> = events
                .into_iter()
                .filter(|event| event["event"] != "diagnostic" && event["event"] != "summary")
                .collect();
            let types: Vec<&str> =
                answer.iter().flat_map(|event| keyed(event, "type")).filter_map(Value::as_str).collect();
            assert!(!types.is_empty(), "nya query type answers for {name}: {answer:?}");
            let shown = text_of(transcript.result(hover));
            assert!(shown.contains(types[0]), "the server's type of {name} is the build's `{}`: {shown}", types[0]);
        }
        Ok(())
    });
}

const HEAVY_PATH: &str = "/project/heavy.nl";
const HEAVY_URI: &str = "file:///project/heavy.nl";
/// A constant whose interpreted loop runs 20 million times, a function beside it, and the value it ends at,
/// the sum of `turn % 7` for every `turn` under 20 million, which the source does not hold. R-080 names a step budget
/// per top level evaluation but no number, so this assumes one above the loop's some 10^8 steps, TODO.md, Questions.
const HEAVY_SOURCE: &str = "scope main;

pub const heavy := fn() -> u64 {
    let mut total: u64 = 0;
    let mut turn: u64 = 0;
    while turn < 20000000 limit none {
        total += turn % 7;
        turn += 1;
    }
    return total;
};

pub const HEAVY: u64 = heavy();

pub const light := fn() -> u64 {
    return 7;
};
";
/// `HEAVY_SOURCE` after an edit to `light`'s body, the next revision.
const HEAVY_EDITED_SOURCE: &str = "scope main;

pub const heavy := fn() -> u64 {
    let mut total: u64 = 0;
    let mut turn: u64 = 0;
    while turn < 20000000 limit none {
        total += turn % 7;
        turn += 1;
    }
    return total;
};

pub const HEAVY: u64 = heavy();

pub const light := fn() -> u64 {
    return 8;
};
";
const HEAVY_VALUE: &str = "59999997";
/// How many times light's hover fits in a fresh evaluation of HEAVY at least: a server that evaluated HEAVY before
/// answering would take about as long as the evaluation.
const HOVER_FITS_IN_HEAVY: u64 = 10;

#[test]
fn r081_heavy_constant_never_blocks_a_request_and_a_cancelled_result_is_never_memoized() {
    let platform = platform_with_files(&[(HEAVY_PATH, HEAVY_SOURCE)]);
    let clock = Arc::new(RealClock::new());
    let session_clock = clock.clone();
    let (light_shown, light_ns, heavy_shown, published) = rooted_live_session(&platform, ROOT_URI, move |client| {
        let mut light_shown = Vec::new();
        let mut light_ns = Vec::new();
        let mut hover_light = |client: &mut PublishingClient, source: &str| {
            let light_at = position(source, "light", 0, 0);
            let started = session_clock.now_ns();
            light_shown.push(text_of(&client.request("textDocument/hover", at_params(HEAVY_URI, light_at))));
            light_ns.push(session_clock.now_ns() - started);
        };
        client.notify("textDocument/didOpen", open_params(HEAVY_URI, HEAVY_SOURCE));
        hover_light(client, HEAVY_SOURCE);
        client.notify("textDocument/didChange", change_params(HEAVY_URI, 2, HEAVY_EDITED_SOURCE));
        hover_light(client, HEAVY_EDITED_SOURCE);
        let heavy_at = position(HEAVY_EDITED_SOURCE, "HEAVY:", 0, 0);
        let heavy_shown = text_of(&client.request("textDocument/hover", at_params(HEAVY_URI, heavy_at)));
        let published = client.published.get(HEAVY_URI).cloned().unwrap_or_default();
        (light_shown, light_ns, heavy_shown, published)
    });
    for shown in &light_shown {
        assert!(shown.contains("u64"), "the hover answers light's type: {shown}");
    }
    let cancelled: Vec<&Value> = published
        .iter()
        .flat_map(|params| params["diagnostics"].as_array().into_iter().flatten())
        .filter(|diagnostic| text_of(diagnostic).to_lowercase().contains("cancel"))
        .collect();
    assert_eq!(cancelled, Vec::<&Value>::new(), "a cancelled evaluation is never a diagnostic");

    let fresh_platform = platform_with_files(&[(HEAVY_PATH, HEAVY_EDITED_SOURCE)]);
    let started = clock.now_ns();
    let (code, events) = cli_events(&fresh_platform, &["eval", "HEAVY", "-in", HEAVY_PATH]);
    let heavy_ns = clock.now_ns() - started;
    assert_eq!(code, EXIT_SUCCESS, "a fresh evaluation of HEAVY ends: {events:?}");
    let [opened_ns, edited_ns] = light_ns[..] else { panic!("light was hovered twice: {light_ns:?}") };
    assert!(
        opened_ns.saturating_mul(HOVER_FITS_IN_HEAVY) < heavy_ns,
        "light's hover after the open, {opened_ns} ns, never waits for HEAVY's evaluation, {heavy_ns} ns fresh"
    );
    assert!(
        edited_ns.saturating_mul(HOVER_FITS_IN_HEAVY) < heavy_ns,
        "light's hover after the edit, {edited_ns} ns, never waits for the cancelled evaluation, {heavy_ns} ns fresh"
    );
    let fresh = values_in(&Value::Array(events)).into_iter().any(|value| {
        value.as_u64().is_some_and(|number| number.to_string() == HEAVY_VALUE) || value.as_str() == Some(HEAVY_VALUE)
    });
    assert!(fresh, "nya eval gives HEAVY's value {HEAVY_VALUE}");
    assert!(
        holds_token(&heavy_shown, HEAVY_VALUE),
        "the next revision evaluates HEAVY again to the fresh value, never a cancelled memo: {heavy_shown}"
    );
}

// ------------------------------------------------------------------------------------------------------- R-312, R-351

/// The exit code of a program `nya check` reports errors in.
const EXIT_PROGRAM: u8 = 1;

/// A probe declaration of `base_type` whose value adds `addend`: an edit that changes a body or a summary.
fn probe_text(base_type: &str, addend: u64) -> String {
    format!(
        "\npub const probe_base: {base_type} = 1;\n\npub const probe_value := fn() -> {base_type} {{\n    return probe_base + {addend};\n}};\n"
    )
}

/// The corpus's line count where the wall-time clauses run, R-312, and elsewhere.
const CORPUS_LINES_REFERENCE: u64 = 1_000_000;
const CORPUS_LINES_SMALL: u64 = 20_000;
const ATTACHED_CHECK_MS: u64 = 200;
/// R-014's frontend budget: lines per second per core.
const FRONTEND_LINES_PER_S: u64 = 1_000_000;

/// `nya develop corpus -lines <lines> -seed 1` in `platform`'s current directory: the corpus directory and the first
/// file under it.
fn corpus_develop(platform: &Platform, lines: u64) -> (PathBuf, PathBuf) {
    let lines_text = lines.to_string();
    let (code, events) = cli_events(platform, &["develop", "corpus", "-lines", &lines_text, "-seed", "1"]);
    assert_eq!(code, EXIT_SUCCESS, "the corpus is written: {events:?}");
    let directory = platform.environment.current_directory().expect("the platform has a current directory");
    let corpus = directory.join("out").join("corpus");
    let mut pending = vec![corpus.clone()];
    let mut files = Vec::new();
    while let Some(directory) = pending.pop() {
        for path in platform.files.read_dir(&directory).expect("the corpus lists") {
            if path.extension().is_some_and(|extension| extension == "nl") {
                files.push(path);
            } else {
                pending.push(path);
            }
        }
    }
    files.sort();
    let first = files.into_iter().next().expect("the corpus holds a file");
    (corpus, first)
}

/// Nanoseconds in `ms` milliseconds.
const fn ms_ns(ms: u64) -> u64 {
    ms * 1_000_000
}

const ATTACH_SOURCE: &str = "scope main;

pub const total := fn(count: u64) -> u64 {
    return count + 1;
};
";
/// `ATTACH_SOURCE` after a body edit that adds a `b8` to a `u64`.
const ATTACH_EDITED_SOURCE: &str = "scope main;

pub const total := fn(count: u64) -> u64 {
    return count + true;
};
";

/// The diagnostics of a `nya check` run's events and its summary.
fn check_outcome(events: &[Value]) -> (Vec<Value>, Value) {
    let diagnostics = events.iter().filter(|event| event["event"] == "diagnostic").cloned().collect();
    let summary = events.last().expect("a check writes its summary").clone();
    assert_eq!((summary["event"].as_str(), summary["command"].as_str()), (Some("summary"), Some("check")));
    (diagnostics, summary)
}

/// Where `nya lsp` publishes its database for a project at `/project`, R-351.
const DATABASE_PATH: &str = "/project/out/database";

#[test]
fn r351_check_attaches_to_a_running_server_and_says_so() {
    let platform = platform_with_files(&[("/project/main.nl", ATTACH_SOURCE)]);
    let check_platform = platform.clone();
    let attached = rooted_live_session(&platform, ROOT_URI, move |client| {
        client.notify("textDocument/didOpen", open_params(IMPORT_URI, ATTACH_SOURCE));
        let first = client.diagnostics_next(IMPORT_URI);
        assert_eq!(first, Vec::<Value>::new(), "the file checks in the server: {first:?}");
        let published = check_platform.files.read_dir(Path::new(DATABASE_PATH)).unwrap_or_default();
        check_platform.files.write(Path::new("/project/main.nl"), ATTACH_EDITED_SOURCE.as_bytes()).expect("saved");
        (published, cli_events(&check_platform, &["check", "/project/main.nl"]))
    });
    let (published, (code, events)) = attached;
    assert!(!published.is_empty(), "the running server publishes its database under {DATABASE_PATH}, R-351");
    let (diagnostics, summary) = check_outcome(&events);
    assert_eq!(code, EXIT_PROGRAM, "the saved body edit is an error: {events:?}");
    assert_eq!(database_modes(&summary), vec!["attached"], "nya check attached to the server's database: {summary}");
    let edited_line = u64::from(position(ATTACH_EDITED_SOURCE, "count + true", 0, 0).0) + 1;
    assert_eq!(diagnostics.len(), 1, "one error: {diagnostics:?}");
    assert_eq!(span_primary(&diagnostics[0])["line"], edited_line, "the error stands at the edit: {diagnostics:?}");

    let (code, events) = cli_events(&platform, &["check", "/project/main.nl"]);
    let (cold_diagnostics, cold_summary) = check_outcome(&events);
    assert_eq!(code, EXIT_PROGRAM);
    assert_eq!(database_modes(&cold_summary), vec!["cold"], "without a server nya check runs cold: {cold_summary}");
    assert_eq!(cold_diagnostics, diagnostics, "attached and cold report the same diagnostics");
    assert!(cold_summary["time_ms"].is_u64(), "the cold summary carries its time, R-336: {cold_summary}");
    let budgets = keyed(&cold_summary, "budget");
    assert!(
        budgets
            .iter()
            .any(|budget| values_in(budget).into_iter().any(|value| value.as_u64() == Some(FRONTEND_LINES_PER_S))),
        "cold, nya check reports its time against R-014's frontend budget of {FRONTEND_LINES_PER_S} lines/s: {cold_summary}"
    );
}

/// The mode in octal and the file type `stat` gives `path`.
fn stat_mode_and_type(path: &Path) -> (String, String) {
    let output = Platform::real()
        .processes
        .run(&ProcessCommand {
            program: "stat".into(),
            arguments: vec!["-c".to_owned(), "%a %F".to_owned(), path.to_string_lossy().into_owned()],
            directory: None,
            environment: Vec::new(),
        })
        .expect("stat runs");
    assert_eq!(output.code, Some(0), "stat reads {}", path.display());
    let line = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let (mode, kind) = line.split_once(' ').unwrap_or_else(|| panic!("stat prints `<mode> <type>`: {line}"));
    (mode.to_owned(), kind.to_owned())
}

#[test]
fn r351_database_socket_is_owner_only_and_a_wrong_token_runs_check_cold() {
    let scratch = ScratchDirectory::new("lsp_database_owner_only");
    let platform = scratch.platform();
    let file = scratch.path.join("main.nl");
    platform.files.write(&file, ATTACH_SOURCE.as_bytes()).expect("the project is written");
    let uri = format!("file://{}", file.display());
    let root = format!("file://{}", scratch.path.display());
    let (check_platform, check_file, database) = (platform.clone(), file.clone(), scratch.path.join("out/database"));
    let (published, (code, events)) = rooted_live_session(&platform, &root, move |client| {
        client.notify("textDocument/didOpen", open_params(&uri, ATTACH_SOURCE));
        let first = client.diagnostics_next(&uri);
        assert_eq!(first, Vec::<Value>::new(), "the file checks in the server: {first:?}");
        let published: Vec<(PathBuf, String, String)> = check_platform
            .files
            .read_dir(&database)
            .unwrap_or_default()
            .into_iter()
            .map(|path| {
                let (mode, kind) = stat_mode_and_type(&path);
                (path, mode, kind)
            })
            .collect();
        for (path, _, kind) in &published {
            if kind == "regular file" {
                let token = check_platform.files.read(path).expect("the token reads");
                let wrong: Vec<u8> = token.iter().map(|byte| byte ^ 1).collect();
                check_platform.files.write(path, &wrong).expect("the token is overwritten in place");
            }
        }
        check_platform.files.write(&check_file, ATTACH_EDITED_SOURCE.as_bytes()).expect("saved");
        (published, cli_events(&check_platform, &["check", &check_file.to_string_lossy()]))
    });
    let sockets = published.iter().filter(|(_, _, kind)| kind == "socket").count();
    let tokens = published.iter().filter(|(_, _, kind)| kind == "regular file").count();
    assert_eq!(sockets, 1, "out/database holds the database's one socket, R-351: {published:?}");
    assert!(tokens > 0, "the token is a file beside the socket, R-353: {published:?}");
    for (path, mode, _) in &published {
        assert_eq!(mode, "600", "{} is owner-only, mode 0600, R-353", path.display());
    }
    let (diagnostics, summary) = check_outcome(&events);
    assert_eq!(code, EXIT_PROGRAM, "the saved body edit is an error: {events:?}");
    assert_eq!(
        database_modes(&summary),
        vec!["cold"],
        "the server refuses a connection presenting another token, so nya check runs cold and says so: {summary}"
    );
    assert_eq!(diagnostics.len(), 1, "cold, nya check reports the edit's one error: {diagnostics:?}");
}

#[test]
fn r351_attached_check_reports_a_body_edit_under_200_ms_on_the_corpus() {
    let name = "r351_attached_check_reports_a_body_edit_under_200_ms_on_the_corpus";
    let reference = harness::sim::wall_time_clause_runs(name, &Platform::real());
    let scratch = ScratchDirectory::new("lsp_attached_check");
    let platform = scratch.platform();
    let (corpus, file) = corpus_develop(&platform, if reference { CORPUS_LINES_REFERENCE } else { CORPUS_LINES_SMALL });
    let original = String::from_utf8(platform.files.read(&file).expect("the corpus file reads")).expect("UTF-8");
    let opened = format!("{original}{}", probe_text("u64", 1));
    let edited = format!("{original}{}", probe_text("u64", 1).replace("probe_base + 1", "probe_base + true"));
    platform.files.write(&file, opened.as_bytes()).expect("the probe is written");
    let uri = format!("file://{}", file.display());
    let root = format!("file://{}", corpus.display());
    let (check_platform, check_file, corpus_text) =
        (platform.clone(), file.clone(), corpus.to_string_lossy().into_owned());
    let clock = platform.clock.clone();
    let (elapsed_ns, events) = rooted_live_session(&platform, &root, move |client| {
        client.notify("textDocument/didOpen", open_params(&uri, &opened));
        let first = client.diagnostics_next(&uri);
        assert_eq!(first, Vec::<Value>::new(), "the corpus file with its probe checks: {first:?}");
        check_platform.files.write(&check_file, edited.as_bytes()).expect("the body edit is saved");
        let started = clock.now_ns();
        let (_, events) = cli_events(&check_platform, &["check", &corpus_text]);
        (clock.now_ns() - started, events)
    });
    let (diagnostics, summary) = check_outcome(&events);
    assert_eq!(database_modes(&summary), vec!["attached"], "nya check attached to the server's database: {summary}");
    let errors: Vec<&Value> = diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == "error").collect();
    assert_eq!(errors.len(), 1, "the body edit's one error: {diagnostics:?}");
    if reference {
        assert!(
            elapsed_ns < ms_ns(ATTACHED_CHECK_MS),
            "attached, nya check reports a body edit under {ATTACHED_CHECK_MS} ms from its start, R-351"
        );
    }
}

/// A value a later phase checks stops no other check of its body, and is still the error `nya check` refuses the program
/// with, R-081, at its declaration, once, until an edit takes it out.
#[test]
fn a_value_of_a_later_phase_is_one_error_at_its_declaration() {
    let clean = "scope main;\n\nconst g := fn() { };\n";
    for value in ["fn(n) { }", "p == p"] {
        let source = format!(
            "scope main;\n\nconst g := fn() {{ }};\nconst f := fn(p: P) {{\n    let x := {value};\n}};\n\
             const P := struct {{ x: u8; }};\n"
        );
        let platform = platform_with_std(Seed(0));
        let mut session = session_on(&source);
        session.change(SOURCE_URI, 2, clean);
        session.change(SOURCE_URI, 3, &source);
        let transcript = session.run(&platform);
        let shown = transcript.diagnostics_last(SOURCE_URI);
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        let (code, events) = cli_events(&platform, &["check", SOURCE_PATH]);
        assert_eq!(code, 2, "{value}: {events:?}");
        assert_eq!(shown.len(), 1, "{value}: {shown:?}");
        assert_eq!(range_start(&shown[0]["range"]).0, 3, "{value}: {shown:?}");
    }
}

/// A name declared twice, which `nya check` reports after the declarations, is one error of the server too, R-081,
/// until an edit renames it; an overload of a later phase is one error at its declaration, never a second on line 0.
#[test]
fn a_name_declared_twice_is_one_error_until_an_edit_renames_it() {
    let shown = |session: Session, platform: &Platform| {
        let transcript = session.run(platform);
        let diagnostics = transcript.diagnostics_last(SOURCE_URI);
        let shown =
            |each: &Value| (range_start(&each["range"]).0, each["message"].as_str().expect("a message").to_owned());
        diagnostics.iter().map(shown).collect::<Vec<_>>()
    };
    let constants = "scope main;\n\nconst f := 1;\nconst f := 1;\n";
    let functions = "scope main;\n\nconst f := fn() { };\nconst f := fn() { };\n";
    let later = "scope main;\n\nconst g := fn(x: f32) { };\nconst g := fn(x: f16) { };\n";
    let renamed = "scope main;\n\nconst f := 1;\nconst h := 1;\n";
    let twice = "a second function of one name in one scope, whose parameter and result types tell no use of it from the \
                 first";
    let (constant, overload) = ("`f` is declared twice in one scope", "not supported yet: P3");
    for (source, line, message, code) in
        [(constants, 3, constant, 1), (functions, 3, twice, 1), (later, 3, overload, 2)]
    {
        let platform = platform_with_std(Seed(0));
        let error = vec![(line, message.to_owned())];
        assert_eq!(shown(session_on(source), &platform), error, "{source}");
        platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
        assert_eq!(cli_events(&platform, &["check", SOURCE_PATH]).0, code, "{source}");

        let mut edited = session_on(source);
        edited.change(SOURCE_URI, 2, renamed);
        assert_eq!(shown(edited, &platform), [], "renamed: {source}");
        let mut edited = session_on(renamed);
        edited.change(SOURCE_URI, 2, source);
        assert_eq!(shown(edited, &platform), error, "declared twice by an edit: {source}");
    }
}

/// Hello, which has no errors, and files of `std/` that have some or import files that do.
const AGREEMENT_PATHS: &[&str] = &[
    SOURCE_PATH,
    "/toolchain/language/core.nl",
    "/toolchain/std/context.nl",
    "/toolchain/std/list.nl",
    "/toolchain/std/file.nl",
    "/toolchain/std/math/index.nl",
];

/// Each file's diagnostics with a code, sorted; a file without one is left out.
type FileDiagnostics = BTreeMap<String, Vec<(DiagnosticKey, String)>>;

/// `nya check`'s diagnostics of the program of `path`, by the file each primary span is in.
fn files_checked(platform: &Platform, path: &str) -> FileDiagnostics {
    let mut files = FileDiagnostics::new();
    for event in cli_events(platform, &["check", path]).1 {
        if event["event"] != "diagnostic" {
            continue;
        }
        let file = span_primary(&event)["file"].as_str().expect("a span names its file");
        let code = event["code"].as_str().expect("a diagnostic of `nya check` has a code");
        files.entry(file.to_owned()).or_default().push((check_diagnostic_key(&event), code.to_owned()));
    }
    files.values_mut().for_each(|diagnostics| diagnostics.sort());
    files
}

/// What a server that opens `path` alone publishes last of each file.
fn files_published(platform: &Platform, path: &str) -> FileDiagnostics {
    let text = platform.files.read(Path::new(path)).expect("the file reads");
    let mut session = Session::start();
    session.open(&format!("file://{path}"), &String::from_utf8(text).expect("the file is UTF-8"));
    let mut files = FileDiagnostics::new();
    for notification in session.run(platform).notifications {
        if notification["method"] != "textDocument/publishDiagnostics" {
            continue;
        }
        let uri = notification["params"]["uri"].as_str().expect("a published file has a URI");
        let file = uri.strip_prefix("file://").expect("a file's URI");
        let mut diagnostics = Vec::new();
        for shown in notification["params"]["diagnostics"].as_array().expect("published diagnostics are an array") {
            // What waits for a later phase has no code, and `nya check` writes it to standard error, R-336.
            if let Some(code) = shown["code"].as_str() {
                diagnostics.push((lsp_diagnostic_key(shown), code.to_owned()));
            }
        }
        diagnostics.sort();
        files.insert(file.to_owned(), diagnostics);
    }
    files.retain(|_, diagnostics| !diagnostics.is_empty());
    files
}

/// Of every file of a program the server publishes what `nya check` reports in that file, R-081, R-402.
#[test]
fn every_file_of_a_program_is_published_as_nya_check_reports_it() {
    let platform = platform_with_std(Seed(0));
    let hello = Platform::real().files.read(Path::new("examples/hello/main.nl")).expect("hello reads");
    platform.files.write(Path::new(SOURCE_PATH), &hello).expect("the simulated file system writes");
    let mut files_with_diagnostics = 0;
    for path in AGREEMENT_PATHS {
        let checked = files_checked(&platform, path);
        assert_eq!(files_published(&platform, path), checked, "{path}");
        files_with_diagnostics += checked.len();
    }
    assert!(files_with_diagnostics > 0, "no program has a diagnostic, so nothing was compared");
}
