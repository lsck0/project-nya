//! P2's gate for `nya query` `type`, `definition`, `references` and `symbols`, R-340, through `cli::run` on the
//! simulated platform. An answer's shape is the query table's, so these tests read its values wherever they stand:
//! every string, and every span in R-336's form. P5's gate for `nya query expand`, `callers`, `callees`, `layout`,
//! `effects` and `tagged`, `nya eval` and `nya mcp`, R-001, R-340, through `cli::run` and `cli::mcp_serve`, reads every
//! number under a key the requirement names as well.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use fuzz::checkout::std_write;
use harness::sim::{Faults, Platform, RealClock, Seed, SimulatedConsole, SimulatedEnvironment};
use serde_json::{Value, json};

use super::commands::platform_with_std as platform_with;

const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const SOURCE_PATH: &str = "/project/main.nl";
/// Two overloads of `pick`, a function used twice, a local read inside an `if`, the prelude's expansion.
const SOURCE: &str = "scope main;

pub const Price := struct {
    cents: u64;
};

pub const Coupon := struct {
    percent: u64;
};

pub const pick := fn(price: Price) -> Price {
    return price;
};

pub const pick := fn(coupon: Coupon) -> Coupon {
    return coupon;
};

pub const origin := fn() -> Price {
    return .{ cents = 0 };
};

pub const choose := fn(flag: b8) -> Price {
    let fallback := origin();
    let mut chosen: Price = pick(origin());
    if flag {
        chosen = fallback;
    }
    return chosen;
};
";
const PICK_PRICE: &str = "main.pick(main.Price) -> main.Price";
const PICK_COUPON: &str = "main.pick(main.Coupon) -> main.Coupon";
const ORIGIN: &str = "main.origin() -> main.Price";

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, and `SOURCE`.
fn platform_with_source() -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    platform.files.write(Path::new(SOURCE_PATH), SOURCE.as_bytes()).expect("the simulated file system writes");
    platform
}

/// The 1-based line and column of the `occurrence`th match of `needle` in `SOURCE`, plus `offset` bytes, and its byte
/// offset.
fn location(needle: &str, occurrence: usize, offset: usize) -> (u64, u64, u64) {
    let start = SOURCE
        .match_indices(needle)
        .nth(occurrence)
        .unwrap_or_else(|| panic!("`{needle}` occurs {} times", occurrence + 1))
        .0
        + offset;
    let before = &SOURCE[..start];
    let line = before.matches('\n').count() + 1;
    let column = start - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
    let widen = |value: usize| u64::try_from(value).expect("fits u64");
    (widen(line), widen(column), widen(start))
}

fn at(needle: &str, occurrence: usize, offset: usize) -> String {
    let (line, column, _) = location(needle, occurrence, offset);
    format!("{SOURCE_PATH}:{line}:{column}")
}

/// `nya query <words> -format json`: the answer's events and the summary, every line of the output one event of R-336's
/// envelope and the last one the summary of a successful `query`.
fn query_run(words: &[&str]) -> (Vec<Value>, Value) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_source() };
    let mut arguments = vec!["query".to_owned()];
    arguments.extend(words.iter().map(|word| (*word).to_owned()));
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8(console.output()).expect("the output is UTF-8");
    assert_eq!(code, 0, "nya query {words:?} answers: {output}");
    let mut events: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("a JSON line: {line}")))
        .collect();
    for event in &events {
        assert_eq!(event["nya"], 1, "every event carries the versioned envelope: {event}");
    }
    let summary = events.pop().expect("a run writes its summary");
    assert_eq!((summary["event"].as_str(), summary["command"].as_str()), (Some("summary"), Some("query")));
    assert_eq!(summary["exit_code"], 0);
    assert!(!events.is_empty(), "an answer comes before the summary");
    (events, summary)
}

/// The answer of `nya query <words>`, its summary checked and dropped.
fn query(words: &[&str]) -> Vec<Value> {
    query_run(words).0
}

