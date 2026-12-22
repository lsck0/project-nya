//! The project-owned scheduler of `crates/frontend/src/schedule.rs` under `nya watch` on the hot reload simulation: a
//! revision asks the edited files' declaration queries and, through the reverse index of callees and resolutions,
//! the dependants of a changed summary, and nothing else, R-016. Each case runs a session of one save and a session of
//! the same start with one more save of the same kind; their trace's difference is that one revision's work, read
//! from the query spans and the `schedule.asked` counter. The scheduler runs over P0's seeded executor, so a session
//! gives one output and asks one set of queries under every schedule seed and thread count, R-015.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use harness::sim::{
    AgentFaults, Faults, Platform, ProgramModel, Seed, SeededTest, SimulatedConsole, SimulatedSave, seeded_run,
};
use serde_json::Value;

use crate::check::std_install;

const ENTRY_PATH: &str = "/project/main.nl";
const TRACE_PATH: &str = "/project/out/trace.json";
const SESSION_SEED: Seed = Seed(0x7363_6865_6475_6c65);
/// The saves' virtual times and the program's end, far enough apart for each revision to be applied.
const FIRST_SAVE_NS: u64 = 100_000_000;
const SECOND_SAVE_NS: u64 = 200_000_000;
const EXIT_NS: u64 = 400_000_000;
const SAFE_POINT_INTERVAL_NS: u64 = 1_000_000;
/// The counter of declarations the scheduler asks, summed over the session.
const ASKED_COUNTER: &str = "schedule.asked";
/// The schedule seeds the determinism case runs, the exit criterion's 100, each at 1 and at 8 threads.
const SCHEDULE_SEEDS: u64 = 100;
const SCHEDULE_THREADS: [usize; 2] = [1, 8];
/// The suffix of an event's fields that hold a time, which a schedule may change: `rebuild_ms`, `time_ms` and the rest.
const TIME_FIELD_SUFFIX: &str = "_ms";

const BODY_EDIT_MAIN: &str = "scope main;

const hot := scope \"std/hot\";
const other := scope \"other\";
const third := scope \"third\";

const main := fn() {
    loop limit none {
        hot.safe_point();
        let sum := other.generation() + third.total();
    }
};
";

/// `other.nl` of the body edit: two declarations, `generation` returning `{value}`.
const BODY_EDIT_OTHER: &str = "scope other;

pub const generation := fn() -> u32 {
    return {value};
};

pub const helper := fn() -> u32 {
    return 7;
};
";

const SUMMARY_EDIT_MAIN: &str = "scope main;

const hot := scope \"std/hot\";
const other := scope \"other\";
const third := scope \"third\";

const step := fn() -> b8 {
    return other.generation() == 2;
};

const main := fn() {
    loop limit none {
        hot.safe_point();
        let stepped := step();
        let sum := third.total();
    }
};
";

/// `other.nl` of the summary edit: `generation`'s return type is `{type}`, a signature change at each save.
const SUMMARY_EDIT_OTHER: &str = "scope other;

pub const generation := fn() -> {type} {
    return 2;
};
";

/// `third.nl`, which reads nothing of `other.nl`: `total` summing `part_count` parts, each its own declaration.
fn third_file(part_count: u32) -> String {
    let sum: Vec<String> = (0..part_count).map(|part| format!("part_{part}()")).collect();
    let mut text = format!("scope third;\n\npub const total := fn() -> u32 {{\n    return {};\n}};\n", sum.join(" + "));
    for part in 0..part_count {
        text.push_str(&format!("\nconst part_{part} := fn() -> u32 {{\n    return {part};\n}};\n"));
    }
    text
}

struct WatchRun {
    exit_code: u8,
    events: Vec<Value>,
    trace: Value,
}

impl WatchRun {
    /// Executions per query, from the trace's span begins.
    fn spans(&self) -> BTreeMap<String, u64> {
        let mut counts = BTreeMap::new();
        for event in self.trace["traceEvents"].as_array().into_iter().flatten() {
            if event["ph"] == "B"
                && let Some(name) = event["name"].as_str()
            {
                *counts.entry(name.to_owned()).or_insert(0) += 1;
            }
        }
        counts
    }

    /// A counter's running total at the end of the session.
    fn counter(&self, name: &str) -> u64 {
        let mut totals = self.trace["traceEvents"].as_array().into_iter().flatten();
        let last = totals.rfind(|event| event["ph"] == "C" && event["name"] == name);
        last.and_then(|event| event["args"]["value"].as_u64()).unwrap_or(0)
    }

