//! Every source of nondeterminism behind one trait, real and simulated, COMPILER_SPEC, Deterministic simulation with
//! seeds and faults. `RealFileSystem` is the one way any code touches files.

#![allow(clippy::disallowed_methods, clippy::disallowed_types, clippy::disallowed_macros)]

use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

// ------------------------------------------------------------------------------------------------------------ seeds

/// The one number a run replays from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Seed(pub u64);

impl Seed {
    /// The seed of one independent stream of this run, so that the file system's faults and the entropy draw from
    /// different sequences of one seed.
    pub fn stream(self, stream: u64) -> Seed {
        let mut state = self.0 ^ stream.wrapping_mul(SPLITMIX64_INCREMENT);
        Seed(splitmix64_next(&mut state))
    }
}

const SPLITMIX64_INCREMENT: u64 = 0x9e37_79b9_7f4a_7c15;

/// One step of splitmix64, the generator that seeds xoshiro256** from a single `u64`.
pub fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX64_INCREMENT);
    let mut mixed = *state;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

/// xoshiro256**, seeded through splitmix64.
#[derive(Clone, Debug)]
pub struct Random {
    state: [u64; 4],
}

impl Random {
    pub fn from_seed(seed: Seed) -> Self {
        let mut splitmix = seed.0;
        Self::from_state(std::array::from_fn(|_| splitmix64_next(&mut splitmix)))
    }

    /// The generator at a raw state, for the reference vectors; the state is not all zero.
    pub fn from_state(state: [u64; 4]) -> Self {
        assert!(state != [0; 4], "xoshiro256** has no all-zero state");
        Self { state }
    }

    pub fn next_u64(&mut self) -> u64 {
        let result = self.state[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let shifted = self.state[1] << 17;
        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];
        self.state[2] ^= shifted;
        self.state[3] = self.state[3].rotate_left(45);
        result
    }

    /// A draw in `0..bound`, without modulo bias; `bound` is at least 1.
    pub fn below(&mut self, bound: u64) -> u64 {
        assert!(bound >= 1, "a draw below 0 has no value");
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let draw = self.next_u64();
            if draw >= threshold {
                return draw % bound;
            }
        }
    }

    /// Whether an event of `per_mille` draws per thousand happens at this draw.
    pub fn happens(&mut self, per_mille: u16) -> bool {
        self.below(1000) < u64::from(per_mille)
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

/// The longest virtual delay a slow read adds, 500 ms.
pub const READ_SLOW_NS_MAX: u64 = 500_000_000;

/// The OS error a failing simulated read gives, `EIO`.
pub const READ_ERROR_CODE: i32 = 5;

fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// Restarts the draws of the fault points from `seed`, as `-compiler_seed` asks; a file system without fault
    /// points has nothing to reseed.
    fn fault_points_reseed(&self, _seed: Seed) {}
}

/// Copies every file under `from_directory` of `from` to the same relative path under `to_directory` of `to`, an
/// entry that does not read as a file listed as a directory.
pub fn directory_copy(
    from: &dyn FileSystem,
    from_directory: &Path,
    to: &dyn FileSystem,
    to_directory: &Path,
) -> io::Result<()> {
    for path in from.read_dir(from_directory)? {
        let Some(name) = path.file_name() else { continue };
        match from.read(&path) {
            Ok(bytes) => to.write(&to_directory.join(name), &bytes)?,
            Err(_) => directory_copy(from, &path, to, &to_directory.join(name))?,
        }
    }
    Ok(())
}

/// Monotonic time in nanoseconds since the clock's creation.
pub trait Clock: Send + Sync {
    fn now_ns(&self) -> u64;
}

pub trait Environment: Send + Sync {
    /// The process arguments without the program name; an argument that is not UTF-8 is an `InvalidData` error naming
    /// its position, never a silently changed path.
    fn arguments(&self) -> io::Result<Vec<String>>;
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
        Self {}
    }
}

impl FileSystem for RealFileSystem {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(path)? {
            entries.push(entry?.path());
        }
        entries.sort();
        Ok(entries)
    }

    fn exists(&self, path: &Path) -> bool {
        std::fs::exists(path).is_ok_and(|exists| exists)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
}

/// `Instant`, counted from the clock's creation.
pub struct RealClock {
    start: Instant,
}

impl RealClock {
    pub fn new() -> Self {
        Self { start: Instant::now() }
    }
}

