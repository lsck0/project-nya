//! The slots of `cargo xtask ci`, PROJECT_SPEC, Development: a few runs of one user build and test at once on a
//! machine, whatever checkout each is in, and the others wait in the order they came.
//!
//! 1. `Queue::machine` finds the user's queue, a runtime directory of numbered files.
//! 2. `Queue::ticket_take` adds the run's ticket, the next number, which the run holds locked while it waits and works.
//! 3. `Queue::runs_before` says how many runs must end first; the run asks again every `POLL`.
//! 4. Dropping the `Ticket` removes the file.
//!
//! The kernel drops the lock however the run ends, so a killed run leaves the queue at once, and the next run to look
//! removes its file.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Failures;

/// The directory of the tickets under `XDG_RUNTIME_DIR`, which is the user's own and empty after a boot.
const DIRECTORY: &str = "nya-ci";
/// Locked while a run reads the tickets, so that two take no number twice and none is removed before it is locked.
const GUARD_FILE: &str = "guard";
/// A run alternates between building on every core it may use and one long test.
const CORES_PER_SLOT: usize = 10;
/// How long a waiting run sleeps between two looks at the queue.
pub const POLL: Duration = Duration::from_millis(250);

pub struct Queue {
    pub directory: PathBuf,
    /// How many runs work at once.
    pub slots: usize,
}

impl Queue {
    /// The user's queue on this machine. The cores are the machine's, since `fence` lets a process see only some.
    pub fn machine() -> Result<Self, Failures> {
        let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|directory| !directory.is_empty()) else {
            return Err(Failures::one("ci", "slot", "XDG_RUNTIME_DIR is unset"));
        };
        let information = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let cores = information.lines().filter(|line| line.starts_with("processor")).count();
        Ok(Self { directory: Path::new(&runtime).join(DIRECTORY), slots: (cores / CORES_PER_SLOT).max(1) })
    }

    /// The next place in the queue.
    pub fn ticket_take(&self) -> Result<Ticket, Failures> {
        fs::create_dir_all(&self.directory).map_err(|error| failure(&self.directory, &error))?;
        self.with_guard_locked(|| {
            let number = self.tickets_held_list()?.into_iter().max().map_or(0, |last| last + 1);
            let path = self.directory.join(number.to_string());
            let lock = File::create(&path).map_err(|error| failure(&path, &error))?;
            lock.lock().map_err(|error| failure(&path, &error))?;
            Ok(Ticket { number, path, _lock: lock })
        })
    }

    /// How many runs must end before the ticket's may work, `None` when it may.
    pub fn runs_before(&self, ticket: &Ticket) -> Result<Option<usize>, Failures> {
        let live = self.with_guard_locked(|| self.tickets_held_list())?;
        let ahead = live.into_iter().filter(|number| *number < ticket.number).count();
        if ahead < self.slots { Ok(None) } else { Ok(Some(ahead + 1 - self.slots)) }
    }

    /// The numbers of the tickets a run holds; one nobody has locked is a killed run's, and goes.
    fn tickets_held_list(&self) -> Result<Vec<u64>, Failures> {
        let directory_failure = |error| failure(&self.directory, &error);
        let mut live = Vec::new();
        for entry in fs::read_dir(&self.directory).map_err(directory_failure)? {
            let path = entry.map_err(directory_failure)?.path();
            let name = path.file_name().and_then(|name| name.to_str());
            let Some(number) = name.and_then(|name| name.parse().ok()) else { continue };
            // A run that ends removes its ticket without the guard, so one may be gone since it was listed.
            let Ok(file) = File::open(&path) else { continue };
            match file.try_lock() {
                Ok(()) => {
                    let _ = fs::remove_file(&path);
                }
                Err(TryLockError::WouldBlock) => live.push(number),
                Err(TryLockError::Error(error)) => return Err(failure(&path, &error)),
            }
        }
        Ok(live)
    }

    fn with_guard_locked<Output>(&self, run: impl FnOnce() -> Result<Output, Failures>) -> Result<Output, Failures> {
        let path = self.directory.join(GUARD_FILE);
        let guard = File::create(&path).map_err(|error| failure(&path, &error))?;
        guard.lock().map_err(|error| failure(&path, &error))?;
        run()
    }
}