/// Every value an answer holds, depth first.
fn values(events: &[Value]) -> Vec<&Value> {
    let mut pending: Vec<&Value> = events.iter().collect();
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

fn strings(events: &[Value]) -> BTreeSet<&str> {
    values(events).into_iter().filter_map(Value::as_str).collect()
}

/// Every span of `SOURCE_PATH` an answer holds, in R-336's form: its 1-based line and column, byte start and end.
fn spans(events: &[Value]) -> BTreeSet<(u64, u64, u64, u64)> {
    values(events)
        .into_iter()
        .filter(|value| value["file"].as_str().is_some_and(|file| file.ends_with("main.nl")))
        .filter_map(|span| {
            Some((
                span["line"].as_u64()?,
                span["column"].as_u64()?,
                span["byte_start"].as_u64()?,
                span["byte_end"].as_u64()?,
            ))
        })
        .collect()
}

#[test]
fn r340_query_type_names_the_checked_type_span_and_chosen_overload() {
    let (line, column, byte_start) = location("= fallback;", 0, 2);
    let answer = query(&["type", "-at", &at("= fallback;", 0, 2)]);
    assert!(strings(&answer).contains("main.Price"), "`fallback` checks as `main.Price`: {answer:?}");
    let byte_end = byte_start + u64::try_from("fallback".len()).expect("fits u64");
    assert!(spans(&answer).contains(&(line, column, byte_start, byte_end)), "the span is the use: {answer:?}");

    let answer = query(&["type", "-at", &at("pick(origin())", 0, 0)]);
    let found = strings(&answer);
    assert!(found.contains(PICK_PRICE), "the overload over `Price` is chosen: {answer:?}");
    assert!(!found.contains(PICK_COUPON), "the overload over `Coupon` is not: {answer:?}");
}

#[test]
fn r340_query_definition_reaches_through_expansions() {
    let answer = query(&["definition", "-at", &at("= fallback;", 0, 2)]);
    let (line, column, byte_start) = location("let fallback", 0, 4);
    let byte_end = byte_start + u64::try_from("fallback".len()).expect("fits u64");
    assert!(
        spans(&answer).contains(&(line, column, byte_start, byte_end)),
        "a use inside `if`'s block leads to the name its `let` binds: {answer:?}"
    );
}

#[test]
fn r340_query_references_lists_every_use_by_stable_symbol() {
    let answer = query(&["references", ORIGIN]);
    let found: BTreeSet<(u64, u64)> = spans(&answer).iter().map(|span| (span.0, span.1)).collect();
    let declaration_line = location("origin :=", 0, 0).0;
    let uses: BTreeSet<(u64, u64)> = [location("origin();", 0, 0), location("(origin())", 0, 1)]
        .into_iter()
        .map(|(line, column, _)| (line, column))
        .collect();
    assert!(found.is_superset(&uses), "both uses of `origin`: {answer:?}");
    let others: Vec<&(u64, u64)> = found.difference(&uses).filter(|span| span.0 != declaration_line).collect();
    assert!(others.is_empty(), "nothing but the uses and the declaration: {others:?}");
}

#[test]
fn r340_query_symbols_lists_stable_symbols_matching_a_pattern() {
    let answer = query(&["symbols", "pick"]);
    let found = strings(&answer);
    assert!(found.contains(PICK_PRICE) && found.contains(PICK_COUPON), "both overloads of `pick`: {answer:?}");
    assert!(!found.iter().any(|text| text.contains("origin") || text.contains("choose")), "only `pick`: {answer:?}");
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

#[test]
fn r351_query_without_a_server_runs_cold_and_says_so() {
    let (answer, summary) = query_run(&["type", "-at", &at("= fallback;", 0, 2)]);
    assert!(strings(&answer).contains("main.Price"), "a cold run answers as a warm one would: {answer:?}");
    assert_eq!(database_modes(&summary), vec!["cold"], "no server publishes a database, so the run is cold: {summary}");
}
const EXIT_SUCCESS: u8 = 0;
const EXIT_PROGRAM: u8 = 1;
/// A struct to lay out, two generic structs of opposite variance, a template, a call graph without operators in the
/// functions queried, a constant, two tagged functions and one untagged, a function that never ends, one reaching a C
/// import, a registry call through a table of function values, R-263, and a function passed to a `$` parameter, R-053.
const GRAPH_SOURCE: &str = "scope main;

const meta := scope \"std/meta\";

@c_import(.{ library = \"c\" }) const abs: fn(value: c_int) -> c_int;

pub const Route := struct {
    path: String;
};

pub const Entry := struct {
    tag: u8;
    count: u32;
    next: ?*Entry;
};

pub const Holder := struct(T: type) {
    value: T;
};

pub const Cell := struct(T: type) {
    slot: *mut T;
};

pub const (twice {_}) := fn($body: meta.Code) -> meta.Code {
    return quote {
        $body;
        $body;
    };
};

pub const double := fn(value: u64) -> u64 {
    return value * 2;
};

pub const increment := fn(value: u64) -> u64 {
    return value + 1;
};

pub const step := fn(value: u64) -> u64 {
    return increment(double(value));
};

pub const run := fn() -> u64 {
    return step(double(3));
};

pub const square := fn(value: u64) -> u64 {
    return value * value;
};

pub const AREA: u64 = square(7);

pub const count_twice := fn() -> u64 {
    let mut count: u64 = 0;
    twice {
        count += 1;
    }
    return count;
};

#Route.{ path = \"/health\" }
pub const health := fn() -> u64 {
    return 200;
};

#Route.{ path = \"/ready\" }
pub const ready := fn() -> u64 {
    return 204;
};

pub const unrouted := fn() -> u64 {
    return 404;
};

pub const spin := fn() -> u64 {
    let mut turns: u64 = 1;
    while turns > 0 limit none {
        turns = turns | 1;
    }
    return turns;
};

pub const absolute := fn() -> c_int {
    return abs(-1);
};

pub const Handler := struct {
    function: fn(value: u64) -> u64;
};

pub const HANDLERS: Handler[_] = .{ .{ function = double }, .{ function = increment } };

pub const dispatch := fn(index: u64, value: u64) -> u64 {
    return HANDLERS[index].function(value);
};

pub const triple := fn(value: u64) -> u64 {
    return value * 3;
};

pub const apply := fn($transform: fn(value: u64) -> u64, value: u64) -> u64 {
    return transform(value);
};

pub const apply_triple := fn() -> u64 {
    return apply(triple, 5);
};
";
const DOUBLE: &str = "main.double(u64) -> u64";
const INCREMENT: &str = "main.increment(u64) -> u64";
const STEP: &str = "main.step(u64) -> u64";
const RUN: &str = "main.run() -> u64";
const HEALTH: &str = "main.health() -> u64";
const READY: &str = "main.ready() -> u64";
const DISPATCH: &str = "main.dispatch(u64, u64) -> u64";
const TRIPLE: &str = "main.triple(u64) -> u64";
const APPLY_TRIPLE: &str = "main.apply_triple() -> u64";
/// The prefix of every instance of `apply`'s symbol, which appends its compile time arguments, R-025, R-065.
const APPLY_INSTANCE: &str = "main.apply(";

/// A program driven by `build.nl`, R-008, which grants `src/main.nl` the C library its `@c_import` reaches, R-130.
const BUILD_SOURCE: &str = "//! build.nl
scope build;

const .{ build } := scope \"std\";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = \"ledger\", root = \"src/main.nl\" });
    build.grant(builder, \"src/main.nl\", .{ \"c/c\" });
};
";
const LEDGER_SOURCE: &str = "scope main;

@c_import(.{ library = \"c\" }) const abs: fn(value: c_int) -> c_int;

pub const measure := fn() -> u64 {
    _ = abs(-3);
    return 3;
};

pub const halve := fn(value: u64) -> u64 {
    return value / 2;
};

pub const main := fn() {
    _ = measure();
    _ = halve(4);
};
";

fn graph_platform() -> Platform {
    platform_with(&[(SOURCE_PATH, GRAPH_SOURCE)])
}

/// `nya <words> -format json` on `platform`: the exit code and every event, each line one event of R-336's envelope.
fn run_json(platform: &Platform, words: &[&str]) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    arguments.extend(["-format".to_owned(), "json".to_owned()]);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8(console.output()).expect("the output is UTF-8");
    let events: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("a JSON line: {line}")))
        .collect();
    for event in &events {
        assert_eq!(event["nya"], 1, "every event carries the versioned envelope: {event}");
    }
    (code, events)
}

/// The answer of a successful `nya <words>`: every event before the summary, which names the command and exit 0.
fn answer(platform: &Platform, words: &[&str]) -> Vec<Value> {
    let (code, mut events) = run_json(platform, words);
    assert_eq!(code, EXIT_SUCCESS, "nya {words:?} answers: {events:?}");
    let summary = events.pop().expect("a run writes its summary");
    assert_eq!((summary["event"].as_str(), summary["command"].as_str()), (Some("summary"), Some(words[0])));
    assert!(!events.is_empty(), "nya {words:?}: an answer comes before the summary");
    events
}

/// The stable function symbols of the program's own scope an answer names, R-025, but `queried`.
fn function_symbols<'answer>(events: &'answer [Value], queried: &str) -> BTreeSet<&'answer str> {
    strings(events)
        .into_iter()
        .filter(|text| text.starts_with("main.") && text.contains('(') && *text != queried)
        .collect()
}

/// The values an answer holds under any key containing `needle`.
fn values_keyed<'answer>(events: &'answer [Value], needle: &str) -> Vec<&'answer Value> {
    values(events)
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(|fields| fields.iter().filter(|(key, _)| key.contains(needle)).map(|(_, value)| value))
        .collect()
}

