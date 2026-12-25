//! `crates/harness/src/log.rs`: leveled log events, texts and counters in the trace's rings, log events filtered
//! by the session's level, counters at every level, R-378.

use std::cell::Cell;

use harness::log::Level;
use harness::trace::EventKind;

use crate::trace::session_counting;

#[test]
fn level_parse_reads_compiler_log_values() {
    let parsed: Vec<Option<Level>> = ["error", "warn", "info", "debug", "trace", "loud", ""].map(Level::parse).to_vec();
    assert_eq!(
        parsed,
        [Some(Level::Error), Some(Level::Warn), Some(Level::Info), Some(Level::Debug), Some(Level::Trace), None, None]
    );
}

#[test]
fn session_level_filters_log_events() {
    let session = session_counting(Level::Warn, None);
    harness::log!(Level::Error, "log.test.error", 1, 0);
    harness::log!(Level::Warn, "log.test.warn", 2, 0);
    harness::log!(Level::Info, "log.test.info", 3, 0);
    harness::log!(Level::Trace, "log.test.trace", 4, 0);
    let trace = session.end();
    let names: Vec<&str> = trace.events.iter().map(|event| trace.name(event)).collect();
    assert_eq!(names, ["log.test.error", "log.test.warn"]);
    assert_eq!(trace.events[0].level, Level::Error as u8);
}

#[test]
fn counter_records_at_every_level() {
    let session = session_counting(Level::Error, None);
    harness::counter!("log.test.counter_at_error", 6);
    let trace = session.end();
    assert_eq!(trace.events.len(), 1);
    assert_eq!(trace.events[0].kind, EventKind::Counter);
    assert_eq!(trace.events[0].arguments[0], 6);
    assert_eq!(trace.name(&trace.events[0]), "log.test.counter_at_error");
}

#[test]
fn event_text_decodes_through_its_ring() {
    let session = session_counting(Level::Trace, None);
    harness::log!(Level::Warn, "log.test.text", text = "/project/main.nl: no such file");
    harness::log!(Level::Warn, "log.test.text", text = "second");
    harness::log!(Level::Info, "log.test.plain", 1, 2);
    let trace = session.end();
    let texts: Vec<Option<&str>> = trace.events.iter().map(|event| trace.text(event)).collect();
    assert_eq!(texts, [Some("/project/main.nl: no such file"), Some("second"), None]);
    assert!(trace.events[0].has_text);
    assert_eq!(trace.events[2].arguments, [1, 2]);
}

#[test]
fn log_outside_session_records_nothing() {
    harness::log!(Level::Error, "log.test.outside", 1, 1);
    harness::counter!("log.test.outside_counter", 1);
    let session = session_counting(Level::Trace, None);
    assert!(session.end().events.is_empty());
}

/// An event below the session's level, or outside a session, makes neither its text nor its arguments.
#[test]
fn log_makes_text_and_arguments_only_for_a_recorded_level() {
    let made = Cell::new(0);
    let text = || {
        made.set(made.get() + 1);
        "made"
    };
    let argument = || {
        made.set(made.get() + 1);
        made.get()
    };
    harness::log!(Level::Error, "log.test.lazy_text", text = text());
    harness::log!(Level::Error, "log.test.lazy_arguments", argument(), 0);
    assert_eq!(made.get(), 0, "outside a session");

    let session = session_counting(Level::Info, None);
    harness::log!(Level::Debug, "log.test.lazy_text", text = text());
    harness::log!(Level::Debug, "log.test.lazy_arguments", argument(), argument());
    assert_eq!(made.get(), 0, "below the session's level");
    harness::log!(Level::Info, "log.test.lazy_text", text = text());
    harness::log!(Level::Info, "log.test.lazy_arguments", argument(), argument());
    let trace = session.end();
    assert_eq!(trace.text(&trace.events[0]), Some("made"));
    assert_eq!((trace.events.len(), trace.events[1].arguments), (2, [2, 3]));
}
