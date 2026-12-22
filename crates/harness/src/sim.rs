//! Every source of nondeterminism behind one trait, real and simulated, COMPILER_SPEC, Deterministic simulation with
//! seeds and faults. `RealFileSystem` is the one way any code touches files.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::not_supported;

// ------------------------------------------------------------------------------------------------------------ seeds

/// The one number a run replays from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Seed(pub u64);

/// xoshiro256**, seeded through splitmix64.
pub struct Random {}

impl Random {
    pub fn from_seed(_seed: Seed) -> Self {
        not_supported("P0")
    }

    pub fn next_u64(&mut self) -> u64 {
        not_supported("P0")
    }

    /// A draw in `0..bound`, without modulo bias; `bound` is at least 1.
    pub fn below(&mut self, _bound: u64) -> u64 {
        not_supported("P0")
    }
}

/// The simulated platform's fault rates, each in draws per thousand at its probe point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Faults {
    pub read_slow_per_mille: u16,
    pub read_error_per_mille: u16,
    pub read_short_per_mille: u16,
    pub file_missing_per_mille: u16,
}

impl Faults {
    pub const NONE: Self =
        Self { read_slow_per_mille: 0, read_error_per_mille: 0, read_short_per_mille: 0, file_missing_per_mille: 0 };

    /// The rates the simulation suites run under.
    pub const STANDARD: Self = Self {
        read_slow_per_mille: 100,
        read_error_per_mille: 20,
        read_short_per_mille: 20,
        file_missing_per_mille: 10,
    };
}

// ----------------------------------------------------------------------------------------------------------- traits

pub trait FileSystem: Send + Sync {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Writes the whole file, creating its parent directories.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// The directory's entries, sorted by path.
    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>>;
    fn exists(&self, path: &Path) -> bool;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
}

/// Monotonic time in nanoseconds since the clock's creation.
pub trait Clock: Send + Sync {
    fn now_ns(&self) -> u64;
}

pub trait Environment: Send + Sync {
    /// The process arguments without the program name.
    fn arguments(&self) -> Vec<String>;
    fn variable(&self, name: &str) -> Option<String>;
    fn thread_count(&self) -> usize;
    fn current_directory(&self) -> io::Result<PathBuf>;
    fn executable_path(&self) -> io::Result<PathBuf>;
    fn temporary_directory(&self) -> PathBuf;
}

pub trait Console: Send + Sync {
    fn output_write(&self, bytes: &[u8]);
    fn error_write(&self, bytes: &[u8]);
    fn output_is_terminal(&self) -> bool;
}

pub trait Entropy: Send + Sync {
    fn fill(&self, bytes: &mut [u8]);
}

pub struct ProcessCommand {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub directory: Option<PathBuf>,
    pub environment: Vec<(String, String)>,
}

pub struct ProcessOutput {
    /// The exit code, `None` when a signal ended the process.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub trait Processes: Send + Sync {
    /// Runs the command to its end and returns its exit code and output.
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput>;
}

// ------------------------------------------------------------------------------------------------------------- real

#[derive(Default)]
pub struct RealFileSystem {}

impl RealFileSystem {
    pub fn new() -> Self {
        not_supported("P0")
    }
}

impl FileSystem for RealFileSystem {
    fn read(&self, _path: &Path) -> io::Result<Vec<u8>> {
        not_supported("P0")
    }

    fn write(&self, _path: &Path, _bytes: &[u8]) -> io::Result<()> {
        not_supported("P0")
    }

    fn read_dir(&self, _path: &Path) -> io::Result<Vec<PathBuf>> {
        not_supported("P0")
    }

    fn exists(&self, _path: &Path) -> bool {
        not_supported("P0")
    }

    fn remove_file(&self, _path: &Path) -> io::Result<()> {
        not_supported("P0")
    }
}

// -------------------------------------------------------------------------------------------------------- simulated

/// An in-memory `BTreeMap` of files; reads draw slow reads, `EIO`, short reads and missing files from the seed.
pub struct SimulatedFileSystem {}

impl SimulatedFileSystem {
    pub fn new(_seed: Seed, _faults: Faults) -> Self {
        not_supported("P0")
    }
}

impl FileSystem for SimulatedFileSystem {
    fn read(&self, _path: &Path) -> io::Result<Vec<u8>> {
        not_supported("P0")
    }

    fn write(&self, _path: &Path, _bytes: &[u8]) -> io::Result<()> {
        not_supported("P0")
    }

