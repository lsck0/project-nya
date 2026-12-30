//! `crates/harness/src/crash.rs`: the panic hook and `catch`, `NotSupported` without a report and any other panic
//! with `out/crash/compiler/<hash>.json`, COMPILER_SPEC, The crash funnel.

use std::collections::BTreeMap;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use harness::crash::{
    Crash, CrashContext, CrashesReported, catch, catch_once, hook_install, panic_resume, signal_report,
};
use harness::invariant::{Invariants, Law, LawCheck};
use harness::jobs::{Executor, SimulatedExecutor, ThreadExecutor, map};
use harness::log::Level;
use harness::memory::{Memory, Unlimited};
use harness::reserve::ThreadStop;
use harness::sim::{
    AgentLink, Clock, Console, DirectoryEntry, Entropy, EntryKind, Environment, FaultKind, FaultPoints, Faults,
    FileSystem, LocalSocket, LocalStream, Platform, ProcessCommand, ProcessOutput, Processes, Seed,
    SimulatedFileSystem, UnreachableGitRemote,
};
use harness::trace::{name_register, span_begin};
use harness::{not_supported, probe};

use crate::trace::{CountingClock, session_counting};

const ROOT: &str = "/project";

/// Files in memory, the one part of the platform the crash funnel uses.
#[derive(Default)]
struct MemoryFiles {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
}

impl FileSystem for MemoryFiles {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        self.files.lock().unwrap().get(path).ok_or(io::ErrorKind::NotFound)?.clone_into(bytes);
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.files.lock().unwrap().insert(path.to_owned(), bytes.to_owned());
        Ok(())
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let files = self.files.lock().unwrap();
        let inside = files.keys().filter(|file| file.parent() == Some(path));
        Ok(inside.map(|file| DirectoryEntry { path: file.clone(), kind: EntryKind::File }).collect())
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        self.exists(path).then_some(EntryKind::File)
    }

    fn exists(&self, path: &Path) -> bool {
        self.files.lock().unwrap().contains_key(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.files.lock().unwrap().remove(path).map(drop).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut files = self.files.lock().unwrap();
        let bytes = files.remove(from).ok_or(io::ErrorKind::NotFound)?;
        files.insert(to.to_owned(), bytes);
        Ok(())
    }
}

/// The platform parts the crash funnel never reaches: each fails the test when called.
struct Unreached;

impl Environment for Unreached {
    fn arguments(&self) -> io::Result<Vec<String>> {
        panic!("the crash funnel reads no arguments")
    }
    fn variable(&self, _name: &str) -> Option<String> {
        panic!("the crash funnel reads no variable")
    }
    fn thread_count(&self) -> usize {
        panic!("the crash funnel reads no thread count")
    }
    fn current_directory(&self) -> io::Result<PathBuf> {
        panic!("the crash funnel reads no current directory")
    }
    fn executable_path(&self) -> io::Result<PathBuf> {
        panic!("the crash funnel reads no executable path")
    }
    fn temporary_directory(&self) -> PathBuf {
        panic!("the crash funnel reads no temporary directory")
    }
}

impl Console for Unreached {
    fn output_write(&self, _bytes: &[u8]) {
        panic!("the crash funnel writes no output")
    }
    fn error_write(&self, _bytes: &[u8]) {
        panic!("the crash funnel writes no error")
    }
    fn output_is_terminal(&self) -> bool {
        panic!("the crash funnel asks no terminal")
    }

    fn output_error(&self) -> Option<String> {
        panic!("the crash funnel asks no output error")
    }
}

impl Entropy for Unreached {
    fn fill(&self, _bytes: &mut [u8]) {
        panic!("the crash funnel draws no entropy")
    }
}

impl Processes for Unreached {
    fn run(&self, _command: &ProcessCommand) -> io::Result<ProcessOutput> {
        panic!("the crash funnel runs no process")
    }
}

impl LocalSocket for Unreached {
    fn connect(&self, _path: &Path) -> io::Result<Box<dyn LocalStream>> {
        panic!("the crash funnel opens no socket")
    }
}