    /// The stable symbols the last `applied` event names, sorted.
    fn last_applied_symbols(&self) -> Vec<String> {
        let applied = self.events.iter().rfind(|event| event["event"] == "watch" && event["kind"] == "applied");
        let mut symbols: Vec<String> = applied
            .and_then(|event| event["symbols"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|symbol| symbol["symbol"].as_str().map(str::to_owned))
            .collect();
        symbols.sort();
        symbols
    }

    /// How many revisions were applied.
    fn applied_count(&self) -> usize {
        self.events.iter().filter(|event| event["event"] == "watch" && event["kind"] == "applied").count()
    }
}

/// `nya watch main.nl -format json -compiler_trace out/trace.json -compiler_threads <threads>` over the hot reload
/// simulation of `seed` holding `files` under `/project` and `std/`, with `saves` of `other.nl` at the first and second
/// save times.
fn watch_run_seeded(
    seed: Seed,
    threads: usize,
    files: &[(&str, String)],
    calls: &[&str],
    other_saves: &[String],
) -> WatchRun {
    let saves = other_saves
        .iter()
        .zip([FIRST_SAVE_NS, SECOND_SAVE_NS])
        .map(|(text, at_ns)| SimulatedSave {
            at_ns,
            path: PathBuf::from("/project/other.nl"),
            text: text.clone().into_bytes(),
        })
        .collect();
    let program = ProgramModel {
        safe_point_intervals_ns: vec![Some(SAFE_POINT_INTERVAL_NS)],
        calls: calls.iter().map(|call| (*call).to_owned()).collect(),
        exit_at_ns: EXIT_NS,
        exit_code: 0,
    };
    let platform = Platform::simulated_watch(seed, Faults::NONE, program, AgentFaults::default(), saves);
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..std_install(platform) };
    for (name, text) in files {
        platform.files.write(&Path::new("/project").join(name), text.as_bytes()).expect("the project is written");
    }
    let threads = threads.to_string();
    let arguments = ["watch", ENTRY_PATH, "-format", "json", "-compiler_trace", TRACE_PATH, "-compiler_threads"]
        .into_iter()
        .chain([threads.as_str()])
        .map(str::to_owned)
        .collect::<Vec<String>>();
    let exit_code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect();
    let trace = platform.files.read(Path::new(TRACE_PATH)).expect("the session wrote its trace");
    let trace = serde_json::from_slice(&trace).expect("the trace is JSON");
    WatchRun { exit_code, events, trace }
}

/// `watch_run_seeded` at `SESSION_SEED` on one thread.
fn watch_run(files: &[(&str, String)], calls: &[&str], other_saves: &[String]) -> WatchRun {
    watch_run_seeded(SESSION_SEED, 1, files, calls, other_saves)
}

/// `value` with every object field ending in `TIME_FIELD_SUFFIX` removed, at any depth.
fn times_removed(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(name, _)| !name.ends_with(TIME_FIELD_SUFFIX))
                .map(|(name, field)| (name.clone(), times_removed(field)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(times_removed).collect()),
        other => other.clone(),
    }
}

