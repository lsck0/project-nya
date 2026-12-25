//! The crash funnel, COMPILER_SPEC, The crash funnel: a panic that ends a command becomes one report in
//! `out/crash/compiler/<hash>.json`.
//!
//! A panic goes through these steps:
//!
//! 1. The hook of `hook_install` keeps what it saw as a `PanicRecord`: message, place and every thread's open spans.
//! 2. `panic_catch` stops the panic at its job and takes that record, and `Caught::resume` carries it to the caller.
//! 3. `catch`, around every command, receives it at the end.
//! 4. `report_json` puts the command, the seed, the files read and the last events beside it.
//! 5. `report_write` writes the report through the platform's files.
//!
//! A signal that stops a thread has no panic: the thread that watches for it, `crates/nya_native`'s handler, calls
//! `signal_report`, which writes the same report. `not_supported` is the one allowed panic: `catch` gives it back as
//! `Crash::NotSupported`, exit 2, no report is written, and the hook keeps no record of it.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, Location, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};

use crate::jobs::{JobContext, lock};
use crate::log::Level;
use crate::memory::OutOfMemory;
use crate::sim::{Platform, Seed, panic_message};
use crate::trace::{self, ThreadStack};

/// Where under the project root the reports go.
pub const CRASH_DIRECTORY: &str = "out/crash/compiler";

/// The payload of `not_supported`: the phase that brings what was reached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NotSupported(pub &'static str);

/// Ends the current run at something a later phase brings, PROJECT_SPEC, Development. The compiler's debug log says
/// where it was reached.
#[track_caller]
pub fn not_supported(phase: &'static str) -> ! {
    let place = Location::caller().to_string();
    crate::log!(Level::Debug, "not_supported", text = &place);
    std::panic::panic_any(NotSupported(phase))
}

/// Runs `work` and returns the phase it stopped at when it reached `not_supported`; any other panic goes on.
pub fn not_supported_catch<Output>(work: impl FnOnce() -> Output) -> Result<Output, NotSupported> {
    panic_catch(work).map_err(|caught| match caught {
        Caught::NotSupported(phase) => phase,
        Caught::Panic(record) => panic_resume(record),
    })
}

/// What a crash report records about the run.
#[derive(Clone)]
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

/// One panic: its message, where it was raised and every thread's open probes at that moment, as the hook saw them. A
/// job's panic travels as this from the job's catch to the thread that reports it, so the report names the job's own.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PanicRecord {
    pub message: String,
    /// `None` for a panic no hook saw: `hook_install` was not called, or a payload was resumed.
    pub location: Option<String>,
    pub stacks: Vec<ThreadStack>,
}

/// What `panic_catch` caught.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Caught {
    NotSupported(NotSupported),
    Panic(PanicRecord),
}

impl Caught {
    /// Goes on unwinding on the calling thread, past the hook, which has seen the panic.
    pub(crate) fn resume(self) -> ! {
        match self {
            Self::NotSupported(phase) => std::panic::resume_unwind(Box::new(phase)),
            Self::Panic(record) => panic_resume(record),
        }
    }
}

/// Raises a job's panic on the calling thread with its record as the payload, which `catch` reports as it stands.
pub fn panic_resume(record: PanicRecord) -> ! {
    std::panic::resume_unwind(Box::new(record))
}

thread_local! {
    /// The thread's last panic, as the hook saw it.
    static PANIC_LAST: RefCell<Option<PanicRecord>> = const { RefCell::new(None) };
    /// Whether the thread runs work whose panic a `catch` reports, its own or, in a job, the spawning thread's.
    static REPORTED: Cell<bool> = const { Cell::new(false) };
}

static HOOK: Once = Once::new();

/// The context and the trace session of the last `catch` entered and still running, which `signal_report` reads from
/// another thread than the one that crashed. `catch_once` leaves it as it is: the jobs of `nya lsp`, each in one of its
/// own, run inside the command's one `catch`.
static RUNNING: Mutex<Option<(CrashContext, JobContext)>> = Mutex::new(None);

pub(crate) fn panic_message_or_phase(payload: &(dyn Any + Send)) -> String {
    match payload.downcast_ref::<NotSupported>() {
        Some(NotSupported(phase)) => format!("not supported yet: {phase}"),
        None => match payload.downcast_ref::<OutOfMemory>() {
            Some(refusal) => refusal.to_string(),
            None => panic_message(payload).unwrap_or("a panic without a message").to_owned(),
        },
    }
}