/// The 1-based line and column of the `occurrence`th match of `needle` in `GRAPH_SOURCE`.
fn graph_location(needle: &str, occurrence: usize) -> (u64, u64) {
    let start = GRAPH_SOURCE
        .match_indices(needle)
        .nth(occurrence)
        .unwrap_or_else(|| panic!("`{needle}` occurs {} times", occurrence + 1))
        .0;
    let before = &GRAPH_SOURCE[..start];
    let line = before.matches('\n').count() + 1;
    let column = start - before.rfind('\n').map_or(0, |newline| newline + 1) + 1;
    (u64::try_from(line).expect("fits u64"), u64::try_from(column).expect("fits u64"))
}

/// Whether `value` is a span of R-336's form, an object naming its file and line.
fn is_span(value: &Value) -> bool {
    value["file"].is_string() && value["line"].is_u64()
}

/// The 1-based lines of every span of `SOURCE_PATH` an answer holds, R-336's form.
fn span_lines(events: &[Value]) -> BTreeSet<u64> {
    values(events)
        .into_iter()
        .filter(|value| is_span(value) && value["file"].as_str().is_some_and(|file| file.ends_with("main.nl")))
        .filter_map(|span| span["line"].as_u64())
        .collect()
}

/// Every string an answer holds outside its spans, whose `text` quotes the source a token came from.
fn strings_outside_spans(events: &[Value]) -> Vec<&str> {
    let mut pending: Vec<&Value> = events.iter().collect();
    let mut found = Vec::new();
    while let Some(value) = pending.pop() {
        match value {
            Value::String(text) => found.push(text.as_str()),
            Value::Object(fields) if !is_span(value) => pending.extend(fields.values()),
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    found
}

#[test]
fn r001_query_expand_shows_the_expansion_with_the_origins_of_its_tokens() {
    let platform = graph_platform();
    let (line, column) = graph_location("twice {\n", 0);
    let at = format!("{SOURCE_PATH}:{line}:{column}");
    let expansion = answer(&platform, &["query", "expand", "-at", &at]);
    let copies: usize = strings_outside_spans(&expansion).iter().map(|part| part.matches("count += 1").count()).sum();
    assert_eq!(copies, 2, "the template places its block operand twice: {expansion:?}");
    let lines = span_lines(&expansion);
    let operand = graph_location("count += 1", 0).0;
    assert!(lines.contains(&operand), "an operand's token keeps the user's span, R-273: {lines:?}");
    let placed = [graph_location("$body;", 0).0, graph_location("$body;", 1).0];
    assert!(
        placed.iter().any(|line| lines.contains(line)),
        "a template's token keeps its definition's span: {lines:?}"
    );
}

/// The marks an answer gives the one edge naming `symbol`: every string and every key holding `true` of the one object
/// holding `symbol` as a value of its own, but `symbol`.
fn edge_marks<'answer>(events: &'answer [Value], symbol: &str) -> BTreeSet<&'answer str> {
    let edges: Vec<&serde_json::Map<String, Value>> = values(events)
        .into_iter()
        .filter_map(Value::as_object)
        .filter(|fields| fields.values().any(|value| value.as_str() == Some(symbol)))
        .collect();
    assert_eq!(edges.len(), 1, "one edge names {symbol}, its marks beside it: {events:?}");
    edges[0]
        .iter()
        .filter_map(|(key, value)| match value {
            Value::String(text) => Some(text.as_str()),
            Value::Bool(true) => Some(key.as_str()),
            _ => None,
        })
        .filter(|text| *text != symbol)
        .collect()
}

fn marked_registry(marks: &BTreeSet<&str>) -> bool {
    marks.iter().any(|mark| mark.contains("registry"))
}

fn marked_comptime(marks: &BTreeSet<&str>) -> bool {
    marks.iter().any(|mark| mark.contains('$'))
}