impl AgentLink for Unreached {}

fn platform_with_memory_files() -> (Platform, Arc<MemoryFiles>) {
    let files = Arc::new(MemoryFiles::default());
    let clock: Arc<dyn Clock> = Arc::new(CountingClock::default());
    let platform = Platform {
        seed: Seed(1),
        simulated: true,
        faults: Arc::new(FaultPoints::new(Seed(1), Faults::NONE)),
        invariants: Arc::new(Invariants::new(Seed(1), 1)),
        files: files.clone(),
        clock,
        environment: Arc::new(Unreached),
        console: Arc::new(Unreached),
        entropy: Arc::new(Unreached),
        processes: Arc::new(Unreached),
        sockets: Arc::new(Unreached),
        agent: Arc::new(Unreached),
        git: Arc::new(UnreachableGitRemote {}),
        memory: Memory::new(Box::new(Unlimited)),
    };
    (platform, files)
}

fn context() -> CrashContext {
    CrashContext {
        compiler_version: "0123456789ab dirty".to_owned(),
        command: ["check", "/project/main.nl"].map(str::to_owned).to_vec(),
        seed: Seed(1),
        root: PathBuf::from(ROOT),
    }
}

fn report_read(files: &MemoryFiles, report: &Path) -> serde_json::Value {
    serde_json::from_slice(&files.read(report).expect("the report is written")).expect("the report is JSON")
}

#[test]
fn catch_returns_work_output_without_report() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    assert_eq!(catch(&context(), &platform, || 42), Ok(42));
    assert!(files.files.lock().unwrap().is_empty());
}

#[test]
fn not_supported_crashes_without_report() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let crash = catch(&context(), &platform, || not_supported("P3")).expect_err("not_supported panics");
    assert_eq!(crash, Crash::NotSupported("P3"));
    assert!(files.files.lock().unwrap().is_empty());
}

#[test]
fn not_supported_logs_where_it_was_reached() {
    hook_install();
    let (platform, _) = platform_with_memory_files();
    let session = session_counting(Level::Debug, None);
    let line = line!() + 1;
    let crash = catch(&context(), &platform, || not_supported("P3")).expect_err("not_supported panics");
    let trace = session.end();
    assert_eq!(crash, Crash::NotSupported("P3"));
    let logged = trace.events.iter().find(|event| trace.name(event) == "not_supported").expect("the place is logged");
    let place = trace.text(logged).expect("the event carries the place");
    assert!(place.starts_with(&format!("{}:{line}:", file!())), "{place}");
}

#[test]
fn panic_writes_report_named_by_its_hash() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let session = session_counting(Level::Trace, None);
    let crash = catch(&context(), &platform, || {
        let _span = probe!("crash.test.outer");
        harness::log!(Level::Warn, "crash.test.text", text = "the last words");
        harness::log!(Level::Info, "crash.test.values", 3, 4);
        let _inner = probe!("crash.test.inner");
        panic!("a compiler bug");
    })
    .expect_err("the work panics");
    drop(session.end());
    let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
    assert_eq!(message, "a compiler bug");
    assert_eq!(report.parent(), Some(Path::new("/project/out/crash/compiler")));
    let bytes = files.read(&report).expect("the report is written");
    let hash = format!("{:016x}.json", xxhash_rust::xxh3::xxh3_64(&bytes));
    assert_eq!(report.file_name().and_then(|name| name.to_str()), Some(hash.as_str()));

    let report = report_read(&files, &report);
    assert_eq!(report["compiler_version"], "0123456789ab dirty");
    assert_eq!(report["command"], serde_json::json!(["check", "/project/main.nl"]));
    assert_eq!(report["seed"], 1);
    assert_eq!(report["message"], "a compiler bug");
    assert!(report["location"].as_str().is_some_and(|location| location.contains("tests/harness/crash.rs")));
    assert_eq!(report["stacks"][0]["probes"], serde_json::json!(["crash.test.outer", "crash.test.inner"]));
    let events = report["events"].as_array().expect("the report holds its events");
    assert_eq!(events[0]["name"], "crash.test.outer");
    assert_eq!(events[0]["kind"], "span_begin");
    assert_eq!(events[1]["text"], "the last words");
    assert_eq!(events[1]["level"], "warn");
    assert_eq!(events[2]["arguments"], serde_json::json!([3, 4]));
}