    fn read_dir(&self, _path: &Path) -> io::Result<Vec<PathBuf>> {
        not_supported("P0")
    }

    fn exists(&self, _path: &Path) -> bool {
        not_supported("P0")
    }

    fn remove_file(&self, _path: &Path) -> io::Result<()> {
        not_supported("P0")
    }
}

/// Captured standard output and error, compared by the test.
#[derive(Default)]
pub struct SimulatedConsole {}

impl SimulatedConsole {
    pub fn new() -> Self {
        not_supported("P0")
    }

    pub fn output(&self) -> Vec<u8> {
        not_supported("P0")
    }

    pub fn error(&self) -> Vec<u8> {
        not_supported("P0")
    }
}

impl Console for SimulatedConsole {
    fn output_write(&self, _bytes: &[u8]) {
        not_supported("P0")
    }

    fn error_write(&self, _bytes: &[u8]) {
        not_supported("P0")
    }

    fn output_is_terminal(&self) -> bool {
        not_supported("P0")
    }
}

/// A fixed map of variables and arguments and a fixed thread count, from the scenario.
pub struct SimulatedEnvironment {}

impl SimulatedEnvironment {
    pub fn new(_arguments: Vec<String>, _variables: Vec<(String, String)>, _thread_count: usize) -> Self {
        not_supported("P0")
    }
}

impl Environment for SimulatedEnvironment {
    fn arguments(&self) -> Vec<String> {
        not_supported("P0")
    }

    fn variable(&self, _name: &str) -> Option<String> {
        not_supported("P0")
    }

    fn thread_count(&self) -> usize {
        not_supported("P0")
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        not_supported("P0")
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        not_supported("P0")
    }

    fn temporary_directory(&self) -> PathBuf {
        not_supported("P0")
    }
}

// --------------------------------------------------------------------------------------------------------- platform

/// One `Arc` per trait and the seed; a job and the database each hold a clone. The executor is no field: `cli::run`
/// builds it after parsing its flags.
#[derive(Clone)]
pub struct Platform {
    pub seed: Seed,
    pub files: Arc<dyn FileSystem>,
    pub clock: Arc<dyn Clock>,
    pub environment: Arc<dyn Environment>,
    pub console: Arc<dyn Console>,
    pub entropy: Arc<dyn Entropy>,
    pub processes: Arc<dyn Processes>,
}

impl Platform {
    /// The real implementations, seeded from `Entropy` so a run still names its seed.
    pub fn real() -> Self {
        not_supported("P0")
    }

    /// The seeded implementations: files in memory with `faults`, virtual time, a fixed environment of one thread and
    /// no variables, a captured console, entropy drawn from the seed, processes that refuse to spawn.
    pub fn simulated(_seed: Seed, _faults: Faults) -> Self {
        not_supported("P0")
    }
}

// ----------------------------------------------------------------------------------------------------- seeded tests

/// `NYA_CI`'s mode, `full` when unset, PROJECT_SPEC, Development.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CiMode {
    Full,
    Sample,
    Nightly,
}

/// A seeded test: its target and name print in the replay line, its budgets pick its seeds.
pub struct SeededTest {
    pub target: &'static str,
    pub name: &'static str,
    pub seeds_full: u64,
    pub seeds_nightly: u64,
}

pub fn ci_mode(_environment: &dyn Environment) -> CiMode {
    not_supported("P0")
}

/// The seeds a test runs: `NYA_SEED` alone when set, else `0..seeds_full` under `full`, `0..seeds_nightly` under
/// `nightly`, and under `sample` those of the full range whose hash with the test name and `NYA_COMMIT` picks them,
/// a deterministic tenth.
pub fn seeds_pick(_test: &SeededTest, _environment: &dyn Environment) -> Vec<Seed> {
    not_supported("P0")
}

/// Runs `case` over the picked seeds and panics at the first failure with its message and the replay line
/// `NYA_SEED=<n> cargo test --test <target> <name>`.
pub fn seeded_run<Case>(_test: &SeededTest, _case: Case)
where
    Case: FnMut(Seed) -> Result<(), String>,
{
    not_supported("P0")
}

/// Whether a wall-time clause runs: only under `nightly`; otherwise it writes `ci: skip <name> wall time` to the
/// console and returns false.
pub fn wall_time_clause_runs(_name: &str, _platform: &Platform) -> bool {
    not_supported("P0")
}