/// Installs the one panic hook, in `main`, which keeps each panic's record for the catch that takes it. A panic no
/// `catch` reports goes on to the hook installed before. A form of a later phase gets no record: no catch reads one of it,
/// and a check may raise thousands, each of which would wait for the stack of every thread.
pub fn hook_install() {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
            if !info.payload().is::<NotSupported>() {
                let record = PanicRecord {
                    message: panic_message_or_phase(info.payload()),
                    location: info.location().map(|location| location.to_string()),
                    stacks: trace::open_spans_snapshot(),
                };
                let stored = PANIC_LAST.try_with(|last| last.try_borrow_mut().map(|mut last| *last = Some(record)));
                drop(stored);
            }
            if !REPORTED.try_with(Cell::get).unwrap_or(false) {
                previous(info);
            }
        }));
    });
}

/// Whether the calling thread's panics are reported by a `catch`, carried into each job it spawns, `jobs::JobContext`.
pub(crate) fn reported_capture() -> bool {
    REPORTED.with(Cell::get)
}

/// Restores, when dropped, what `REPORTED` was before `reported_enter`.
pub(crate) struct ReportedGuard {
    previous: bool,
}

pub(crate) fn reported_enter(reported: bool) -> ReportedGuard {
    ReportedGuard { previous: REPORTED.with(|current| current.replace(reported)) }
}

impl Drop for ReportedGuard {
    fn drop(&mut self) {
        REPORTED.with(|current| current.set(self.previous));
    }
}

/// Runs `work`, turning a panic into its record: the one its payload carries when a job's panic was resumed, else the
/// hook's when it saw this payload's message, else the message alone, so a panic `work` caught itself is never taken
/// for the one that ended it.
pub(crate) fn panic_catch<Output>(work: impl FnOnce() -> Output) -> Result<Output, Caught> {
    let outer = PANIC_LAST.with(|last| last.borrow_mut().take());
    let result = std::panic::catch_unwind(AssertUnwindSafe(work));
    let seen = PANIC_LAST.with(|last| last.replace(outer));
    result.map_err(|payload| payload_read(payload, seen))
}

/// `panic_catch` for the few steps around a job, which costs nothing unless they panic. A record that an outer panic
/// left is then lost.
pub(crate) fn context_panic_catch<Work>(work: Work) -> Result<(), Caught>
where
    Work: FnOnce(),
{
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .map_err(|payload| payload_read(payload, PANIC_LAST.with(|last| last.borrow_mut().take())))
}

/// What a panic's payload and the record the hook kept last tell of it.
fn payload_read(payload: Box<dyn Any + Send>, seen: Option<PanicRecord>) -> Caught {
    if let Some(phase) = payload.downcast_ref::<NotSupported>() {
        return Caught::NotSupported(*phase);
    }
    let payload = match payload.downcast::<PanicRecord>() {
        Ok(record) => return Caught::Panic(*record),
        Err(payload) => payload,
    };
    let message = panic_message_or_phase(payload.as_ref());
    // A payload may panic once more as it is dropped, and what that raises is left as it is.
    if let Err(raised) = std::panic::catch_unwind(AssertUnwindSafe(|| drop(payload))) {
        std::mem::forget(raised);
    }
    Caught::Panic(match seen {
        Some(record) if record.message == message => record,
        _ => PanicRecord { message, location: None, stacks: trace::open_spans_snapshot() },
    })
}

/// Runs `work`, turning a panic, its own or a job's resumed in it, into its `Crash` and, but for `NotSupported`,
/// writing its report.
pub fn catch<Output, Work>(context: &CrashContext, platform: &Platform, work: Work) -> Result<Output, Crash>
where
    Work: FnOnce() -> Output + std::panic::UnwindSafe,
{
    *lock(&RUNNING) = Some((context.clone(), JobContext::capture()));
    let result = catch_once(context, platform, &CrashesReported::default(), work);
    lock(&RUNNING).take();
    result
}

/// The crashes a long session reported: each message's first line and place, with its report. What follows that line
/// tells one time from the next, as the values of a failed `assert_eq!` and the quiet point of a broken law.
#[derive(Default)]
pub struct CrashesReported(Mutex<BTreeMap<(String, Option<String>), PathBuf>>);

