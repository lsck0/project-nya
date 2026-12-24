//! How every test target starts `nya` and the programs `nya` built, shared through `#[path]`: they crash on purpose,
//! and a core dump of each would bury a real crash among the machine's. `core_limited` is for a command a test starts,
//! `platform_limited` for the commands `cli::run` starts inside the test's process.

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
/// program, whose process id, exit code and signal stay its own. Without a `prlimit`, or where no process may raise its
/// limit from 0, the command as it is.
pub fn core_limited(command: &ProcessCommand) -> ProcessCommand {
    let started = |program: &Path, arguments: Vec<String>| ProcessCommand {
        program: program.to_path_buf(),
        arguments,
        directory: command.directory.clone(),
        environment: command.environment.clone(),
    };
    let plain = || started(&command.program, command.arguments.clone());
    let Some(prlimit) = RealEnvironment::new().variable(PRLIMIT_VARIABLE) else { return plain() };
    if !RealFileSystem::new().exists(Path::new(&prlimit)) || core_limit_most().is_none_or(|most| most == "0") {
        return plain();
    }
    let mut arguments = vec![CORE_LIMIT_ARGUMENT.to_owned(), "--".to_owned()];
    arguments.push(command.program.to_str().expect("a test's program has a path in UTF-8").to_owned());
    arguments.extend(command.arguments.iter().cloned());
    started(Path::new(&prlimit), arguments)
}

/// The real platform, but every process it starts is `core_limited`.
pub fn platform_limited() -> Platform {
    Platform { processes: Arc::new(LimitedProcesses {}), ..Platform::real() }
}

struct LimitedProcesses {}

impl Processes for LimitedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        RealProcesses::new().run(&core_limited(command))
    }

    fn run_streamed(&self, command: &ProcessCommand, receive: &mut StreamReceiver<'_>) -> io::Result<Option<i32>> {
        RealProcesses::new().run_streamed(&core_limited(command), receive)
    }

    fn spawn(&self, command: &ProcessCommand) -> io::Result<Box<dyn Child>> {
        RealProcesses::new().spawn(&core_limited(command))
    }
}

/// The hard limit of this process's core dumps as Linux lists it, `None` on a system without the list.
fn core_limit_most() -> Option<String> {
    let limits = RealFileSystem::new().read(Path::new(LIMITS_PATH)).ok()?;
    let limits = String::from_utf8(limits).ok()?;
    let core = limits.lines().find_map(|line| line.strip_prefix("Max core file size"))?;
    core.split_whitespace().nth(1).map(str::to_owned)
}