#[test]
fn r340_query_callers_and_callees_give_the_exact_call_graph() {
    let platform = graph_platform();
    let callers = answer(&platform, &["query", "callers", DOUBLE]);
    assert_eq!(
        function_symbols(&callers, DOUBLE),
        BTreeSet::from([STEP, RUN, DISPATCH]),
        "the callers of double: {callers:?}"
    );
    let callers = answer(&platform, &["query", "callers", INCREMENT]);
    assert_eq!(
        function_symbols(&callers, INCREMENT),
        BTreeSet::from([STEP, DISPATCH]),
        "the callers of increment: {callers:?}"
    );
    let callees = answer(&platform, &["query", "callees", STEP]);
    assert_eq!(
        function_symbols(&callees, STEP),
        BTreeSet::from([DOUBLE, INCREMENT]),
        "the callees of step: {callees:?}"
    );
    let callees = answer(&platform, &["query", "callees", RUN]);
    assert_eq!(function_symbols(&callees, RUN), BTreeSet::from([DOUBLE, STEP]), "the callees of run: {callees:?}");
}

/// `GRAPH_SOURCE` with a declaration after every other that does not parse.
fn source_broken() -> String {
    format!("{GRAPH_SOURCE}\npub const broken := fn( {{\n")
}

/// Whether an answer is flagged `stale`: a `stale` key holding `true`, or the word `stale` as a value.
fn flagged_stale(events: &[Value]) -> bool {
    values(events).into_iter().any(|value| value.get("stale") == Some(&Value::Bool(true)) || value == "stale")
}

#[test]
fn r340_query_on_unparsed_file_answers_stale() {
    let platform = graph_platform();
    let (code, _) = run_json(&platform, &["check", SOURCE_PATH]);
    assert_eq!(code, EXIT_SUCCESS, "the file checks before the edit");
    let fresh = answer(&platform, &["query", "callers", DOUBLE]);
    assert!(!flagged_stale(&fresh), "an answer from a tree that parses is not stale: {fresh:?}");

    platform.files.write(Path::new(SOURCE_PATH), source_broken().as_bytes()).expect("the edit is written");
    let (code, _) = run_json(&platform, &["check", SOURCE_PATH]);
    assert_eq!(code, EXIT_PROGRAM, "the edited file does not parse");
    let (_, events) = run_json(&platform, &["query", "callers", DOUBLE]);
    let summary = events.last().expect("a run writes its summary");
    assert_eq!(summary["event"], "summary", "the last event is the summary: {events:?}");
    let stale: Vec<Value> =
        events.iter().filter(|event| event["event"] != "summary" && event["event"] != "diagnostic").cloned().collect();
    assert_eq!(
        function_symbols(&stale, DOUBLE),
        BTreeSet::from([STEP, RUN, DISPATCH]),
        "the query answers from the last tree that parsed: {events:?}"
    );
    assert!(flagged_stale(&events), "the answer is flagged `stale`: {events:?}");
}

/// Whether `line` starts in R-336's `short` form, `file:line:column: `.
fn short_located(line: &str) -> bool {
    let mut parts = line.splitn(4, ':');
    let (file, row, column, rest) = (parts.next(), parts.next(), parts.next(), parts.next());
    let number = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    file.is_some_and(|file| !file.is_empty())
        && number(row)
        && number(column)
        && rest.is_some_and(|rest| rest.starts_with(' '))
}

#[test]
fn r340_query_short_form_is_one_located_line_per_event() {
    let platform = graph_platform();
    let console = Arc::new(SimulatedConsole::new());
    let captured = Platform { console: console.clone(), ..platform.clone() };
    let words = ["query", "callers", DOUBLE, "-format", "short"].map(str::to_owned);
    assert_eq!(cli::run(&words, &captured), EXIT_SUCCESS);
    let output = String::from_utf8(console.output()).expect("the output is UTF-8");
    for caller in [STEP, RUN, DISPATCH] {
        assert!(output.contains(caller), "short names the caller {caller}: {output}");
    }
    let events: Vec<&str> =
        output.lines().filter(|line| !line.starts_with(' ') && !line.starts_with("query:")).collect();
    assert!(!events.is_empty(), "short writes the answer's events: {output}");
    for line in events {
        assert!(short_located(line), "each event is one `file:line:column: ...` line, R-336: {line}");
    }
}

#[test]
fn r340_query_callers_and_callees_mark_registry_and_comptime_edges() {
    let platform = graph_platform();
    let callees = answer(&platform, &["query", "callees", DISPATCH]);
    assert_eq!(
        function_symbols(&callees, DISPATCH),
        BTreeSet::from([DOUBLE, INCREMENT]),
        "a call through a Handler's function reaches every function named as one, R-263: {callees:?}"
    );
    for target in [DOUBLE, INCREMENT] {
        let marks = edge_marks(&callees, target);
        assert!(
            marked_registry(&marks) && !marked_comptime(&marks),
            "dispatch to {target} is a registry edge: {marks:?}"
        );
    }
    let callers = answer(&platform, &["query", "callers", DOUBLE]);
    let marks = edge_marks(&callers, DISPATCH);
    assert!(marked_registry(&marks), "callers marks dispatch's edge as a registry call: {marks:?}");
    let marks = edge_marks(&callers, STEP);
    assert!(!marked_registry(&marks) && !marked_comptime(&marks), "step calls double directly: {marks:?}");

    let callers = answer(&platform, &["query", "callers", TRIPLE]);
    let instances = function_symbols(&callers, TRIPLE);
    assert_eq!(instances.len(), 1, "triple is called only through apply's `$` parameter, R-053: {callers:?}");
    let instance = *instances.first().expect("one caller");
    assert!(instance.starts_with(APPLY_INSTANCE), "the caller is apply's instance for triple: {callers:?}");
    let marks = edge_marks(&callers, instance);
    assert!(
        marked_comptime(&marks) && !marked_registry(&marks),
        "the call through `$transform` is a `$` edge: {marks:?}"
    );
    let callees = answer(&platform, &["query", "callees", instance]);
    assert_eq!(
        function_symbols(&callees, instance),
        BTreeSet::from([TRIPLE]),
        "apply's instance calls triple: {callees:?}"
    );
    let marks = edge_marks(&callees, TRIPLE);
    assert!(marked_comptime(&marks) && !marked_registry(&marks), "callees marks the `$` edge too: {marks:?}");
    let callees = answer(&platform, &["query", "callees", APPLY_TRIPLE]);
    assert_eq!(
        function_symbols(&callees, APPLY_TRIPLE),
        BTreeSet::from([instance]),
        "apply_triple calls apply's instance, never triple itself: {callees:?}"
    );
}