impl Default for RealClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for RealClock {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// `std::env` and the host's thread count.
#[derive(Default)]
pub struct RealEnvironment {}

impl RealEnvironment {
    pub fn new() -> Self {
        Self {}
    }
}

impl Environment for RealEnvironment {
    fn arguments(&self) -> io::Result<Vec<String>> {
        std::env::args_os()
            .skip(1)
            .enumerate()
            .map(|(index, argument)| {
                argument.into_string().map_err(|argument| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("argument {} is not UTF-8: {}", index + 1, argument.to_string_lossy()),
                    )
                })
            })
            .collect()
    }

    fn variable(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn thread_count(&self) -> usize {
        std::thread::available_parallelism().map_or(1, usize::from)
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        std::env::current_dir()
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        std::env::current_exe()
    }

    fn temporary_directory(&self) -> PathBuf {
        std::env::temp_dir()
    }
}

/// The process's standard output and error; bytes written to a closed stream are dropped.
#[derive(Default)]
pub struct RealConsole {}

impl RealConsole {
    pub fn new() -> Self {
        Self {}
    }
}

impl Console for RealConsole {
    fn output_write(&self, bytes: &[u8]) {
        let mut output = std::io::stdout().lock();
        if output.write_all(bytes).is_ok() {
            let _flushed = output.flush();
        }
    }

    fn error_write(&self, bytes: &[u8]) {
        let _written = std::io::stderr().lock().write_all(bytes);
    }

    fn output_is_terminal(&self) -> bool {
        std::io::stdout().is_terminal()
    }
}

/// `getrandom` of the OS.
#[derive(Default)]
pub struct RealEntropy {}

impl RealEntropy {
    pub fn new() -> Self {
        Self {}
    }
}

impl Entropy for RealEntropy {
    /// Panics when the OS has no entropy to give, an internal error the crash funnel reports.
    fn fill(&self, bytes: &mut [u8]) {
        if let Err(error) = getrandom::fill(bytes) {
            panic!("the OS entropy source failed: {error}");
        }
    }
}

/// `std::process::Command`.
#[derive(Default)]
pub struct RealProcesses {}

impl RealProcesses {
    pub fn new() -> Self {
        Self {}
    }
}

impl Processes for RealProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let mut process = std::process::Command::new(&command.program);
        process.args(&command.arguments).envs(command.environment.iter().map(|(name, value)| (name, value)));
        if let Some(directory) = &command.directory {
            process.current_dir(directory);
        }
        let output = process.output()?;
        Ok(ProcessOutput { code: output.status.code(), stdout: output.stdout, stderr: output.stderr })
    }
}

// -------------------------------------------------------------------------------------------------------- simulated

/// Virtual nanoseconds, advanced by the scheduler and by slow reads.
#[derive(Default)]
pub struct SimulatedClock {
    now_ns: AtomicU64,
}

impl SimulatedClock {
    pub const fn new() -> Self {
        Self { now_ns: AtomicU64::new(0) }
    }

    pub fn advance(&self, nanoseconds: u64) {
        self.now_ns.fetch_add(nanoseconds, Ordering::AcqRel);
    }
}

impl Clock for SimulatedClock {
    fn now_ns(&self) -> u64 {
        self.now_ns.load(Ordering::Acquire)
    }
}

struct SimulatedFiles {
    files: BTreeMap<PathBuf, Vec<u8>>,
    random: Random,
}

/// An in-memory `BTreeMap` of files; a read inside a trace session, the compiler's run, is a fault point and draws
/// slow reads, `EIO`, short reads and missing files from the seed, while a read outside one, a test inspecting what
/// the run wrote, draws nothing. Directories are implicit: a path is a directory while a file lies below it.
pub struct SimulatedFileSystem {
    state: Mutex<SimulatedFiles>,
    faults: Faults,
    clock: Arc<SimulatedClock>,
}

impl SimulatedFileSystem {
    pub fn new(seed: Seed, faults: Faults) -> Self {
        Self {
            state: Mutex::new(SimulatedFiles { files: BTreeMap::new(), random: Random::from_seed(seed) }),
            faults,
            clock: Arc::new(SimulatedClock::new()),
        }
    }

    /// The virtual clock slow reads advance, which `Platform::simulated` shares as the platform's clock.
    pub fn clock(&self) -> Arc<SimulatedClock> {
        self.clock.clone()
    }
}

/// The files sorted after `path`, those below it first.
fn files_after<'files>(
    files: &'files BTreeMap<PathBuf, Vec<u8>>,
    path: &Path,
) -> impl Iterator<Item = &'files PathBuf> {
    files.range::<Path, _>((Bound::Excluded(path), Bound::Unbounded)).map(|(file, _)| file)
}

