//! How every test target starts `nya` and the programs `nya` built, shared through `#[path]`: they crash on purpose,
//! and a core dump of each would bury a real crash among the machine's. `core_limited` is for a command a test starts,
//! `platform_limited` for the commands `cli::run` starts inside the test's process, `core_limit_words` for a command that
//! a script or a configuration file starts.

use std::io;
use std::path::Path;
use std::sync::Arc;

use harness::sim::{
    Child, Environment, FileSystem, Platform, ProcessCommand, ProcessOutput, Processes, RealEnvironment,
    RealFileSystem, RealProcesses, StreamReceiver,
};

/// The variable the devenv names util-linux's `prlimit` in.
const PRLIMIT_VARIABLE: &str = "NYA_PRLIMIT";
/// One byte, the only limit at which the kernel hands a crash to no collector, core(5): at 0 one that reads the dump
/// from a pipe, systemd's, still records the crash.
const CORE_LIMIT_ARGUMENT: &str = "--core=1";
const LIMITS_PATH: &str = "/proc/self/limits";

/// `command` started through `prlimit`, so neither it nor what it starts leaves a core dump. `prlimit` becomes the
/// program, whose process id, exit code and signal stay its own. Without the words that limit it, the command as it is.
pub fn core_limited(command: &ProcessCommand) -> ProcessCommand {
    let program = command.program.to_str().expect("a test's program has a path in UTF-8").to_owned();
    let mut words = core_limit_words().into_iter().chain([program]).chain(command.arguments.iter().cloned());
    ProcessCommand {
        program: words.next().expect("the program is a word").into(),
        arguments: words.collect(),
        directory: command.directory.clone(),
        environment: command.environment.clone(),
    }
}

/// The words before a command line that keep it from leaving a core dump. None without a `prlimit`, or where no process
/// may raise its limit from 0.
pub fn core_limit_words() -> Vec<String> {
    let Some(prlimit) = RealEnvironment::new().variable(PRLIMIT_VARIABLE) else { return Vec::new() };
    if !RealFileSystem::new().exists(Path::new(&prlimit)) || core_limit_most().is_none_or(|most| most == "0") {
        return Vec::new();
    }
    vec![prlimit, CORE_LIMIT_ARGUMENT.to_owned(), "--".to_owned()]
}

/// The real platform, but every process it starts is `core_limited`.
pub fn platform_limited() -> Platform {
    Platform { processes: Arc::new(LimitedProcesses {}), ..Platform::real() }
}

struct LimitedProcesses {}

impl Processes for LimitedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        RealProcesses {}.run(&core_limited(command))
    }

    fn run_streamed(&self, command: &ProcessCommand, receive: &mut StreamReceiver<'_>) -> io::Result<Option<i32>> {
        RealProcesses {}.run_streamed(&core_limited(command), receive)
    }

    fn spawn(&self, command: &ProcessCommand) -> io::Result<Box<dyn Child>> {
        RealProcesses {}.spawn(&core_limited(command))
    }
}

/// The hard limit of this process's core dumps as Linux lists it, `None` on a system without the list.
fn core_limit_most() -> Option<String> {
    let limits = RealFileSystem::new().read(Path::new(LIMITS_PATH)).ok()?;
    let limits = String::from_utf8(limits).ok()?;
    let core = limits.lines().find_map(|line| line.strip_prefix("Max core file size"))?;
    core.split_whitespace().nth(1).map(str::to_owned)
}
