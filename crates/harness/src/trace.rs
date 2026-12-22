//! Spans, log events and counters as 32-byte events in per-thread rings, COMPILER_SPEC, Tracing. The probe macro
//! opens a span and is the fault injection point; a session collects the events of the threads running its work and
//! writes them in Chrome's trace format.

use std::sync::Arc;

use crate::not_supported;
use crate::sim::Clock;

/// A static name: a probe, log message or counter, registered once per call site.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TraceName(pub u32);

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventKind {
    SpanBegin,
    SpanEnd,
    Log,
    Counter,
}

/// A span's argument, a log event's two arguments, or a counter's value in `arguments[0]`; a log text is
/// `arguments[1]`'s offset into the session's text ring when `has_text` is set.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Event {
    pub timestamp_ns: u64,
    pub arguments: [u64; 2],
    pub name: TraceName,
    pub kind: EventKind,
    pub level: u8,
    pub has_text: bool,
    pub thread: u8,
}

const _: () = assert!(size_of::<Event>() == 32);

pub fn name_register(_name: &'static str) -> TraceName {
    not_supported("P0")
}

pub struct SessionOptions {
    pub clock: Arc<dyn Clock>,
    /// The probe `-compiler_fault` names: reaching it panics.
    pub fault_probe: Option<String>,
    pub log_level: crate::log::Level,
}

/// The events recorded on the calling thread, and on every thread running a job spawned under it, until `end`.
pub struct Session {}

pub fn session_begin(_options: SessionOptions) -> Session {
    not_supported("P0")
}

impl Session {
    pub fn end(self) -> Trace {
        not_supported("P0")
    }
}

/// A session's events in recording order per thread, threads in order of first event.
pub struct Trace {
    pub events: Vec<Event>,
}

impl Trace {
    pub fn name(&self, _event: &Event) -> &'static str {
        not_supported("P0")
    }

    pub fn text(&self, _event: &Event) -> Option<&str> {
        not_supported("P0")
    }

    /// The Chrome trace format, which Perfetto loads.
    pub fn chrome_json(&self) -> String {
        not_supported("P0")
    }
}

/// Closes its span when dropped.
pub struct SpanGuard {}

impl Drop for SpanGuard {
    fn drop(&mut self) {}
}

/// Opens a span and injects the session's fault there; `probe!` registers the name once per call site.
pub fn span_begin(_name: TraceName, _argument: u64) -> SpanGuard {
    not_supported("P0")
}

/// `let _span = probe!("lex");` or `probe!("lex", bytes)`: opens a span until the guard drops.
#[macro_export]
macro_rules! probe {
    ($name:literal) => {
        $crate::probe!($name, 0)
    };
    ($name:literal, $argument:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        $crate::trace::span_begin(*NAME.get_or_init(|| $crate::trace::name_register($name)), $argument)
    }};
}