fn directory_holds_files(files: &BTreeMap<PathBuf, Vec<u8>>, path: &Path) -> bool {
    files_after(files, path).next().is_some_and(|file| file.starts_with(path))
}

/// A read that stopped after `read` of the file's `length` bytes.
fn error_short_read(path: &Path, read: u64, length: usize) -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, format!("{}: short read, {read} of {length} bytes", path.display()))
}

fn error_not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("{}: no such file or directory", path.display()))
}

impl FileSystem for SimulatedFileSystem {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        let faults = if crate::trace::session_is_active() { self.faults } else { Faults::NONE };
        if state.random.happens(faults.file_missing_per_mille) {
            return Err(error_not_found(path));
        }
        if state.random.happens(faults.read_error_per_mille) {
            return Err(io::Error::from_raw_os_error(READ_ERROR_CODE));
        }
        if state.random.happens(faults.read_slow_per_mille) {
            self.clock.advance(state.random.below(READ_SLOW_NS_MAX + 1));
        }
        let short = state.random.happens(faults.read_short_per_mille);
        let Some(bytes) = state.files.get(path) else { return Err(error_not_found(path)) };
        if short && !bytes.is_empty() {
            return Err(error_short_read(path, state.random.below(bytes.len() as u64), bytes.len()));
        }
        Ok(bytes.clone())
    }

    fn fault_points_reseed(&self, seed: Seed) {
        lock(&self.state).random = Random::from_seed(seed);
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut state = lock(&self.state);
        if directory_holds_files(&state.files, path) {
            return Err(io::Error::new(io::ErrorKind::IsADirectory, format!("{}: is a directory", path.display())));
        }
        if let Some(ancestor) = path.ancestors().skip(1).find(|ancestor| state.files.contains_key(*ancestor)) {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{}: {} is a file", path.display(), ancestor.display()),
            ));
        }
        state.files.insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let state = lock(&self.state);
        if state.files.contains_key(path) {
            return Err(io::Error::new(io::ErrorKind::NotADirectory, format!("{}: not a directory", path.display())));
        }
        let mut entries: Vec<PathBuf> = Vec::new();
        for file in files_after(&state.files, path) {
            let Ok(relative) = file.strip_prefix(path) else { break };
            if let Some(first) = relative.components().next() {
                let entry = path.join(first);
                if entries.last() != Some(&entry) {
                    entries.push(entry);
                }
            }
        }
        if entries.is_empty() {
            return Err(error_not_found(path));
        }
        Ok(entries)
    }

    fn exists(&self, path: &Path) -> bool {
        let state = lock(&self.state);
        state.files.contains_key(path) || directory_holds_files(&state.files, path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        lock(&self.state).files.remove(path).map(|_| ()).ok_or_else(|| error_not_found(path))
    }
}

/// How a read of a path that [`FailingReads`] names fails.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReadFailure {
    /// `EIO`, [`READ_ERROR_CODE`].
    Error,
    /// A short read: half the file's bytes, then `UnexpectedEof`.
    Short,
}

const _: () = assert!(size_of::<ReadFailure>() == 1);

/// A file system whose reads of the named paths always fail, every other call passing to `inner`: the failing reads
/// of COMPILER_SPEC's fault table at chosen paths, for a test that needs one path to fail and every other to read.
pub struct FailingReads {
    pub inner: Arc<dyn FileSystem>,
    pub failing: Vec<(PathBuf, ReadFailure)>,
}

impl FileSystem for FailingReads {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.failing.iter().find(|(failing, _)| failing == path) {
            Some((_, ReadFailure::Error)) => Err(io::Error::from_raw_os_error(READ_ERROR_CODE)),
            Some((_, ReadFailure::Short)) => {
                let length = self.inner.read(path)?.len();
                Err(error_short_read(path, length as u64 / 2, length))
            }
            None => self.inner.read(path),
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write(path, bytes)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        self.inner.read_dir(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn fault_points_reseed(&self, seed: Seed) {
        self.inner.fault_points_reseed(seed);
    }
}

#[derive(Default)]
struct ConsoleBuffers {
    output: Vec<u8>,
    error: Vec<u8>,
}

/// Captured standard output and error, compared by the test.
#[derive(Default)]
pub struct SimulatedConsole {
    buffers: Mutex<ConsoleBuffers>,
}

impl SimulatedConsole {
    pub fn new() -> Self {
        Self::default()
    }