/// A layout's size and alignment.
struct Layout {
    size: u64,
    alignment: u64,
}

/// The size and alignment of the one object of an answer that names `type_symbol` as a value of its own.
fn layout_of(events: &[Value], type_symbol: &str) -> Layout {
    let named: Vec<&serde_json::Map<String, Value>> = values(events)
        .into_iter()
        .filter_map(Value::as_object)
        .filter(|fields| fields.values().any(|value| value.as_str() == Some(type_symbol)))
        .collect();
    assert_eq!(named.len(), 1, "one object of the answer lays out {type_symbol}: {events:?}");
    let number = |key: &str| {
        named[0]
            .get(key)
            .and_then(Value::as_u64)
            .unwrap_or_else(|| panic!("{type_symbol}'s layout has a `{key}`: {events:?}"))
    };
    Layout { size: number("size"), alignment: number("alignment") }
}

/// Whether each type parameter is covariant, R-279, the inference of `meta.covariant`: a variance named in words, where
/// only `covariant` is, or a `covariant` flag.
fn covariance(events: &[Value]) -> Vec<bool> {
    let mut reported: Vec<bool> = values_keyed(events, "variance")
        .into_iter()
        .filter_map(Value::as_str)
        .map(|variance| variance == "covariant")
        .collect();
    reported.extend(values(events).into_iter().filter_map(|value| value.get("covariant")).filter_map(Value::as_bool));
    reported
}

#[test]
fn r340_query_layout_gives_size_alignment_offsets_niches_and_variance() {
    let platform = graph_platform();
    let entry = answer(&platform, &["query", "layout", "main.Entry"]);
    let laid_out = layout_of(&entry, "main.Entry");
    assert_eq!((laid_out.size, laid_out.alignment), (16, 8), "Entry is 16 bytes aligned to 8, R-330: {entry:?}");
    let offsets: BTreeSet<(&str, u64)> = values(&entry)
        .into_iter()
        .filter_map(|value| Some((value.get("name")?.as_str()?, value.get("offset")?.as_u64()?)))
        .collect();
    assert_eq!(offsets, BTreeSet::from([("tag", 0), ("count", 4), ("next", 8)]), "each field's offset: {entry:?}");

    let pointer = answer(&platform, &["query", "layout", "?*main.Entry"]);
    let laid_out = layout_of(&pointer, "?*main.Entry");
    assert_eq!((laid_out.size, laid_out.alignment), (8, 8), "?*Entry is a pointer's 8 bytes: {pointer:?}");
    let niches = values_keyed(&pointer, "niche");
    let listed = |value: &&Value| match value {
        Value::Array(items) => !items.is_empty(),
        Value::Null | Value::Bool(false) => false,
        _ => true,
    };
    assert!(niches.iter().any(listed), "?*Entry has the null address as its niche, R-330: {pointer:?}");

    let held = answer(&platform, &["query", "layout", "main.Holder(u32)"]);
    let slot = answer(&platform, &["query", "layout", "main.Cell(u32)"]);
    assert_eq!(covariance(&held), vec![true], "Holder's T, held by value, is covariant, R-279: {held:?}");
    assert_eq!(covariance(&slot), vec![false], "Cell's T, under *mut, is not covariant, R-279: {slot:?}");
}

#[test]
fn r340_query_effects_names_what_a_function_reaches_and_its_grant() {
    let platform = platform_with(&[("/project/build.nl", BUILD_SOURCE), ("/project/src/main.nl", LEDGER_SOURCE)]);
    for queried in ["main.measure() -> u64", "main"] {
        let effects = answer(&platform, &["query", "effects", queried]);
        let reached = strings(&effects);
        assert!(reached.contains("c/c"), "{queried} reaches the C library its @c_import names, R-130: {effects:?}");
        let grants = values_keyed(&effects, "grant");
        assert_eq!(grants.len(), 1, "the answer names the one grant covering {queried}: {effects:?}");
        let granted = strings(std::slice::from_ref(grants[0]));
        assert!(
            granted.contains("src/main.nl") && granted.contains("c/c"),
            "the grant of {queried} names the path build.nl grants and the library it allows: {effects:?}"
        );
    }
}

#[test]
fn r340_query_tagged_lists_every_declaration_carrying_the_tag() {
    let platform = graph_platform();
    let tagged = answer(&platform, &["query", "tagged", "main.Route"]);
    assert_eq!(function_symbols(&tagged, ""), BTreeSet::from([HEALTH, READY]), "the two routes, R-175: {tagged:?}");
    let found = strings(&tagged);
    assert!(found.contains("/health") && found.contains("/ready"), "each entry's tag value: {tagged:?}");
}

/// Whether an answer holds `number`, as a number or as its decimal text.
fn holds_number(events: &[Value], number: u64) -> bool {
    values(events)
        .into_iter()
        .any(|value| value.as_u64() == Some(number) || value.as_str() == Some(&number.to_string()))
}

#[test]
fn r340_eval_prints_a_compile_time_value_through_reflection() {
    let platform = graph_platform();
    let area = answer(&platform, &["eval", "AREA", "-in", SOURCE_PATH]);
    assert!(holds_number(&area, 49), "AREA is square(7): {area:?}");
    let call = answer(&platform, &["eval", "square(12)", "-in", SOURCE_PATH]);
    assert!(holds_number(&call, 144), "a call in the file's scope runs at compile time: {call:?}");
    let expanded = answer(&platform, &["eval", "count_twice()", "-in", SOURCE_PATH]);
    assert!(holds_number(&expanded, 2), "the template's two copies both run: {expanded:?}");
}

