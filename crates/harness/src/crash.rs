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
//! Memory the machine refuses comes this way too: `memory_refusal_raise` raises it at the thread's next probe.
//!
//! A signal that stops a thread has no panic: the thread that watches for it, `crates/nya_native`'s handler, calls
//! `signal_report`, which writes the same report. `not_supported` is the one allowed panic: `catch` gives it back as
//! `Crash::NotSupported`, exit 2, no report is written, and the hook keeps no record of it.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, Location, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};

use crate::jobs::{JobContext, lock, lock_for_a_moment};
use crate::log::Level;
use crate::memory::OutOfMemory;
use crate::reserve::{self, ThreadStop};
use crate::sim::{Platform, Seed, panic_message};
use crate::trace::{SessionReader, ThreadStack};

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

/// `OutOfMemory` is a panic too, for memory the machine refused: it would refuse it to the rest of the same work.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Crash {
    NotSupported(&'static str),
    /// A panic: its message and the report written through the platform's files.
    Internal {
        message: String,
        report: PathBuf,
    },
    OutOfMemory {
        message: String,
        report: PathBuf,
    },
}

impl Crash {
    fn new(is_refusal: bool, message: String, report: PathBuf) -> Self {
        if is_refusal { Self::OutOfMemory { message, report } } else { Self::Internal { message, report } }
    }
}

/// One panic: its message, where it was raised and every thread's open probes at that moment, as the hook saw them. A
/// job's panic travels as this from the job's catch to the thread that reports it, so the report names the job's own.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PanicRecord {
    pub message: String,
    /// `None` for a panic no hook saw: `hook_install` was not called, or a payload was resumed.
    pub location: Option<Box<str>>,
    pub stacks: Vec<ThreadStack>,
    pub is_refusal: bool,
}

// A batch keeps one for each item's result, which `jobs::map` collects where it lies while the sizes agree.
const _: () = assert!(size_of::<PanicRecord>() == 72);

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

/// What takes a panic of the calling thread: the hook installed before, the `catch` around a server, which would end
/// with it, `server_run`, or the `catch` around one piece of work or around a job that work spawned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PanicReporter {
    Nobody,
    Server,
    Work,
}

thread_local! {
    /// The thread's last panic, as the hook saw it.
    static PANIC_LAST: RefCell<Option<PanicRecord>> = const { RefCell::new(None) };
    /// What reports a panic of the thread, in a job as on the thread that spawned it.
    static REPORTER: Cell<PanicReporter> = const { Cell::new(PanicReporter::Nobody) };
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
                    location: info.location().map(|location| location.to_string().into_boxed_str()),
                    stacks: SessionReader::of_thread().open_spans(),
                    is_refusal: info.payload().is::<OutOfMemory>(),
                };
                let stored = PANIC_LAST.try_with(|last| last.try_borrow_mut().map(|mut last| *last = Some(record)));
                drop(stored);
            }
            if REPORTER.try_with(Cell::get).unwrap_or(PanicReporter::Nobody) == PanicReporter::Nobody {
                previous(info);
            }
        }));
    });
}

/// What reports the calling thread's panics, carried into each job it spawns, `jobs::JobContext`.
pub(crate) fn reporter_capture() -> PanicReporter {
    REPORTER.with(Cell::get)
}

/// Restores, when dropped, what `REPORTER` was before `reporter_enter`.
pub(crate) struct ReporterGuard {
    previous: PanicReporter,
}

pub(crate) fn reporter_enter(reporter: PanicReporter) -> ReporterGuard {
    ReporterGuard { previous: REPORTER.with(|current| current.replace(reporter)) }
}

impl Drop for ReporterGuard {
    fn drop(&mut self) {
        REPORTER.with(|current| current.set(self.previous));
    }
}

/// Runs a server, whose requests and checks each run in a `catch_once` of their own: refused memory ends one of those
/// and never what stands between them.
pub fn server_run<Output, Serve>(serve: Serve) -> Output
where
    Serve: FnOnce() -> Output,
{
    let has_reporter = reporter_capture() != PanicReporter::Nobody;
    let _guard = has_reporter.then(|| reporter_enter(PanicReporter::Server));
    serve()
}

/// Unwinds with the memory the calling thread's work was refused, which the reserve answered in the machine's place, so
/// that the work ends where a panic may be raised and not inside the allocator. Work that no `catch` of its own reports
/// goes on, and so does an unwinding thread: the next probe of a `catch` raises it.
#[cold]
pub(crate) fn memory_refusal_raise() {
    if refusal_is_raised()
        && let Some(refusal) = reserve::refusal_take()
    {
        std::panic::panic_any(refusal);
    }
}

