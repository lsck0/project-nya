//! `crates/harness/src/trace.rs`: per-thread rings of 32-byte events, sessions, the probe macro as fault injection
//! point and the Chrome trace format, R-378.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use harness::jobs::{Executor, JobContext, SIMULATED_JOB_NS, SimulatedExecutor, Spawner, ThreadExecutor};
use harness::log::Level;
use harness::probe;
use harness::sim::{Faults, Platform, Seed};
use harness::trace::{
    EventKind, FaultProbe, Session, SessionOptions, Trace, chrome_counter_total, session_begin, session_is_active,
};

/// A clock advancing 1000 ns at every read, so each event has its own time.
#[derive(Default)]
pub struct CountingClock {
    now_ns: AtomicU64,
}

impl harness::sim::Clock for CountingClock {
    fn now_ns(&self) -> u64 {
        self.now_ns.fetch_add(1000, Ordering::Relaxed)
    }
}

pub fn session_counting(log_level: Level, fault_probe: Option<&str>) -> Session {
    session_begin(SessionOptions {
        clock: Arc::new(CountingClock::default()),
        fault_probe: fault_probe.map(|probe| FaultProbe::Panic(probe.to_owned())),
        log_level,
    })
}

fn kinds_and_names(trace: &Trace) -> Vec<(EventKind, &'static str)> {
    trace.events.iter().map(|event| (event.kind, trace.name(event))).collect()
}

#[test]
fn session_records_nested_spans_in_order() {
    let session = session_counting(Level::Trace, None);
    {
        let _outer = probe!("trace.test.outer", 7);
        let _inner = probe!("trace.test.inner");
    }
    let trace = session.end();
    assert_eq!(
        kinds_and_names(&trace),
        [
            (EventKind::SpanBegin, "trace.test.outer"),
            (EventKind::SpanBegin, "trace.test.inner"),
            (EventKind::SpanEnd, "trace.test.inner"),
            (EventKind::SpanEnd, "trace.test.outer"),
        ]
    );
    assert_eq!(trace.events[0].arguments[0], 7);
    let times: Vec<u64> = trace.events.iter().map(|event| event.timestamp_ns).collect();
    assert_eq!(times, [0, 1000, 2000, 3000]);
}

#[test]
fn span_outside_session_records_nothing() {
    drop(probe!("trace.test.before"));
    let session = session_counting(Level::Trace, None);
    let trace = session.end();
    drop(probe!("trace.test.after"));
    assert!(trace.events.is_empty());
}

#[test]
fn session_end_restores_enclosing_session() {
    let outer = session_counting(Level::Trace, None);
    let inner = session_counting(Level::Trace, None);
    drop(probe!("trace.test.in_inner"));
    let inner = inner.end();
    drop(probe!("trace.test.in_outer"));
    let outer = outer.end();
    assert_eq!(kinds_and_names(&inner)[0], (EventKind::SpanBegin, "trace.test.in_inner"));
    assert_eq!(kinds_and_names(&outer)[0], (EventKind::SpanBegin, "trace.test.in_outer"));
    assert_eq!(inner.events.len(), 2);
    assert_eq!(outer.events.len(), 2);
}

#[test]
fn job_context_records_into_spawning_session() {
    let spawning = session_counting(Level::Trace, None);
    let context = JobContext::capture();
    let other = session_counting(Level::Trace, None);
    {
        let _entered = context.install();
        drop(probe!("trace.test.in_job"));
    }
    drop(probe!("trace.test.in_other"));
    let other = other.end();
    let spawning = spawning.end();
    assert_eq!(kinds_and_names(&spawning)[0], (EventKind::SpanBegin, "trace.test.in_job"));
    assert_eq!(kinds_and_names(&other)[0], (EventKind::SpanBegin, "trace.test.in_other"));
    assert_eq!(spawning.events.len(), 2);
    assert_eq!(other.events.len(), 2);
}

#[test]
fn job_context_of_no_session_records_nothing_into_the_running_threads_session() {
    let outside = JobContext::capture();
    let running = session_counting(Level::Trace, None);
    {
        let _entered = outside.install();
        assert!(!session_is_active(), "a job spawned outside every session runs outside every session");
        harness::counter!("trace.test.foreign", 1);
    }
    assert!(session_is_active(), "the thread's own session is restored after the job");
    drop(probe!("trace.test.own"));
    let running = running.end();
    assert_eq!(
        kinds_and_names(&running),
        [(EventKind::SpanBegin, "trace.test.own"), (EventKind::SpanEnd, "trace.test.own")]
    );
}

#[test]
fn simulated_schedule_advances_the_platforms_clock() {
    let platform = Platform::simulated(Seed(1), Faults::NONE);
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Trace });
    let executor = SimulatedExecutor::with_clock(Seed(1), platform.clock.clone());
    {
        let _whole = probe!("trace.test.schedule");
        executor.run(Box::new(|spawner: &Spawner| {
            for _ in 0..100 {
                spawner.spawn(Box::new(|_| drop(probe!("trace.test.scheduled"))));
            }
        }));
    }
    let trace = session.end();
    let mut times: Vec<u64> = trace
        .events
        .iter()
        .filter(|event| event.kind == EventKind::SpanBegin && trace.name(event) == "trace.test.scheduled")
        .map(|event| event.timestamp_ns)
        .collect();
    times.dedup();
    assert_eq!(times.len(), 100, "each job starts at its own virtual time");
    let whole_ns = trace.events[trace.events.len() - 1].timestamp_ns - trace.events[0].timestamp_ns;
    assert_eq!(whole_ns, 101 * SIMULATED_JOB_NS, "the root and its 100 jobs each take one step");
}