/// How long `nya eval 'spin()'` may run before the test calls it hung: a guard, never the budget under test.
const EVAL_HANG_NS: u64 = 120_000_000_000;

#[test]
fn r340_eval_refuses_run_time_only_code_and_stays_under_the_budget() {
    let platform = graph_platform();
    let (code, events) = run_json(&platform, &["eval", "absolute()", "-in", SOURCE_PATH]);
    let errors: Vec<&Value> =
        events.iter().filter(|event| event["event"] == "diagnostic" && event["severity"] == "error").collect();
    assert_eq!((code, errors.len()), (EXIT_PROGRAM, 1), "a C call cannot run at compile time, R-077: {events:?}");
    let named = strings(std::slice::from_ref(errors[0]));
    assert!(
        named.iter().any(|text| name_words(text).contains("absolute"))
            && named.iter().any(|text| name_words(text).contains("abs")),
        "the error names the call path from `absolute` to `abs`: {events:?}"
    );

    let outcome = Arc::new(Mutex::new(None));
    let (written, spun) = (outcome.clone(), platform.clone());
    let watched = harness::jobs::watched_run(
        Arc::new(move |_| {
            let result = run_json(&spun, &["eval", "spin()", "-in", SOURCE_PATH]);
            *written.lock().expect("the outcome's lock") = Some(result);
        }),
        0,
        1,
        &RealClock::new(),
        EVAL_HANG_NS,
    )
    .expect("the watched thread starts");
    assert_eq!(watched.hang, None, "nya eval of a loop without end stops at the build's step budget, R-080");
    assert!(watched.panics.is_empty(), "nya eval runs to its end: {:?}", watched.panics);
    let (code, events) = outcome.lock().expect("the outcome's lock").take().expect("the eval ran");
    let errors = events.iter().filter(|event| event["event"] == "diagnostic" && event["severity"] == "error").count();
    assert_eq!((code, errors), (EXIT_PROGRAM, 1), "the budget is one error: {events:?}");
}

/// `cli::mcp_serve` over `messages`, one JSON-RPC message per line: every answer it wrote, by id.
fn mcp_session(platform: &Platform, messages: &[Value]) -> Vec<Value> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut input = String::new();
    for message in messages {
        input.push_str(&message.to_string());
        input.push('\n');
    }
    let code = cli::mcp_serve(&mut input.as_bytes(), &platform);
    assert_eq!(code, EXIT_SUCCESS, "nya mcp exits 0 once its input ends, R-337");
    String::from_utf8(console.output())
        .expect("the output is UTF-8")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap_or_else(|_| panic!("a JSON-RPC line: {line}")))
        .filter(|message| message.get("id").is_some())
        .collect()
}

fn mcp_opening() -> [Value; 2] {
    [
        json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "gate", "version": "0" } },
        }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    ]
}

/// The words of a tool's name, split at every character that is no letter or digit.
fn name_words(name: &str) -> BTreeSet<&str> {
    name.split(|character: char| !character.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect()
}

/// Every query kind of R-340's table, `nya eval`, and `check`, which `nya mcp` serves beside them at P5. `holes`,
/// `tests` and `test` come with R-216, R-009 and `nya test` at P7, which P5's part of R-340 leaves out; `fix` waits for
/// the question of its phase in `TODO.md`.
const MCP_WORDS: &[&str] = &[
    "type",
    "definition",
    "references",
    "callers",
    "callees",
    "symbols",
    "layout",
    "effects",
    "tagged",
    "expand",
    "eval",
    "check",
];

#[test]
fn r340_mcp_serves_the_query_table_with_check() {
    let platform = graph_platform();
    let [initialize, initialized] = mcp_opening();
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    let answers = mcp_session(&platform, &[initialize.clone(), initialized.clone(), list]);
    let tools = answers
        .iter()
        .find(|answer| answer["id"] == 1)
        .and_then(|answer| answer["result"]["tools"].as_array())
        .unwrap_or_else(|| panic!("tools/list answers with tools: {answers:?}"))
        .clone();
    let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    for word in MCP_WORDS {
        let serving = names.iter().filter(|name| name_words(name).contains(word)).count();
        assert_eq!(serving, 1, "one tool serves `{word}`: {names:?}");
    }

    let symbols = tools
        .iter()
        .find(|tool| tool["name"].as_str().is_some_and(|name| name_words(name).contains("symbols")))
        .expect("the symbols tool");
    let required = symbols["inputSchema"]["required"].as_array().expect("the symbols tool names its inputs");
    assert_eq!(required.len(), 1, "symbols takes one pattern: {symbols}");
    let pattern = required[0].as_str().expect("an input's name");
    let call = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": symbols["name"], "arguments": { (pattern): "double" } },
    });
    let answers = mcp_session(&platform, &[initialize, initialized, call]);
    let result = answers.iter().find(|answer| answer["id"] == 2).expect("tools/call answers");
    assert!(result.get("error").is_none() && result["result"]["isError"] != true, "the call succeeds: {result}");
    let served: String = values(std::slice::from_ref(result)).into_iter().filter_map(Value::as_str).collect();
    let queried = answer(&platform, &["query", "symbols", "double"]);
    let expected = function_symbols(&queried, "");
    assert_eq!(expected, BTreeSet::from([DOUBLE]), "nya query symbols finds double: {queried:?}");
    assert!(served.contains(DOUBLE), "the MCP tool answers what nya query does, R-351: {result}");
}