/// What a schedule may not change: the exit code, every event but its times, the declarations asked and each edit
/// path query's executions.
fn schedule_free(run: &WatchRun) -> (u8, Vec<Value>, Vec<(&'static str, u64)>) {
    let spans = run.spans();
    let observed = OBSERVED
        .into_iter()
        .map(|name| match name {
            ASKED_COUNTER => (name, run.counter(ASKED_COUNTER)),
            query => (name, spans.get(query).copied().unwrap_or(0)),
        })
        .collect();
    (run.exit_code, run.events.iter().map(times_removed).collect(), observed)
}

/// The second run's executions and asked declarations past the first's, per query and for `ASKED_COUNTER`.
fn revision_difference(one: &WatchRun, two: &WatchRun) -> BTreeMap<String, i64> {
    let (spans_one, spans_two) = (one.spans(), two.spans());
    let mut names: Vec<&String> = spans_one.keys().chain(spans_two.keys()).collect();
    names.sort();
    names.dedup();
    let count = |spans: &BTreeMap<String, u64>, name: &str| spans.get(name).copied().unwrap_or(0) as i64;
    let mut difference: BTreeMap<String, i64> = names
        .into_iter()
        .map(|name| (name.clone(), count(&spans_two, name) - count(&spans_one, name)))
        .filter(|(_, change)| *change != 0)
        .collect();
    difference.insert(ASKED_COUNTER.to_owned(), two.counter(ASKED_COUNTER) as i64 - one.counter(ASKED_COUNTER) as i64);
    difference
}

/// The asked declarations and the edit path's queries, in pipeline order.
const OBSERVED: [&str; 7] = [
    ASKED_COUNTER,
    "file_parse",
    "file_summary",
    "declaration_syntax",
    "declaration_signature",
    "body_check",
    "function_code",
];

/// The asked declarations and each edit path query's executions of one revision's difference, in pipeline order.
fn observed_queries(difference: &BTreeMap<String, i64>) -> Vec<(&'static str, i64)> {
    OBSERVED.into_iter().map(|name| (name, difference.get(name).copied().unwrap_or(0))).collect()
}

#[test]
fn r016_scheduler_asks_only_the_edited_files_declarations_on_a_body_edit() {
    let other = |value: u32| BODY_EDIT_OTHER.replace("{value}", &value.to_string());
    let files = [("main.nl", BODY_EDIT_MAIN.to_owned()), ("other.nl", other(1)), ("third.nl", third_file(8))];
    let calls = ["other.generation() -> u32", "third.total() -> u32"];
    let one = watch_run(&files, &calls, &[other(3)]);
    let two = watch_run(&files, &calls, &[other(2), other(3)]);
    for run in [&one, &two] {
        assert_eq!(run.exit_code, 0, "nya watch exits with the program's code: {:?}", run.events);
        assert_eq!(run.last_applied_symbols(), ["other.generation() -> u32"], "a body edit patches its function");
    }
    assert_eq!((one.applied_count(), two.applied_count()), (1, 2), "each save is one applied revision");
    let difference = revision_difference(&one, &two);
    let observed = observed_queries(&difference);
    assert_eq!(
        observed,
        [
            (ASKED_COUNTER, 2),
            ("file_parse", 1),
            ("file_summary", 1),
            ("declaration_syntax", 2),
            ("declaration_signature", 0),
            ("body_check", 1),
            ("function_code", 1),
        ],
        "one body edit asks other.nl's two declarations and runs one body's queries: {difference:?}"
    );
}

#[test]
fn r016_scheduler_asks_a_changed_summarys_dependants_and_no_other_file() {
    let other = |type_name: &str| SUMMARY_EDIT_OTHER.replace("{type}", type_name);
    let calls = ["main.step() -> b8", "other.generation() -> u32", "third.total() -> u32"];
    let differences: Vec<BTreeMap<String, i64>> = [1, 8]
        .into_iter()
        .map(|part_count| {
            let files = [
                ("main.nl", SUMMARY_EDIT_MAIN.to_owned()),
                ("other.nl", other("u32")),
                ("third.nl", third_file(part_count)),
            ];
            let one = watch_run(&files, &calls, &[other("u16")]);
            let two = watch_run(&files, &calls, &[other("u64"), other("u16")]);
            for run in [&one, &two] {
                assert_eq!(run.exit_code, 0, "nya watch exits with the program's code: {:?}", run.events);
                assert_eq!(
                    run.last_applied_symbols(),
                    ["main.step() -> b8", "other.generation() -> u16"],
                    "a changed signature patches the function and its caller in one revision"
                );
            }
            assert_eq!((one.applied_count(), two.applied_count()), (1, 2), "each save is one applied revision");
            revision_difference(&one, &two)
        })
        .collect();
    assert_eq!(
        differences[0], differences[1],
        "a summary change asks the same queries whatever the size of a file that reads nothing of it"
    );
    let observed = observed_queries(&differences[0]);
    assert_eq!(
        observed,
        [
            (ASKED_COUNTER, 2),
            ("file_parse", 1),
            ("file_summary", 1),
            ("declaration_syntax", 1),
            ("declaration_signature", 1),
            ("body_check", 2),
            ("function_code", 2),
        ],
        "a changed signature asks `generation` and its one dependant `step`, never `main`, which reads only `step`'s \
         unchanged signature, nor third.nl: {:?}",
        differences[0]
    );
}

#[test]
fn r015_scheduler_gives_one_output_and_asks_one_set_over_100_schedule_seeds_at_1_and_8_threads() {
    let other = |value: u32| BODY_EDIT_OTHER.replace("{value}", &value.to_string());
    let files = [("main.nl", BODY_EDIT_MAIN.to_owned()), ("other.nl", other(1)), ("third.nl", third_file(8))];
    let calls = ["other.generation() -> u32", "third.total() -> u32"];
    let saves = [other(2), other(3)];
    let reference = schedule_free(&watch_run_seeded(Seed(0), 1, &files, &calls, &saves));
    assert_eq!(reference.0, 0, "nya watch exits with the program's code: {:?}", reference.1);
    let test = SeededTest {
        target: "frontend",
        name: "r015_scheduler_gives_one_output_and_asks_one_set_over_100_schedule_seeds_at_1_and_8_threads",
        seeds_full: SCHEDULE_SEEDS,
    };
    seeded_run(&test, |seed| {
        SCHEDULE_THREADS.iter().try_for_each(|&threads| {
            let run = schedule_free(&watch_run_seeded(seed, threads, &files, &calls, &saves));
            if run == reference {
                Ok(())
            } else {
                Err(format!("at {threads} threads the session differs from seed 0 at 1: {run:?} against {reference:?}"))
            }
        })
    });
}