/// `catch` in a session that meets one panic many times, as `nya lsp` does while its cause is typed on: a panic
/// `reported` holds gives the report written for it and writes none.
pub fn catch_once<Output, Work>(
    context: &CrashContext,
    platform: &Platform,
    reported: &CrashesReported,
    work: Work,
) -> Result<Output, Crash>
where
    Work: FnOnce() -> Output + std::panic::UnwindSafe,
{
    let guard = reported_enter(true);
    let result = panic_catch(work);
    drop(guard);
    let record = match result {
        Ok(output) => return Ok(output),
        Err(Caught::NotSupported(NotSupported(phase))) => return Err(Crash::NotSupported(phase)),
        Err(Caught::Panic(record)) => record,
    };
    let place = (record.message.lines().next().unwrap_or_default().to_owned(), record.location.clone());
    let mut reported = lock(&reported.0);
    if let Some(report) = reported.get(&place) {
        return Err(Crash::Internal { message: record.message, report: report.clone() });
    }
    let panicked = record.message.clone();
    let (message, report) = report_write(context, platform, record);
    if message == panicked {
        reported.insert(place, report.clone());
    }
    Err(Crash::Internal { message, report })
}

/// Writes the report of a thread `signal` stopped, from the thread that watches for it, and returns the message and
/// the report's path. The running `catch` gives the report its context and events, `outside` when none runs.
pub fn signal_report(signal: &str, outside: CrashContext, platform: &Platform) -> (String, PathBuf) {
    let running = lock(&RUNNING).take();
    let entered = running.as_ref().map(|(_, session)| session.install());
    let message = format!("the compiler was stopped by {signal}");
    let record = PanicRecord { message, location: None, stacks: trace::open_spans_snapshot() };
    let context = running.as_ref().map_or(&outside, |(context, _)| context);
    let reported = report_write(context, platform, record);
    drop(entered);
    reported
}

/// The report's JSON: compiler version, command, seed, message, location, every thread's open probes, each file
/// the session read with the xxh3 of its bytes, in path order, and the session's last events with their names and
/// texts.
fn report_json(context: &CrashContext, record: &PanicRecord) -> String {
    let stacks: Vec<serde_json::Value> = record
        .stacks
        .iter()
        .map(|stack| serde_json::json!({ "thread": stack.thread, "probes": stack.probes }))
        .collect();
    let events: Vec<serde_json::Value> = trace::crash_trace()
        .map(|trace| trace.events.iter().map(|event| trace.event_json(event)).collect())
        .unwrap_or_default();
    let inputs: Vec<serde_json::Value> = trace::input_hashes_snapshot()
        .iter()
        .map(
            |input| serde_json::json!({ "path": input.path.to_string_lossy(), "xxh3": format!("{:016x}", input.xxh3) }),
        )
        .collect();
    let report = serde_json::json!({
        "compiler_version": context.compiler_version,
        "command": context.command,
        "seed": context.seed.0,
        "message": record.message,
        "location": record.location,
        "stacks": stacks,
        "inputs": inputs,
        "events": events,
    });
    format!("{report:#}")
}

/// Writes the report to `out/crash/compiler/<xxh3 of its bytes>.json` under the context's root, and returns the
/// record's message, saying so when the report was not written, with that path.
fn report_write(context: &CrashContext, platform: &Platform, record: PanicRecord) -> (String, PathBuf) {
    let json = report_json(context, &record);
    let hash = xxhash_rust::xxh3::xxh3_64(json.as_bytes());
    let path = context.root.join(Path::new(CRASH_DIRECTORY)).join(format!("{hash:016x}.json"));
    let message = match platform.files.write(&path, json.as_bytes()) {
        Ok(()) => record.message,
        Err(error) => format!("{} (the crash report {} was not written: {error})", record.message, path.display()),
    };
    (message, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_message_or_phase_reads_strings_and_phases() {
        assert_eq!(panic_message_or_phase(&NotSupported("P3")), "not supported yet: P3");
        let refusal = OutOfMemory { wanted_bytes: 1 << 16, taken_bytes: 3 << 16 };
        assert_eq!(panic_message_or_phase(&refusal), refusal.to_string());
        assert_eq!(panic_message_or_phase(&"static text"), "static text");
        assert_eq!(panic_message_or_phase(&String::from("owned text")), "owned text");
        assert_eq!(panic_message_or_phase(&5u8), "a panic without a message");
    }

    #[test]
    fn the_hook_records_a_panic_and_no_form_of_a_later_phase() {
        hook_install();
        let _reported = reported_enter(true);
        let recorded = |work: fn()| {
            PANIC_LAST.with(|last| last.borrow_mut().take());
            assert!(std::panic::catch_unwind(work).is_err());
            PANIC_LAST.with(|last| last.borrow_mut().take()).map(|record| record.message)
        };
        assert_eq!(recorded(|| not_supported("P3")), None);
        assert_eq!(recorded(|| panic!("a crash")), Some("a crash".to_owned()));
    }
}
