//! The one logger, COMPILER_SPEC, Tracing: leveled, structured events and counters.
//!
//! `log!` and `counter!` register their name once per call site and call `event_record`, `event_text_record` or
//! `counter_add`, which hand the event to the calling thread's ring in `trace.rs`. A log event is a level, a static
//! name and two `u64` arguments; text beyond that goes to the ring's text. `log!` asks `trace::level_is_recorded` first.

use crate::trace::{self, TraceName};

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
    const ALL: [Self; 5] = [Self::Error, Self::Warn, Self::Info, Self::Debug, Self::Trace];

    /// `-compiler_log <level>` and `NYA_COMPILER_LOG`: `error`, `warn`, `info`, `debug` or `trace`.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.name() == text)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    /// The level an event's `level` byte holds.
    pub fn from_index(index: u8) -> Option<Self> {
        Self::ALL.get(usize::from(index)).copied()
    }
}

/// Records a log event when the session's level takes `level`.
pub fn event_record(level: Level, name: TraceName, arguments: [u64; 2]) {
    trace::log_record(level, name, arguments, None);
}

/// Records a log event whose text goes to the thread's text ring, when the session's level takes `level`.
pub fn event_text_record(level: Level, name: TraceName, text: &str) {
    trace::log_record(level, name, [0, 0], Some(text));
}

/// Adds `value` to a counter, an event recorded at every level.
pub fn counter_add(name: TraceName, value: u64) {
    trace::counter_record(name, value);
}

/// `log!(Level::Info, "lex.file", a, b)` or `log!(Level::Warn, "load.read", text = message)`. The text and the arguments
/// are made only when the calling thread's session takes the level, so an event that is not recorded formats nothing.
#[macro_export]
macro_rules! log {
    ($level:expr, $name:literal, text = $text:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        let level = $level;
        if $crate::trace::level_is_recorded(level) {
            $crate::log::event_text_record(level, *NAME.get_or_init(|| $crate::trace::name_register($name)), $text)
        }
    }};
    ($level:expr, $name:literal, $first:expr, $second:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        let level = $level;
        if $crate::trace::level_is_recorded(level) {
            let arguments = [$first, $second];
            $crate::log::event_record(level, *NAME.get_or_init(|| $crate::trace::name_register($name)), arguments)
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_parse_reads_every_name_back() {
        for level in Level::ALL {
            assert_eq!(Level::parse(level.name()), Some(level));
            assert_eq!(Level::from_index(level as u8), Some(level));
        }
        assert_eq!(Level::parse("INFO"), None);
        assert_eq!(Level::from_index(5), None);
    }
}