    /// A console whose standard input holds `input`, which a command reading its input, `nya lsp`'s session or `nya
    /// fmt -`, reads to its end.
    pub fn with_input(_input: Vec<u8>) -> Self {
        crate::not_supported("P2")
    }

    pub fn output(&self) -> Vec<u8> {
        lock(&self.buffers).output.clone()
    }

    pub fn error(&self) -> Vec<u8> {
        lock(&self.buffers).error.clone()
    }
}

impl Console for SimulatedConsole {
    fn output_write(&self, bytes: &[u8]) {
        lock(&self.buffers).output.extend_from_slice(bytes);
    }

    fn error_write(&self, bytes: &[u8]) {
        lock(&self.buffers).error.extend_from_slice(bytes);
    }

    fn output_is_terminal(&self) -> bool {
        false
    }
}

/// The simulated working directory, under which the scenarios place their project.
pub const SIMULATED_CURRENT_DIRECTORY: &str = "/project";
/// The simulated `nya` executable's path.
pub const SIMULATED_EXECUTABLE_PATH: &str = "/nya/bin/nya";
/// The simulated temporary directory.
pub const SIMULATED_TEMPORARY_DIRECTORY: &str = "/tmp";

/// A fixed map of variables and arguments and a fixed thread count, from the scenario.
pub struct SimulatedEnvironment {
    arguments: Vec<String>,
    variables: BTreeMap<String, String>,
    thread_count: usize,
}

impl SimulatedEnvironment {
    pub fn new(arguments: Vec<String>, variables: Vec<(String, String)>, thread_count: usize) -> Self {
        Self { arguments, variables: variables.into_iter().collect(), thread_count }
    }
}

impl Environment for SimulatedEnvironment {
    fn arguments(&self) -> io::Result<Vec<String>> {
        Ok(self.arguments.clone())
    }

    fn variable(&self, name: &str) -> Option<String> {
        self.variables.get(name).cloned()
    }

    fn thread_count(&self) -> usize {
        self.thread_count
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        Ok(PathBuf::from(SIMULATED_CURRENT_DIRECTORY))
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        Ok(PathBuf::from(SIMULATED_EXECUTABLE_PATH))
    }

    fn temporary_directory(&self) -> PathBuf {
        PathBuf::from(SIMULATED_TEMPORARY_DIRECTORY)
    }
}

/// Bytes drawn from the seed.
pub struct SimulatedEntropy {
    random: Mutex<Random>,
}

impl SimulatedEntropy {
    pub fn new(seed: Seed) -> Self {
        Self { random: Mutex::new(Random::from_seed(seed)) }
    }
}

impl Entropy for SimulatedEntropy {
    fn fill(&self, bytes: &mut [u8]) {
        let mut random = lock(&self.random);
        for chunk in bytes.chunks_mut(8) {
            let draw = random.next_u64().to_le_bytes();
            chunk.copy_from_slice(&draw[..chunk.len()]);
        }
    }
}

/// Processes that refuse to spawn: the simulated platform runs no program.
#[derive(Default)]
pub struct SimulatedProcesses {}

impl SimulatedProcesses {
    pub fn new() -> Self {
        Self {}
    }
}

impl Processes for SimulatedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{}: the simulated platform spawns no process", command.program.display()),
        ))
    }
}

// --------------------------------------------------------------------------------------------------------- platform

const STREAM_FILES: u64 = 1;
const STREAM_ENTROPY: u64 = 2;

/// One `Arc` per trait and the seed; a job and the database each hold a clone. The executor is no field: `cli::run`
/// builds it after parsing its flags.
#[derive(Clone)]
pub struct Platform {
    pub seed: Seed,
    /// Whether the implementations are the seeded ones, so `cli::run` schedules on the `SimulatedExecutor`.
    pub simulated: bool,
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
        let entropy = RealEntropy::new();
        let mut seed = [0; 8];
        entropy.fill(&mut seed);
        Self {
            seed: Seed(u64::from_le_bytes(seed)),
            simulated: false,
            files: Arc::new(RealFileSystem::new()),
            clock: Arc::new(RealClock::new()),
            environment: Arc::new(RealEnvironment::new()),
            console: Arc::new(RealConsole::new()),
            entropy: Arc::new(entropy),
            processes: Arc::new(RealProcesses::new()),
        }
    }

    /// Reseeds every fault point from `seed`, so `-compiler_seed n` draws the faults of `Platform::simulated(Seed(n))`
    /// over this platform's files, COMPILER_SPEC, Deterministic simulation with seeds and faults.
    pub fn fault_points_reseed(&self, seed: Seed) {
        self.files.fault_points_reseed(seed.stream(STREAM_FILES));
    }

    /// The seeded implementations: files in memory with `faults`, virtual time, a fixed environment of one thread and
    /// no variables, a captured console, entropy drawn from the seed, processes that refuse to spawn.
    pub fn simulated(seed: Seed, faults: Faults) -> Self {
        let files = SimulatedFileSystem::new(seed.stream(STREAM_FILES), faults);
        let clock = files.clock();
        Self {
            seed,
            simulated: true,
            files: Arc::new(files),
            clock,
            environment: Arc::new(SimulatedEnvironment::new(Vec::new(), Vec::new(), 1)),
            console: Arc::new(SimulatedConsole::new()),
            entropy: Arc::new(SimulatedEntropy::new(seed.stream(STREAM_ENTROPY))),
            processes: Arc::new(SimulatedProcesses::new()),
        }
    }
}