/// `nya query <words>` over one checked file: its exit code, its output and its error text.
fn query_short(words: &[&str]) -> (u8, String, String) {
    let source = "scope main;\n\nconst one := fn() -> u32 {\n    return 1;\n};\n\nconst two := fn() -> u32 {\n    let first := one();\n    return first + one();\n};\n";
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with(&[(SOURCE_PATH, source)]) };
    let line: Vec<String> = ["query"].iter().chain(words).map(|word| (*word).to_owned()).collect();
    let code = cli::run(&line, &platform);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the output is UTF-8");
    (code, text(console.output()), text(console.error()))
}

#[test]
fn query_writes_one_located_line_for_each_place() {
    for (words, lines) in [
        (&["type", "-at", "/project/main.nl:8:18"][..], &["/project/main.nl:8:18: u32, main.one() -> u32"][..]),
        (&["type", "-at", "/project/main.nl:8:9"], &["/project/main.nl:8:9: u32"]),
        (&["definition", "-at", "/project/main.nl:9:20"], &["/project/main.nl:3:7: main.one() -> u32"]),
        (&["definition", "-at", "/project/main.nl:9:12"], &["/project/main.nl:8:9: first"]),
        (
            &["references", "main.one() -> u32"],
            &[
                "/project/main.nl:3:7: declares main.one() -> u32",
                "/project/main.nl:8:18: uses main.one() -> u32",
                "/project/main.nl:9:20: uses main.one() -> u32",
            ],
        ),
        (&["symbols", "main.t*"], &["/project/main.nl:7:7: main.two() -> u32"]),
    ] {
        let (code, output, error) = query_short(words);
        assert_eq!((code, error.as_str()), (0, ""), "{words:?}: {output}");
        let found: Vec<&str> = output.lines().filter(|line| !line.starts_with("query:")).collect();
        assert_eq!(found, lines, "{words:?}");
        assert!(output.ends_with(", cold\n"), "the summary says the database was its own, R-351: {output}");
    }
}

#[test]
fn query_without_a_question_is_a_usage_error() {
    for (words, message) in [
        (&["kinds"][..], "is no query"),
        (&["type"], "usage: nya query type -at <file:line:column>"),
        (&["type", "main.one"], "usage: nya query type"),
        (&["type", "-at", "/project/main.nl"], "is no `file.nl:line:column`"),
        (&["type", "-at", "/project/main.nl:99:1"], "has no line 99"),
        (&["type", "-at", "/project/main.nl:1:99"], "has no line 1 with a column 99"),
        (&["type", "-at", "/project/absent.nl:1:1"], "is no file"),
        (&["symbols"], "usage: nya query symbols <pattern>"),
        (&["symbols", "a", "b"], "usage: nya query symbols"),
        (&["symbols", "a", "-at", "/project/main.nl:1:1"], "usage: nya query symbols"),
        (&["references", "main.three"], "has the symbol `main.three`"),
        (&["callers", "main.one() -> u32"], "P5"),
    ] {
        let (code, output, error) = query_short(words);
        assert_eq!(code, 2, "{words:?}: {output}{error}");
        assert!(error.contains(message), "{words:?}: {error}");
    }
}

/// A file that does not parse fails the run and keeps no other file's answer back.
#[test]
fn query_reports_a_broken_file_and_answers_from_the_others() {
    let broken = ("/project/broken.nl", "scope broken;\nconst a := (;\n");
    let platform = platform_with(&[broken, (SOURCE_PATH, "scope main;\nconst b := 1;\n")]);
    let (code, events) = run_json(&platform, &["query", "symbols", "b"]);
    assert_eq!(code, EXIT_PROGRAM);
    assert!(events.iter().any(|event| event["event"] == "diagnostic"), "{events:?}");
    let answered = events.iter().find(|event| event["event"] == "query").expect("the query answers");
    assert_eq!(answered["answer"]["symbols"][0]["symbol"], "main.b", "{answered}");
    let (code, events) = run_json(&platform, &["query", "type", "-at", "/project/broken.nl:2:7"]);
    assert_eq!(code, EXIT_PROGRAM);
    assert!(events.iter().all(|event| event["event"] != "query"), "no answer is made up: {events:?}");
    let (code, events) = run_json(&platform, &["query", "type", "-at", "/project/main.nl:1:6"]);
    assert_eq!(code, EXIT_SUCCESS, "nothing at a place is an answer");
    let answered = events.iter().find(|event| event["event"] == "query").expect("the query answers");
    assert!(answered["answer"].is_null(), "{answered}");
}

/// An import that names no file from the current directory, the root of a query of the whole program, hides the uses
/// behind it, so the run says so and fails.
#[test]
fn query_of_the_program_reports_an_import_that_names_no_file() {
    let helper = ("/project/src/helper.nl", "scope helper;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n");
    let main = "scope main;\n\nconst helper := scope \"helper\";\n\n\
        const main := fn() {\n    let count := helper.one();\n};\n";
    let platform = platform_with(&[helper, ("/project/src/main.nl", main)]);
    for words in [&["references", "src.helper.one() -> u32"][..], &["symbols", "helper.one"]] {
        let (code, events) = run_json(&platform, &[&["query"], words].concat());
        assert_eq!(code, EXIT_PROGRAM, "{words:?}: {events:?}");
        let diagnostic = events.iter().find(|event| event["event"] == "diagnostic").expect("the import is reported");
        assert_eq!(diagnostic["code"], "N0007", "{diagnostic}");
        assert!(events.iter().any(|event| event["event"] == "query"), "what is known is answered: {events:?}");
    }
    let (code, events) = run_json(&platform, &["query", "definition", "-at", "/project/src/main.nl:6:25"]);
    assert_eq!(code, EXIT_SUCCESS, "a file's own directory resolves its imports: {events:?}");
}