/// A session that meets one panic again reports it once, and another one of its own.
#[test]
fn a_panic_met_again_has_one_report() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let reported = CrashesReported::default();
    let crash = |text: &str| {
        // The events of a session differ at each panic, and so would the reports.
        let work = AssertUnwindSafe(|| panic!("{text}"));
        match catch_once::<(), _>(&context(), &platform, &reported, work) {
            Err(Crash::Internal { message, report }) => (message, report),
            other => panic!("the work panics: {other:?}"),
        }
    };
    let first = crash("one");
    assert_eq!(crash("one"), first);
    let second = crash("two");
    assert_ne!(second.1, first.1);
    assert_eq!(files.files.lock().unwrap().len(), 2);
}

/// A law that stays broken says another quiet point each time and is one crash; at another place it is another.
#[test]
fn a_law_that_stays_broken_has_one_report_for_each_place() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let reported = CrashesReported::default();
    let laws = [Law { name: "count.zero", check: LawCheck::Always(|_: &u32, _, broken| broken.item(String::new)) }];
    let check = |place| {
        let work = AssertUnwindSafe(|| platform.invariants.laws_check(place, &1, &laws));
        catch_once(&context(), &platform, &reported, work).expect_err("the law is broken")
    };
    let messages: Vec<String> = (0..20).map(|_| format!("{:?}", check("test.point"))).collect();
    assert_ne!(messages[0], messages[1], "each panic names its own quiet point");
    assert_eq!(files.files.lock().unwrap().len(), 1);
    check("test.other");
    assert_eq!(files.files.lock().unwrap().len(), 2);
}

#[test]
fn fault_probe_crash_reports_its_probe_and_closes_its_spans() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let session = session_counting(Level::Trace, Some("crash.test.faulted"));
    let crash = catch(&context(), &platform, || {
        let _span = probe!("crash.test.around");
        drop(probe!("crash.test.faulted"));
    })
    .expect_err("the fault probe panics");
    drop(probe!("crash.test.after"));
    let trace = session.end();
    let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
    assert_eq!(message, "fault injected at probe crash.test.faulted");
    let report = report_read(&files, &report);
    assert_eq!(report["stacks"][0]["probes"], serde_json::json!(["crash.test.around", "crash.test.faulted"]));
    let last = trace.events.last().expect("the probe after the crash records");
    assert_eq!(trace.name(last), "crash.test.after");
}

#[test]
fn report_holds_last_4096_events() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let session = session_counting(Level::Trace, None);
    let crash = catch(&context(), &platform, || {
        for index in 0..5000 {
            harness::log!(Level::Debug, "crash.test.many", index, 0);
        }
        panic!("after many events");
    })
    .expect_err("the work panics");
    drop(session.end());
    let Crash::Internal { report, .. } = crash else { panic!("an internal crash, not {crash:?}") };
    let report = report_read(&files, &report);
    let events = report["events"].as_array().expect("the report holds its events");
    assert_eq!(events.len(), harness::trace::CRASH_EVENT_COUNT);
    assert_eq!(events[0]["arguments"][0], 5000 - 4096);
}

#[test]
fn panic_outside_session_reports_no_events() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let crash = catch(&context(), &platform, || panic!("no session")).expect_err("the work panics");
    let Crash::Internal { report, .. } = crash else { panic!("an internal crash, not {crash:?}") };
    let report = report_read(&files, &report);
    assert_eq!(report["events"], serde_json::json!([]));
    assert_eq!(report["message"], "no session");
}

