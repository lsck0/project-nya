//! The one logger, COMPILER_SPEC, Tracing: leveled, structured events and counters in the trace's rings. A log event
//! is a level, a static name and two `u64` arguments; text beyond that goes to the session's text ring.

use crate::not_supported;
use crate::trace::TraceName;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    /// `-compiler_log <level>` and `NYA_COMPILER_LOG`: `error`, `warn`, `info`, `debug` or `trace`.
    pub fn parse(_text: &str) -> Option<Self> {
        not_supported("P0")
    }
}

pub fn event(_level: Level, _name: TraceName, _arguments: [u64; 2]) {
    not_supported("P0")
}

pub fn event_text(_level: Level, _name: TraceName, _text: &str) {
    not_supported("P0")
}

pub fn counter_add(_name: TraceName, _value: u64) {
    not_supported("P0")
}

/// `log!(Level::Info, "lex.file", a, b)` or `log!(Level::Warn, "load.read", text = message)`.
#[macro_export]
macro_rules! log {
    ($level:expr, $name:literal, text = $text:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        $crate::log::event_text($level, *NAME.get_or_init(|| $crate::trace::name_register($name)), $text)
    }};
    ($level:expr, $name:literal, $first:expr, $second:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        $crate::log::event($level, *NAME.get_or_init(|| $crate::trace::name_register($name)), [$first, $second])
    }};
}

/// `counter!("lex.tokens", count)`: adds to a counter, an event in the trace.
#[macro_export]
macro_rules! counter {
    ($name:literal, $value:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        $crate::log::counter_add(*NAME.get_or_init(|| $crate::trace::name_register($name)), $value)
    }};
}