// ----------------------------------------------------------------------------------------------------- seeded tests

/// The seed and input budget a test runs, PROJECT_SPEC, Development. Both modes of `./ci`, `NYA_CI=fast` and
/// `NYA_CI=full`, and a run without `NYA_CI` run the fixed budget, `Full`. `Sample` and `Nightly` name the modes the
/// designer removed on 2026-12-22; no value of `NYA_CI` selects them, and they stay while the frozen gate test
/// `r378_mutator_million_inputs_never_panic` names them, TODO.md, Questions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CiMode {
    Full,
    Sample,
    Nightly,
}

/// A seeded test: its target and name print in the replay line, `seeds_full` is the budget it runs.
/// `seeds_nightly`, the budget of the removed nightly mode, is run by no mode and stays while frozen gate tests set
/// it, TODO.md, Questions.
pub struct SeededTest {
    pub target: &'static str,
    pub name: &'static str,
    pub seeds_full: u64,
    pub seeds_nightly: u64,
}

impl SeededTest {
    /// A seeded test of `seeds_full` seeds; a test written after the nightly mode's removal names no nightly budget,
    /// and the field it leaves, run by no mode, takes the full one.
    pub const fn new(target: &'static str, name: &'static str, seeds_full: u64) -> Self {
        Self { target, name, seeds_full, seeds_nightly: seeds_full }
    }
}

fn ci_misconfigured(value: &str) -> ! {
    panic!("NYA_CI is `{value}`, and it is one of fast and full")
}

/// Panics on a value of `NYA_CI` other than `fast` or `full`, a misconfigured run.
pub fn ci_mode(environment: &dyn Environment) -> CiMode {
    match environment.variable("NYA_CI").as_deref() {
        None | Some("fast" | "full") => CiMode::Full,
        Some(other) => ci_misconfigured(other),
    }
}

/// Whether the run is `./ci full`, `NYA_CI=full`; unset reads `fast`. Panics on any other value, a misconfigured run.
pub fn ci_full(environment: &dyn Environment) -> bool {
    match environment.variable("NYA_CI").as_deref() {
        None | Some("fast") => false,
        Some("full") => true,
        Some(other) => ci_misconfigured(other),
    }
}

/// How many times its fixed budget a seeded or fuzz test runs in a phase gate's `./ci full`, the long run of
/// PROJECT_SPEC, Development.
pub const GATE_BUDGET_FACTOR: u64 = 10;

/// Whether the run is a phase gate's `./ci full`: `NYA_CI=full` with `NYA_GATE=1`, which `./ci full` exports when
/// `TODO.md`'s header names the current phase as its `gate:`. Panics on a misconfigured `NYA_CI`, as `ci_full` does.
pub fn ci_gate(environment: &dyn Environment) -> bool {
    ci_full(environment) && environment.variable("NYA_GATE").as_deref() == Some("1")
}

/// A test's seed or input budget: `full`, its fixed budget in either mode, and `GATE_BUDGET_FACTOR` times it at a
/// phase gate.
pub fn ci_budget(full: u64, environment: &dyn Environment) -> u64 {
    if ci_gate(environment) { full.saturating_mul(GATE_BUDGET_FACTOR) } else { full }
}