/// The report of a map whose jobs each panic under `executor`, the first item's panic resumed as the loader's `results`
/// resumes it, and the crash's message.
fn map_crash_report(executor: &dyn Executor) -> (String, serde_json::Value) {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let session = session_counting(Level::Trace, None);
    let work = |item: u64| {
        let _span = probe!("crash.test.job");
        panic!("job {item} broke");
    };
    let crash = catch(
        &context(),
        &platform,
        AssertUnwindSafe(|| {
            let _span = probe!("crash.test.map");
            let results: Vec<Result<(), _>> = map(executor, vec![0, 1], Arc::new(work));
            if let Some(record) = results.into_iter().find_map(Result::err) {
                panic_resume(record);
            }
        }),
    )
    .expect_err("the first job's panic is resumed");
    drop(session.end());
    let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
    (message, report_read(&files, &report))
}

#[test]
fn job_panic_reports_its_own_message_location_and_stack_at_any_schedule() {
    let mut executors: Vec<Box<dyn Executor>> =
        vec![Box::new(ThreadExecutor::new(1)), Box::new(ThreadExecutor::new(4))];
    executors.extend((0..8).map(|seed| Box::new(SimulatedExecutor::new(Seed(seed))) as Box<dyn Executor>));
    for (index, executor) in executors.iter().enumerate() {
        let (message, report) = map_crash_report(executor.as_ref());
        assert_eq!(message, "job 0 broke", "executor {index}");
        assert_eq!(report["message"], "job 0 broke", "executor {index}");
        let location = report["location"].as_str().unwrap_or_default();
        assert!(location.contains("tests/harness/crash.rs"), "executor {index}: {location}");
        let stacks = report["stacks"].as_array().expect("the report holds its stacks");
        let open = |probe: &str| {
            stacks.iter().flat_map(|stack| stack["probes"].as_array()).flatten().any(|open| open == probe)
        };
        assert!(open("crash.test.map") && open("crash.test.job"), "executor {index}: {stacks:?}");
    }
}

/// Jobs that panic at the same moment, held until every thread runs one, each keep their own open probe: no thread's
/// snapshot of the stacks takes another's away. They meet by spinning, since waking from a `Barrier` spreads them
/// apart, and hold deep stacks, so the snapshots overlap in every run.
#[test]
fn jobs_panicking_together_each_record_their_own_stack() {
    const PROBES: [&str; 4] =
        ["crash.test.together.0", "crash.test.together.1", "crash.test.together.2", "crash.test.together.3"];
    const DEPTH: usize = 256;
    const ROUNDS: usize = 1000;
    hook_install();
    let (platform, _) = platform_with_memory_files();
    let executor = ThreadExecutor::new(PROBES.len());
    catch(
        &context(),
        &platform,
        AssertUnwindSafe(|| {
            for round in 0..ROUNDS {
                let session = session_counting(Level::Trace, None);
                let arrived = AtomicUsize::new(0);
                let work = move |item: usize| {
                    let _spans: Vec<_> = (0..DEPTH).map(|_| span_begin(name_register(PROBES[item]), 0)).collect();
                    arrived.fetch_add(1, Ordering::AcqRel);
                    while arrived.load(Ordering::Acquire) < PROBES.len() {
                        std::thread::yield_now();
                    }
                    panic!("job {item} broke");
                };
                let results: Vec<Result<(), _>> = map(&executor, (0..PROBES.len()).collect(), Arc::new(work));
                drop(session.end());
                for (item, result) in results.into_iter().enumerate() {
                    let record = result.expect_err("every job panics");
                    assert_eq!(record.message, format!("job {item} broke"));
                    let open = record.stacks.iter().any(|stack| stack.probes.last() == Some(&PROBES[item]));
                    assert!(open, "round {round}, job {item} has {} stacks", record.stacks.len());
                }
            }
        }),
    )
    .expect("every record holds its own probe");
}

/// Sets the flag when dropped, which an unwinding thread does once the hook has kept the panic's record.
struct FlagSetOnDrop(Arc<AtomicBool>);