#[test]
fn executor_jobs_record_into_the_running_session() {
    let executor = ThreadExecutor::new(4);
    let session = session_counting(Level::Trace, None);
    executor.run(Box::new(|spawner| {
        for _ in 0..8 {
            spawner.spawn(Box::new(|_| drop(probe!("trace.test.in_worker"))));
        }
    }));
    let trace = session.end();
    let begins = kinds_and_names(&trace)
        .into_iter()
        .filter(|pair| *pair == (EventKind::SpanBegin, "trace.test.in_worker"))
        .count();
    assert_eq!(begins, 8);
}

#[test]
fn fault_probe_panics_at_its_probe_only() {
    let session = session_counting(Level::Trace, Some("trace.test.faulted"));
    drop(probe!("trace.test.healthy"));
    let panic = std::panic::catch_unwind(|| drop(probe!("trace.test.faulted"))).expect_err("the fault probe panics");
    let message = panic.downcast_ref::<String>().expect("a formatted message");
    assert_eq!(message, "fault injected at probe trace.test.faulted");
    let trace = session.end();
    assert_eq!(
        kinds_and_names(&trace)[2..],
        [(EventKind::SpanBegin, "trace.test.faulted"), (EventKind::SpanEnd, "trace.test.faulted")],
        "the unwinding closes the faulted span"
    );
}

#[test]
fn chrome_json_holds_every_event_with_phase_thread_and_arguments() {
    let session = session_counting(Level::Trace, None);
    {
        let _span = probe!("trace.test.chrome", 3);
        harness::log!(Level::Info, "trace.test.chrome_log", 1, 2);
        harness::log!(Level::Warn, "trace.test.chrome_text", text = "a path");
        harness::counter!("trace.test.chrome_counter", 5);
        harness::counter!("trace.test.chrome_counter", 4);
    }
    let json: serde_json::Value =
        serde_json::from_str(&session.end().chrome_json("build", Seed(0))).expect("the trace is JSON");
    assert_eq!(json["otherData"], serde_json::json!({ "build": "build", "seed": 0 }));
    let events = json["traceEvents"].as_array().expect("a traceEvents array");
    let phases: Vec<&str> = events.iter().map(|event| event["ph"].as_str().expect("a phase")).collect();
    assert_eq!(phases, ["B", "i", "i", "C", "C", "E"]);
    for event in events {
        assert!(event["ts"].is_number() && event["pid"] == 1 && event["tid"] == 0, "{event}");
    }
    assert_eq!(events[0]["name"], "trace.test.chrome");
    assert_eq!(events[0]["args"]["argument"], 3);
    assert_eq!(events[1]["args"]["arguments"], serde_json::json!([1, 2]));
    assert_eq!(events[1]["args"]["level"], "info");
    assert_eq!(events[2]["args"]["text"], "a path");
    assert_eq!(events[3]["args"]["value"], 5);
    assert_eq!(events[4]["args"]["value"], 9);
    assert_eq!(events[1]["ts"], 1.0);
}

/// Three additions in time order, the second by another thread: the exported totals rise with the time.
#[test]
fn chrome_json_counter_totals_rise_in_time_order_across_threads() {
    let session = session_counting(Level::Trace, None);
    harness::counter!("trace.test.shared", 1);
    ThreadExecutor::new(2).run(Box::new(|_| harness::counter!("trace.test.shared", 1)));
    harness::counter!("trace.test.shared", 1);
    let json: serde_json::Value =
        serde_json::from_str(&session.end().chrome_json("build", Seed(0))).expect("the trace is JSON");
    let events = json["traceEvents"].as_array().expect("a traceEvents array");
    let mut totals: Vec<(f64, u64)> = events
        .iter()
        .filter(|event| event["name"] == "trace.test.shared")
        .map(|event| (event["ts"].as_f64().expect("a time"), event["args"]["value"].as_u64().expect("a total")))
        .collect();
    totals.sort_by(|left, right| left.0.total_cmp(&right.0));
    assert_eq!(totals.iter().map(|(_, total)| *total).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(chrome_counter_total(&json, "trace.test.shared"), Some(3));
}

#[test]
fn trace_events_equal_across_two_runs() {
    let run = || {
        let session = session_counting(Level::Trace, None);
        for index in 0..100 {
            let _span = probe!("trace.test.repeat", index);
            harness::log!(Level::Debug, "trace.test.repeat_log", index, index * 2);
        }
        session.end().events
    };
    assert_eq!(run(), run());
}

#[test]
fn ring_keeps_its_capacity_of_newest_events() {
    let session = session_counting(Level::Trace, None);
    let count = harness::trace::RING_CAPACITY as u64 / 2 + 10;
    for index in 0..count {
        drop(probe!("trace.test.ring", index));
    }
    let trace = session.end();
    assert_eq!(trace.events.len(), harness::trace::RING_CAPACITY);
    assert_eq!(trace.events[0].arguments[0], 10);
    assert_eq!(trace.events[0].kind, EventKind::SpanBegin);
}

#[test]
fn chrome_counter_total_is_the_counters_running_total() {
    let session = session_counting(Level::Trace, None);
    harness::counter!("trace.test.total", 5);
    harness::counter!("trace.test.total", 4);
    harness::counter!("trace.test.other", 1);
    let json: serde_json::Value =
        serde_json::from_str(&session.end().chrome_json("build", Seed(0))).expect("the trace is JSON");
    assert_eq!(chrome_counter_total(&json, "trace.test.total"), Some(9));
    assert_eq!(chrome_counter_total(&json, "trace.test.never"), None);
}
