//! `crates/harness/src/trace.rs`: per-thread rings of 32-byte events, sessions, the probe macro as fault injection
//! point and the Chrome trace format, R-378.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use harness::jobs::{Executor, JobContext, ThreadExecutor};
use harness::log::Level;
use harness::probe;
use harness::trace::{EventKind, Session, SessionOptions, Trace, chrome_counter_total, session_begin};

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
        fault_probe: fault_probe.map(str::to_owned),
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
        let _entered = context.enter();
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
    assert_eq!(kinds_and_names(&trace).last(), Some(&(EventKind::SpanBegin, "trace.test.faulted")));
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
    let json: serde_json::Value = serde_json::from_str(&session.end().chrome_json()).expect("the trace is JSON");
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
    let json: serde_json::Value = serde_json::from_str(&session.end().chrome_json()).expect("the trace is JSON");
    assert_eq!(chrome_counter_total(&json, "trace.test.total"), Some(9));
    assert_eq!(chrome_counter_total(&json, "trace.test.never"), None);
}