/// An import whose path literal does not decode names no file for the load to miss, so the query reports its error.
#[test]
fn query_of_the_program_reports_an_import_whose_path_does_not_decode() {
    let pattern = "scope main;\n\nconst .{ one as two } := scope \"hel\\qper\";\n\nconst main := fn() {};\n";
    let platform = platform_with(&[("/project/src/main.nl", pattern)]);
    let (code, events) = run_json(&platform, &["query", "definition", "-at", "/project/src/main.nl:5:7"]);
    assert_eq!(code, EXIT_PROGRAM, "{events:?}");
    assert!(events.iter().any(|event| event["code"] == "N0010"), "a pattern's import too: {events:?}");
    let main = "scope main;\n\nconst helper := scope \"hel\\qper\";\n\nconst main := fn() {};\n";
    let platform = platform_with(&[("/project/src/main.nl", main)]);
    let (code, events) = run_json(&platform, &["query", "symbols", "main"]);
    assert_eq!(code, EXIT_PROGRAM, "{events:?}");
    let codes: Vec<_> =
        events.iter().filter(|event| event["event"] == "diagnostic").map(|event| &event["code"]).collect();
    assert_eq!(codes, ["N0010"], "{events:?}");
}

/// An import that names one file from its importer's directory, where `nya check` of that file looks, and another from
/// the current one means two things, so an answer that took the second is no clean one.
#[test]
fn query_of_the_program_reports_an_import_that_names_two_files() {
    let helper = "scope helper;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n";
    let main = "scope main;\n\nconst helper := scope \"helper\";\n\n\
        const main := fn() {\n    let count := helper.one();\n};\n";
    let near = ("/project/src/helper.nl", helper);
    let far = ("/project/helper.nl", helper);
    let platform = platform_with(&[near, far, ("/project/src/main.nl", main)]);
    for words in [
        &["references", "helper.one() -> u32"][..],
        &["references", "src.helper.one() -> u32"],
        &["symbols", "helper.one"],
    ] {
        let (code, events) = run_json(&platform, &[&["query"], words].concat());
        assert_eq!(code, EXIT_PROGRAM, "{words:?}: {events:?}");
        let diagnostic = events.iter().find(|event| event["event"] == "diagnostic").expect("the import is reported");
        assert_eq!((&diagnostic["code"], &diagnostic["spans"][0]["line"]), (&"N0007".into(), &3.into()));
        let message = diagnostic["message"].as_str().expect("a message");
        assert!(events.iter().all(|event| event["event"] != "query"), "no answer mixes the two: {events:?}");
        assert!(message.contains("`/project/helper.nl`") && message.contains("`/project/src/helper.nl`"), "{message}");
    }
    let (code, _) = run_json(&platform, &["query", "definition", "-at", "/project/src/main.nl:6:25"]);
    assert_eq!(code, EXIT_SUCCESS, "from a file's own directory the import names one file");
    let platform = platform_with(&[far, ("/project/src/main.nl", main), (SOURCE_PATH, main)]);
    let (code, events) = run_json(&platform, &["query", "references", "helper.one() -> u32"]);
    assert_eq!(code, EXIT_SUCCESS, "one file has the name: {events:?}");
}

/// A program whose root file stands in the current directory resolves every import from there, as `nya check` of that
/// file does, so a file of the same name beside an importer deeper in it is no second meaning.
#[test]
fn query_of_a_program_rooted_in_the_current_directory_answers_beside_like_named_files() {
    let util = "scope util;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n";
    let world = "scope world;\n\nconst util := scope \"util\";\n\n\
        pub const two := fn() -> u32 {\n    return util.one() + util.one();\n};\n";
    let main = "scope main;\n\nconst world := scope \"game/world\";\n\n\
        const main := fn() {\n    let count := world.two();\n};\n";
    let platform = platform_with(&[
        (SOURCE_PATH, main),
        ("/project/util.nl", util),
        ("/project/game/util.nl", util),
        ("/project/game/world.nl", world),
    ]);
    assert_eq!(run_json(&platform, &["check", SOURCE_PATH]).0, EXIT_SUCCESS);
    let (code, events) = run_json(&platform, &["query", "references", "util.one() -> u32"]);
    assert_eq!(code, EXIT_SUCCESS, "{events:?}");
    let answered = events.iter().find(|event| event["event"] == "query").expect("the query answers");
    assert_eq!(answered["answer"]["uses"].as_array().map(Vec::len), Some(2), "{answered}");
    assert_eq!(run_json(&platform, &["query", "symbols", "one"]).0, EXIT_SUCCESS);
}

/// In a project every command resolves an import from its root, R-442, so the symbol `definition` answers is the one
/// `references` finds from anywhere in it, and a file of the same name beside the importer is no second meaning.
#[test]
fn r442_queries_of_a_place_and_of_the_program_share_the_projects_root() {
    let helper = "scope helper;\n\npub const one := fn() -> u32 {\n    return 1;\n};\n";
    let main = "scope main;\n\nconst helper := scope \"helper\";\n\n\
        const main := fn() {\n    let count := helper.one();\n};\n";
    let build = "scope build;\n";
    let platform = platform_with(&[
        ("/project/build.nl", build),
        ("/project/helper.nl", helper),
        ("/project/src/helper.nl", helper),
        ("/project/src/main.nl", main),
        ("/project/tools/build.nl", build),
        ("/project/tools/main.nl", main),
    ]);
    let (code, events) = run_json(&platform, &["query", "definition", "-at", "/project/src/main.nl:6:25"]);
    assert_eq!(code, EXIT_SUCCESS, "{events:?}");
    let defined = events.iter().find(|event| event["event"] == "query").expect("the query answers");
    let symbol = defined["answer"]["symbol"].as_str().expect("the definition has a symbol");
    assert_eq!(symbol, "helper.one() -> u32", "{defined}");
    let (code, events) = run_json(&platform, &["query", "references", symbol]);
    assert_eq!(code, EXIT_SUCCESS, "{events:?}");
    let found = events.iter().find(|event| event["event"] == "query").expect("the query answers");
    assert_eq!(found["answer"]["uses"].as_array().map(Vec::len), Some(1), "`tools/` is a project of its own: {found}");
}
