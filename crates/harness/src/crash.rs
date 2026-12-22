//! The crash funnel, COMPILER_SPEC, The crash funnel: one panic hook and a catch around every command and job lead
//! here, and a report lands in `out/crash/compiler/<hash>.json` with the command, seed, query stack and last 4096
//! events. `not_supported` is the one allowed panic, reported as `not supported yet: P<n>`, exit 2, no report.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Once;

use crate::sim::{Platform, Seed};
use crate::trace::{self, ThreadStack};

/// Where under the project root the reports go.
pub const CRASH_DIRECTORY: &str = "out/crash/compiler";

/// The payload of `not_supported`: the phase that brings what was reached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NotSupported(pub &'static str);

/// Ends the current run at something a later phase brings, PROJECT_SPEC, Development.
pub fn not_supported(phase: &'static str) -> ! {
    std::panic::panic_any(NotSupported(phase))
}

/// What a crash report records about the run.
pub struct CrashContext {
    /// The compiler's version, R-010's commit and dirty flag.
    pub compiler_version: String,
    pub command: Vec<String>,
    pub seed: Seed,
    /// The project root, under whose `out/crash/compiler/` the report is written.
    pub root: PathBuf,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Crash {
    NotSupported(&'static str),
    /// A panic: its message and the report written through the platform's files.
    Internal {
        message: String,
        report: PathBuf,
    },
}

/// What the hook kept of the calling thread's last panic.
struct PanicRecord {
    message: String,
    location: Option<String>,
    stacks: Vec<ThreadStack>,
}

thread_local! {
    static PANIC_LAST: RefCell<Option<PanicRecord>> = const { RefCell::new(None) };
    static CATCH_DEPTH: Cell<u32> = const { Cell::new(0) };
}

static HOOK: Once = Once::new();

fn payload_message(payload: &dyn Any) -> String {
    if let Some(NotSupported(phase)) = payload.downcast_ref::<NotSupported>() {
        format!("not supported yet: {phase}")
    } else if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "a panic without a message".to_owned()
    }
}

/// Installs the one panic hook, in `main`, which keeps a panic's message and location for `catch`. A panic outside
/// any `catch` goes on to the hook installed before.
pub fn hook_install() {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
            let caught = CATCH_DEPTH.try_with(Cell::get).unwrap_or(0) > 0;
            if !caught {
                previous(info);
                return;
            }
            let record = PanicRecord {
                message: payload_message(info.payload()),
                location: info.location().map(|location| location.to_string()),
                stacks: trace::stacks_snapshot(),
            };
            let stored = PANIC_LAST.try_with(|last| last.try_borrow_mut().map(|mut last| *last = Some(record)));
            drop(stored);
        }));
    });
}

/// Keeps `CATCH_DEPTH` counted while `catch` runs its work, and restores it when the work unwinds.
struct CatchDepth;

impl CatchDepth {
    fn enter() -> Self {
        CATCH_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for CatchDepth {
    fn drop(&mut self) {
        CATCH_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Runs `work`, turning a panic into its `Crash` and, but for `NotSupported`, writing its report.
pub fn catch<Output, Work>(context: &CrashContext, platform: &Platform, work: Work) -> Result<Output, Crash>
where
    Work: FnOnce() -> Output + std::panic::UnwindSafe,
{
    let stack_depth = trace::stack_depth();
    PANIC_LAST.with(|last| last.borrow_mut().take());
    let depth = CatchDepth::enter();
    let result = std::panic::catch_unwind(work);
    drop(depth);
    let payload = match result {
        Ok(output) => return Ok(output),
        Err(payload) => payload,
    };
    let record = PANIC_LAST.with(|last| last.borrow_mut().take());
    let stacks_open = trace::stacks_snapshot();
    trace::stack_truncate(stack_depth);
    if let Some(NotSupported(phase)) = payload.downcast_ref::<NotSupported>() {
        return Err(Crash::NotSupported(phase));
    }
    let record = record.unwrap_or_else(|| PanicRecord {
        message: payload_message(payload.as_ref()),
        location: None,
        stacks: stacks_open,
    });
    let (report, written) = report_write(context, platform, &record);
    let message = match written {
        Ok(()) => record.message,
        Err(error) => format!("{} (the crash report {} was not written: {error})", record.message, report.display()),
    };
    Err(Crash::Internal { message, report })
}

/// The report's JSON: compiler version, command, seed, message, location, every thread's open probes and the last
/// events of the session with their names and texts.
fn report_json(context: &CrashContext, record: &PanicRecord) -> String {
    let stacks: Vec<serde_json::Value> = record
        .stacks
        .iter()
        .map(|stack| serde_json::json!({ "thread": stack.thread, "probes": stack.probes }))
        .collect();
    let events: Vec<serde_json::Value> = trace::crash_events()
        .map(|trace| trace.events.iter().map(|event| trace.event_json(event)).collect())
        .unwrap_or_default();
    let report = serde_json::json!({
        "compiler_version": context.compiler_version,
        "command": context.command,
        "seed": context.seed.0,
        "message": record.message,
        "location": record.location,
        "stacks": stacks,
        "events": events,
    });
    format!("{report:#}")
}

/// Writes the report to `out/crash/compiler/<xxh3 of its bytes>.json` under the context's root.
fn report_write(context: &CrashContext, platform: &Platform, record: &PanicRecord) -> (PathBuf, std::io::Result<()>) {
    let json = report_json(context, record);
    let hash = xxhash_rust::xxh3::xxh3_64(json.as_bytes());
    let path = context.root.join(Path::new(CRASH_DIRECTORY)).join(format!("{hash:016x}.json"));
    let written = platform.files.write(&path, json.as_bytes());
    (path, written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_message_reads_strings_and_phases() {
        assert_eq!(payload_message(&NotSupported("P3")), "not supported yet: P3");
        assert_eq!(payload_message(&"static text"), "static text");
        assert_eq!(payload_message(&String::from("owned text")), "owned text");
        assert_eq!(payload_message(&5u8), "a panic without a message");
    }
}
