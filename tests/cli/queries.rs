//! P2's gate for `nya query` `type`, `definition`, `references` and `symbols`, R-340, through `cli::run` on the
//! simulated platform. An answer's shape is the query table's, so these tests read its values wherever they stand:
//! every string, and every span in R-336's form.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use harness::sim::{Faults, FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole, SimulatedEnvironment};
use serde_json::Value;

const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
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

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names, and `SOURCE`.
fn platform_with_source() -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    let files = RealFileSystem::new();
    for path in files.read_dir(Path::new(STD_SOURCE_DIRECTORY)).expect("std/ lists") {
        let name = path.file_name().expect("a std file has a name");
        let bytes = files.read(&path).expect("a std file reads");
        platform.files.write(&Path::new(STD_PATH).join(name), &bytes).expect("the simulated file system writes");
    }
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