impl Drop for FlagSetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// A form of a later phase that a thread raised and caught gets no record, and takes nothing from the next panic's: its
/// report holds the open spans of every thread.
#[test]
fn a_panic_after_forms_of_a_later_phase_reports_the_open_spans_of_every_thread() {
    const PROBES: [&str; 4] =
        ["crash.test.beside.0", "crash.test.beside.1", "crash.test.beside.2", "crash.test.beside.3"];
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let executor = ThreadExecutor::new(PROBES.len());
    let session = session_counting(Level::Trace, None);
    let arrived = AtomicUsize::new(0);
    let recorded = Arc::new(AtomicBool::new(false));
    let work = move |item: usize| {
        let _span = span_begin(name_register(PROBES[item]), 0);
        assert!(std::panic::catch_unwind(|| not_supported("P3")).is_err());
        arrived.fetch_add(1, Ordering::AcqRel);
        while arrived.load(Ordering::Acquire) < PROBES.len() {
            std::thread::yield_now();
        }
        if item == 0 {
            let _recorded = FlagSetOnDrop(recorded.clone());
            panic!("a real crash");
        }
        while !recorded.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
    };
    let crash = catch(
        &context(),
        &platform,
        AssertUnwindSafe(|| {
            let results: Vec<Result<(), _>> = map(&executor, (0..PROBES.len()).collect(), Arc::new(work));
            if let Some(record) = results.into_iter().find_map(Result::err) {
                panic_resume(record);
            }
        }),
    )
    .expect_err("the first job panics");
    drop(session.end());
    let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
    assert_eq!(message, "a real crash");
    let report = report_read(&files, &report);
    let stacks = report["stacks"].as_array().expect("the report holds its stacks");
    for probe in PROBES {
        let open = stacks.iter().any(|stack| stack["probes"] == serde_json::json!([probe]));
        assert!(open, "{probe} is open: {stacks:?}");
    }
}

#[test]
fn job_panic_in_a_bare_run_reports_its_location() {
    hook_install();
    for threads in [1, 4] {
        let (platform, files) = platform_with_memory_files();
        let executor = ThreadExecutor::new(threads);
        let crash = catch(
            &context(),
            &platform,
            AssertUnwindSafe(|| executor.run(Box::new(|spawner| spawner.spawn(Box::new(|_| panic!("a bare job")))))),
        )
        .expect_err("the job panics");
        let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
        assert_eq!(message, "a bare job", "{threads} threads");
        let report = report_read(&files, &report);
        assert!(report["location"].as_str().is_some_and(|location| location.contains("tests/harness/crash.rs")));
    }
}

/// A panic the work caught itself before resuming another payload is not the one reported.
#[test]
fn resumed_payload_wins_over_a_panic_caught_before_it() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let crash = catch(&context(), &platform, || {
        let caught = std::panic::catch_unwind(|| panic!("caught before"));
        assert!(caught.is_err());
        std::panic::resume_unwind(Box::new("resumed after".to_owned()));
    })
    .expect_err("the resumed payload unwinds");
    let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
    assert_eq!(message, "resumed after");
    let report = report_read(&files, &report);
    assert_eq!(report["message"], "resumed after");
    assert!(report["location"].is_null(), "no hook saw the resumed payload");
}

/// Sibling jobs at one faulted probe never nest it, whatever a caught job left behind.
#[test]
fn fault_probe_caught_in_a_job_leaves_no_probe_open() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let session = session_counting(Level::Trace, Some("crash.test.sibling"));
    let crash = catch(&context(), &platform, || {
        let _span = probe!("crash.test.siblings");
        let work = Arc::new(|_: u64| drop(probe!("crash.test.sibling")));
        if let Some(record) = map(&ThreadExecutor::new(1), vec![0, 1], work).into_iter().filter_map(Result::err).nth(1)
        {
            panic_resume(record);
        }
    })
    .expect_err("the second job's panic is resumed");
    drop(session.end());
    let Crash::Internal { report, .. } = crash else { panic!("an internal crash, not {crash:?}") };
    let report = report_read(&files, &report);
    assert_eq!(report["stacks"][0]["probes"], serde_json::json!(["crash.test.siblings", "crash.test.sibling"]));
}