/// A run's place in the queue, given up when dropped.
pub struct Ticket {
    number: u64,
    path: PathBuf,
    /// Holds the lock; it closes on exec, so no process the run starts keeps it.
    _lock: File,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        // One left behind is unlocked, and the next run to look removes it.
        let _ = fs::remove_file(&self.path);
    }
}

fn failure(path: &Path, error: &std::io::Error) -> Failures {
    Failures::one("ci", "slot", format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};

    use super::*;
    use crate::traceability::line_print;

    /// Names the queue's directory to this test's own executable, started again as a run.
    const RUN_VARIABLE: &str = "NYA_TEST_QUEUE_RUN";
    const LINE_WAIT: Duration = Duration::from_secs(60);

    struct Run {
        child: Child,
        lines: Receiver<String>,
    }

    impl Run {
        fn start(directory: &Path) -> Self {
            let name = "queue::tests::two_runs_share_one_slot_and_a_killed_one_frees_it";
            let mut child = Command::new(std::env::current_exe().expect("the test has a path"))
                .args(["--exact", name, "--nocapture"])
                .env(RUN_VARIABLE, directory)
                .stdout(Stdio::piped())
                .spawn()
                .expect("the run starts");
            let output = BufReader::new(child.stdout.take().expect("its output is piped"));
            let (sender, lines) = channel();
            std::thread::spawn(move || {
                // libtest may have started the line with the test's name.
                for line in output.lines().map_while(Result::ok) {
                    if let Some((_, said)) = line.split_once("run: ") {
                        let _ = sender.send(said.to_owned());
                    }
                }
            });
            Self { child, lines }
        }

        fn line(&self) -> String {
            self.lines.recv_timeout(LINE_WAIT).expect("the run says how it stands")
        }

        fn waits(&self) -> bool {
            self.lines.recv_timeout(4 * POLL) == Err(RecvTimeoutError::Timeout)
        }
    }

    impl Drop for Run {
        /// Ends the run by a signal it cannot handle.
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("nya-xtask-queue-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        directory
    }

    fn told<Output>(result: Result<Output, Failures>) -> Output {
        result.unwrap_or_else(|failures| panic!("{:?}", failures.lines))
    }

    #[test]
    fn two_runs_share_one_slot_and_a_killed_one_frees_it() {
        if let Some(directory) = std::env::var_os(RUN_VARIABLE) {
            let queue = Queue { directory: directory.into(), slots: 1 };
            let ticket = told(queue.ticket_take());
            if let Some(runs) = told(queue.runs_before(&ticket)) {
                line_print(&format!("run: waits for {runs}"));
            }
            while told(queue.runs_before(&ticket)).is_some() {
                std::thread::sleep(POLL);
            }
            line_print("run: works");
            std::thread::sleep(4 * LINE_WAIT);
            return;
        }
        let directory = scratch("kill");
        let first = Run::start(&directory);
        assert_eq!(first.line(), "works");
        let second = Run::start(&directory);
        assert_eq!(second.line(), "waits for 1");
        let third = Run::start(&directory);
        assert_eq!(third.line(), "waits for 2");
        assert!(second.waits(), "the slot is taken");
        drop(first);
        assert_eq!(second.line(), "works");
        assert!(third.waits(), "the second came before it");
        drop(second);
        assert_eq!(third.line(), "works");
        drop(third);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn every_slot_fills_in_order_and_a_run_that_ends_leaves_no_ticket() {
        let queue = Queue { directory: scratch("fill"), slots: 2 };
        let take = || told(queue.ticket_take());
        let before = |ticket: &Ticket| told(queue.runs_before(ticket));
        let (first, second, third, fourth) = (take(), take(), take(), take());
        assert_eq!([&first, &second, &third, &fourth].map(before), [None, None, Some(1), Some(2)]);
        drop(second);
        assert_eq!([&first, &third, &fourth].map(before), [None, None, Some(1)]);
        drop((first, third, fourth));
        let left = fs::read_dir(&queue.directory).expect("the directory lists").count();
        assert_eq!(left, 1, "the guard alone stays");
        let _ = fs::remove_dir_all(&queue.directory);
    }
}