/// The seeds a test runs: `NYA_SEED` alone when set, else `0..seeds_full` in either mode and the gate's budget,
/// `ci_budget`, at a phase gate. Panics on an `NYA_SEED` that is no decimal or `0x` hexadecimal `u64`.
pub fn seeds_pick(test: &SeededTest, environment: &dyn Environment) -> Vec<Seed> {
    if let Some(text) = environment.variable("NYA_SEED") {
        let text = text.trim();
        let parsed = match text.strip_prefix("0x") {
            Some(hexadecimal) => u64::from_str_radix(hexadecimal, 16),
            None => text.parse(),
        };
        return match parsed {
            Ok(seed) => vec![Seed(seed)],
            Err(error) => panic!("NYA_SEED is `{text}`, no u64: {error}"),
        };
    }
    (0..ci_budget(test.seeds_full, environment)).map(Seed).collect()
}

/// A panic payload's message, when it has one.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> Option<&str> {
    payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str))
}

/// Runs `case` over the picked seeds and panics at the first failure with its message and the replay line
/// `NYA_SEED=<n> cargo test --test <target> <name>`. A case's own panic carries the same line; a panic without a
/// message, `harness::not_supported`'s among them, passes through unchanged.
pub fn seeded_run<Case>(test: &SeededTest, mut case: Case)
where
    Case: FnMut(Seed) -> Result<(), String>,
{
    let environment = RealEnvironment::new();
    for seed in seeds_pick(test, &environment) {
        let replay = format!("NYA_SEED={} cargo test --test {} {}", seed.0, test.target, test.name);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case(seed))) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => panic!("seed {} failed: {message}\n{replay}", seed.0),
            Err(payload) => match panic_message(payload.as_ref()) {
                Some(message) => panic!("seed {} panicked: {message}\n{replay}", seed.0),
                None => std::panic::resume_unwind(payload),
            },
        }
    }
}

/// Whether a wall-time clause runs: only in `./ci full` on the reference machine, `NYA_CI=full` with
/// `NYA_REFERENCE=1`, which `./ci full` exports once the host's CPU is `[reference_machine]`'s; otherwise it writes
/// `ci: skip <name> wall time` to the console and returns false.
pub fn wall_time_clause_runs(name: &str, platform: &Platform) -> bool {
    let environment = platform.environment.as_ref();
    if ci_full(environment) && environment.variable("NYA_REFERENCE").as_deref() == Some("1") {
        return true;
    }
    platform.console.output_write(format!("ci: skip {name} wall time\n").as_bytes());
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failing_reads_fail_only_the_named_paths() {
        let inner: Arc<dyn FileSystem> = Arc::new(SimulatedFileSystem::new(Seed(0), Faults::NONE));
        for path in ["/a.nl", "/b.nl", "/c.nl"] {
            inner.write(Path::new(path), b"scope x;\n").expect("the simulated file system writes");
        }
        let failing = vec![(PathBuf::from("/a.nl"), ReadFailure::Error), (PathBuf::from("/b.nl"), ReadFailure::Short)];
        let files = FailingReads { inner, failing };
        let error = files.read(Path::new("/a.nl")).expect_err("the named path fails");
        assert_eq!(error.raw_os_error(), Some(READ_ERROR_CODE));
        let short = files.read(Path::new("/b.nl")).expect_err("the named path reads short");
        assert_eq!(short.kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(short.to_string(), "/b.nl: short read, 4 of 9 bytes");
        assert_eq!(files.read(Path::new("/c.nl")).expect("another path reads"), b"scope x;\n");
        assert!(files.exists(Path::new("/a.nl")), "a failing path still exists");
    }

    #[test]
    fn splitmix64_matches_reference_vectors() {
        let mut state = 1_234_567;
        let outputs: Vec<u64> = (0..5).map(|_| splitmix64_next(&mut state)).collect();
        assert_eq!(
            outputs,
            [
                6_457_827_717_110_365_317,
                3_203_168_211_198_807_973,
                9_817_491_932_198_370_423,
                4_593_380_528_125_082_431,
                16_408_922_859_458_223_821
            ]
        );
    }

    #[test]
    fn xoshiro256_star_star_matches_reference_vectors() {
        let mut random = Random::from_state([1, 2, 3, 4]);
        let outputs: Vec<u64> = (0..6).map(|_| random.next_u64()).collect();
        assert_eq!(
            outputs,
            [11_520, 0, 1_509_978_240, 1_215_971_899_390_074_240, 1_216_172_134_540_287_360, 607_988_272_756_665_600]
        );
    }

    #[test]
    fn below_stays_below_its_bound() {
        let mut random = Random::from_seed(Seed(7));
        for bound in [1, 2, 3, 10, 1000, u64::MAX] {
            for _ in 0..100 {
                assert!(random.below(bound) < bound);
            }
        }
    }
}