fn refusal_is_raised() -> bool {
    reporter_capture() == PanicReporter::Work && !std::thread::panicking()
}

/// Unwinds with the memory the calling thread's work was refused for a file of `file_bytes`, which std gives back as
/// an error of the read; a pipe has no length, so it is named after the bytes that stayed refused. It returns where
/// `memory_refusal_raise` does, and the read's error stands.
#[cold]
pub(crate) fn read_refusal_raise(file_bytes: usize) {
    let refused_bytes = reserve::unanswered_take();
    if refusal_is_raised()
        && let Some(refusal) = reserve::refusal_of(file_bytes.max(refused_bytes))
    {
        std::panic::panic_any(refusal);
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
    // What the hook and the unwinding were refused ends with the work, and is no refusal of the thread's next.
    let _ended = reserve::refusal_take();
    if let Some(phase) = payload.downcast_ref::<NotSupported>() {
        return Caught::NotSupported(*phase);
    }
    let payload = match payload.downcast::<PanicRecord>() {
        Ok(record) => return Caught::Panic(*record),
        Err(payload) => payload,
    };
    let message = panic_message_or_phase(payload.as_ref());
    let is_refusal = payload.is::<OutOfMemory>();
    // A payload may panic once more as it is dropped, and what that raises is left as it is.
    if let Err(raised) = std::panic::catch_unwind(AssertUnwindSafe(|| drop(payload))) {
        std::mem::forget(raised);
    }
    Caught::Panic(match seen {
        Some(record) if record.message == message => record,
        _ => PanicRecord { message, location: None, stacks: SessionReader::of_thread().open_spans(), is_refusal },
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

/// What crashes of one cause share: the message's first line without its digits, and the place. The digits and what
/// follows that line tell one time from the next, as the bytes of refused memory, the values of a failed `assert_eq!`
/// and the quiet point of a broken law.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct CrashCause {
    first_line: String,
    location: Option<Box<str>>,
}

/// The crashes a long session reported, each cause with its report.
#[derive(Default)]
pub struct CrashesReported(Mutex<BTreeMap<CrashCause, PathBuf>>);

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
    if reporter_capture() != PanicReporter::Work {
        // Of work that ended before it met a probe.
        let _ended = reserve::refusal_take();
    }
    let guard = reporter_enter(PanicReporter::Work);
    let result = panic_catch(work);
    drop(guard);
    let record = match result {
        Ok(output) => return Ok(output),
        Err(Caught::NotSupported(NotSupported(phase))) => return Err(Crash::NotSupported(phase)),
        Err(Caught::Panic(record)) => record,
    };
    let _reserve = reserve::report_begin();
    if !reserve::report_has_room() {
        let message = format!("{} (no crash report was written: the machine refuses memory for it)", record.message);
        return Err(Crash::new(record.is_refusal, message, context.root.join(CRASH_DIRECTORY)));
    }
    let first_line = record.message.lines().next().unwrap_or_default();
    let first_line = first_line.replace(|character: char| character.is_ascii_digit(), "");
    let cause = CrashCause { first_line, location: record.location.clone() };
    let is_refusal = record.is_refusal;
    let mut reported = lock(&reported.0);
    if let Some(report) = reported.get(&cause) {
        return Err(Crash::new(is_refusal, record.message, report.clone()));
    }
    let panicked = record.message.clone();
    let (message, report) =
        report_write(context, platform, CrashedWork { session: SessionReader::of_thread(), record });
    if message == panicked {
        reported.insert(cause, report.clone());
    }
    Err(Crash::new(is_refusal, message, report))
}

/// Writes the report of a thread a signal stopped, from the thread that watches for it, and returns the message and the
/// report's path. The running `catch` gives the report its context and events, `outside` when none runs. The stopped
/// thread keeps the locks it held, so each is asked for a moment, and what lies behind one it keeps is left out.
pub fn signal_report(stop: ThreadStop, outside: CrashContext, platform: &Platform) -> (String, PathBuf) {
    let running = lock_for_a_moment(&RUNNING).and_then(|mut running| running.take());
    let reader = running.as_ref().map_or_else(SessionReader::of_none, |(_, job)| job.stopped_session_reader());
    let signal = stop.signal;
    let message = match stop.refusal() {
        Some(refusal) => format!("the compiler was stopped by {signal}: {refusal}"),
        // Whoever uses a block without a look at whether it was given stops at a bad address.
        None if stop.refused_bytes > 0 => {
            format!("the compiler was stopped by {signal} after it was refused {} bytes", stop.refused_bytes)
        }
        None => format!("the compiler was stopped by {signal}"),
    };
    let record = PanicRecord { message, location: None, stacks: reader.open_spans(), is_refusal: false };
    let context = running.as_ref().map_or(&outside, |(context, _)| context);
    report_write(context, platform, CrashedWork { session: reader, record })
}

struct CrashedWork {
    session: SessionReader,
    record: PanicRecord,
}

/// The bytes of a report. They grow with the files a session read, so they are the one part of it that may be refused.
#[derive(Default)]
struct ReportText {
    bytes: Vec<u8>,
}

impl io::Write for ReportText {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        reserve::report_part(|| self.bytes.try_reserve(bytes.len()))?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ReportText {
    /// The member `name`, a list with one value on each line, each made only once the one before it is written.
    fn list_write<Values>(&mut self, name: &str, values: Values) -> io::Result<()>
    where
        Values: Iterator<Item = serde_json::Value>,
    {
        write!(self, ",\n\"{name}\": [")?;
        for (index, value) in values.enumerate() {
            let separator = if index == 0 { "" } else { "," };
            write!(self, "{separator}\n  {value}")?;
        }
        write!(self, "\n]")
    }
}

/// The report's JSON: compiler version, command, seed, message, location, every thread's open probes, each file
/// the session read with the xxh3 of its bytes, in path order, and the session's last events with their names and
/// texts.
fn report_json(context: &CrashContext, crashed: &CrashedWork) -> io::Result<Vec<u8>> {
    let CrashedWork { session, record } = crashed;
    let mut text = ReportText::default();
    write!(text, "{{\n\"compiler_version\": {}", serde_json::json!(context.compiler_version))?;
    for (name, value) in [
        ("command", serde_json::json!(context.command)),
        ("seed", context.seed.0.into()),
        ("message", serde_json::json!(record.message)),
        ("location", serde_json::json!(record.location)),
    ] {
        write!(text, ",\n\"{name}\": {value}")?;
    }
    let stacks = record.stacks.iter();
    text.list_write(
        "stacks",
        stacks.map(|stack| serde_json::json!({ "thread": stack.thread, "probes": stack.probes })),
    )?;
    session.inputs_read(|inputs| {
        text.list_write(
            "inputs",
            inputs.map(
                |(path, xxh3)| serde_json::json!({ "path": path.to_string_lossy(), "xxh3": format!("{xxh3:016x}") }),
            ),
        )
    })?;
    let trace = session.trace();
    let events = trace.iter().flat_map(|trace| trace.events.iter().map(|event| trace.event_json(event)));
    text.list_write("events", events)?;
    text.write_all(b"\n}\n")?;
    Ok(text.bytes)
}

/// Writes the report to `out/crash/compiler/<xxh3 of its bytes>.json` under the context's root, and returns the
/// record's message, saying so when the report was not written, with that path, or its directory's for a report the
/// machine has no memory for.
fn report_write(context: &CrashContext, platform: &Platform, crashed: CrashedWork) -> (String, PathBuf) {
    let directory = context.root.join(Path::new(CRASH_DIRECTORY));
    let json = report_json(context, &crashed);
    let message = crashed.record.message;
    let json = match json {
        Ok(json) => json,
        Err(error) => return (format!("{message} (no crash report was written: {error})"), directory),
    };
    let path = directory.join(format!("{:016x}.json", xxhash_rust::xxh3::xxh3_64(&json)));
    match platform.files.write(&path, &json) {
        Ok(()) => (message, path),
        Err(error) => (format!("{message} (the crash report {} was not written: {error})", path.display()), path),
    }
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
        let _reporter = reporter_enter(PanicReporter::Work);
        let recorded = |work: fn()| {
            PANIC_LAST.with(|last| last.borrow_mut().take());
            assert!(std::panic::catch_unwind(work).is_err());
            PANIC_LAST.with(|last| last.borrow_mut().take()).map(|record| record.message)
        };
        assert_eq!(recorded(|| not_supported("P3")), None);
        assert_eq!(recorded(|| panic!("a crash")), Some("a crash".to_owned()));
    }
}