/// Each file a session read is in the report by path with the hash of its bytes, once, in path order; a read outside
/// the session and a failed one are not.
#[test]
fn report_names_each_input_with_its_hash() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let sources = SimulatedFileSystem::new(Seed(1), Faults::NONE);
    for (path, bytes) in [("/project/b.nl", "scope b;\n"), ("/project/a.nl", "scope a;\n"), ("/other.nl", "")] {
        sources.write(Path::new(path), bytes.as_bytes()).expect("the simulated file system writes");
    }
    sources.read(Path::new("/other.nl")).expect("a read outside the session");
    let session = session_counting(Level::Trace, None);
    let crash = catch(
        &context(),
        &platform,
        AssertUnwindSafe(|| {
            for path in ["/project/b.nl", "/project/a.nl", "/project/b.nl", "/project/missing.nl"] {
                drop(sources.read(Path::new(path)));
            }
            panic!("after the reads");
        }),
    )
    .expect_err("the work panics");
    drop(session.end());
    let Crash::Internal { report, .. } = crash else { panic!("an internal crash, not {crash:?}") };
    let hash = |bytes: &[u8]| format!("{:016x}", xxhash_rust::xxh3::xxh3_64(bytes));
    assert_eq!(
        report_read(&files, &report)["inputs"],
        serde_json::json!([
            { "path": "/project/a.nl", "xxh3": hash(b"scope a;\n") },
            { "path": "/project/b.nl", "xxh3": hash(b"scope b;\n") },
        ])
    );
}

/// A read that fails for its caller is no input of the run, though it knows the file's length.
#[test]
fn report_leaves_out_a_file_whose_read_came_short() {
    hook_install();
    let (platform, files) = platform_with_memory_files();
    let faults = Arc::new(FaultPoints::new(Seed(1), Faults::NONE));
    let sources = SimulatedFileSystem::with_fault_points(faults.clone());
    for path in ["/project/short.nl", "/project/whole.nl"] {
        sources.write(Path::new(path), b"scope x;\n").expect("the simulated file system writes");
    }
    let session = session_counting(Level::Trace, None);
    let crash = catch(
        &context(),
        &platform,
        AssertUnwindSafe(|| {
            faults.rates_set(Faults::NONE.with(FaultKind::ReadShort, 1000));
            let short = sources.read(Path::new("/project/short.nl")).expect_err("the read comes short");
            assert_eq!(short.kind(), io::ErrorKind::UnexpectedEof);
            faults.rates_set(Faults::NONE);
            sources.read(Path::new("/project/whole.nl")).expect("another path reads");
            panic!("after the reads");
        }),
    )
    .expect_err("the work panics");
    drop(session.end());
    let Crash::Internal { message, report } = crash else { panic!("an internal crash, not {crash:?}") };
    assert_eq!(message, "after the reads");
    let hash = format!("{:016x}", xxhash_rust::xxh3::xxh3_64(b"scope x;\n"));
    assert_eq!(
        report_read(&files, &report)["inputs"],
        serde_json::json!([{ "path": "/project/whole.nl", "xxh3": hash }])
    );
}

/// The report of a thread that a signal stopped names what the thread was refused last: an `abort` is for it, and
/// another signal came after it.
#[test]
fn a_stopped_threads_report_names_the_bytes_it_was_refused() {
    let (platform, files) = platform_with_memory_files();
    for (signal, refused_bytes, wanted) in [
        ("SIGABRT", 4096, "the compiler was stopped by SIGABRT: no memory for 4096 bytes"),
        ("SIGSEGV", 4096, "the compiler was stopped by SIGSEGV after it was refused 4096 bytes"),
        ("SIGSEGV", 0, "the compiler was stopped by SIGSEGV"),
    ] {
        let (message, report) = signal_report(ThreadStop { signal, refused_bytes }, context(), &platform);
        assert!(message.starts_with(wanted), "{message}");
        assert_eq!(report_read(&files, &report)["message"], message);
    }
}
