//! `crates/harness/src/crash.rs`: the panic hook and `catch`, `NotSupported` without a report and any other panic
//! with `out/crash/compiler/<hash>.json`, COMPILER_SPEC, The crash funnel.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use harness::crash::{Crash, CrashContext, catch, hook_install};
use harness::log::Level;
use harness::sim::{
    AgentLink, Clock, Console, Entropy, Environment, FileSystem, LocalSocket, LocalStream, Platform, ProcessCommand,
    ProcessOutput, Processes, Seed, UnreachableGitRemote,
};
use harness::{not_supported, probe};

use crate::trace::{CountingClock, session_counting};

const ROOT: &str = "/project";

/// Files in memory, the one part of the platform the crash funnel uses.
#[derive(Default)]
struct MemoryFiles {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
}

impl FileSystem for MemoryFiles {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.files.lock().unwrap().get(path).cloned().ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.files.lock().unwrap().insert(path.to_owned(), bytes.to_owned());
        Ok(())
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let files = self.files.lock().unwrap();
        Ok(files.keys().filter(|file| file.parent() == Some(path)).cloned().collect())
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
        files: files.clone(),
        clock,
        environment: Arc::new(Unreached),
        console: Arc::new(Unreached),
        entropy: Arc::new(Unreached),
        processes: Arc::new(Unreached),
        sockets: Arc::new(Unreached),
        agent: Arc::new(Unreached),
        git: Arc::new(UnreachableGitRemote::new()),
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
