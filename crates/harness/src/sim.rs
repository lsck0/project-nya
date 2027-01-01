//! Every source of nondeterminism behind one trait, real and simulated, COMPILER_SPEC, Deterministic simulation with
//! seeds and faults. `RealFileSystem` is the one way any code touches files.
//!
//! In the order of this file:
//!
//! 1. `Seed`, the number a run replays from, `Random`, the draws made from it, `Faults`, the one table of what may go
//!    wrong and how often, and `FaultPoints`, which draws from it and keeps what fired.
//! 2. The traits: `FileSystem`, `Clock`, `Environment`, `Console`, `Entropy`, `Processes`, `GitRemote`, `LocalSocket`
//!    and `AgentLink`, with the functions written on `FileSystem` alone, `files_replace` among them.
//! 3. The `Real` implementations, over the operating system.
//! 4. The `Simulated` implementations, in memory, their faults drawn from the seed.
//! 5. `Platform`, one implementation of each trait: `Platform::real` or `Platform::simulated`.
//! 6. `seeded_run`, which runs a test over the seeds `seeds_pick` gives it and tells everything about those that fail.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::disallowed_macros,
    reason = "the real implementations are the one place that calls the operating system"
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::io::{self, IsTerminal, PipeWriter, Read, Write};
use std::ops::Bound;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::crash::{PanicRecord, panic_resume};
use crate::invariant::{BUILD_ITEM_SHARE, Invariants};
use crate::jobs::{Executor, ThreadExecutor, lock, map};
use crate::log::Level;
use crate::memory::{Budget, Memory, Unlimited};
use crate::meter::{Exemption, Owner, exempt_enter, owner_enter};
use crate::trace::{SessionsWatched, sessions_watch, traces_chrome_json};

// ------------------------------------------------------------------------------------------------------------ seeds

/// The one number a run replays from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Seed(pub u64);

impl Seed {
    /// The seed of one independent stream of this run, so that the file system's faults and the entropy draw from
    /// different sequences of one seed.
    pub fn stream(self, stream: u64) -> Seed {
        Seed(bits_mix((self.0 ^ stream.wrapping_mul(COUNTER_SPREAD)).wrapping_add(COUNTER_SPREAD)))
    }
}

/// 2^64 over the golden ratio, odd: a counter times it sets every bit apart, the increment of splitmix64.
const COUNTER_SPREAD: u64 = 0x9e37_79b9_7f4a_7c15;

/// The output function of splitmix64, a bijection that turns neighbouring numbers into unrelated ones.
const fn bits_mix(bits: u64) -> u64 {
    let bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    bits ^ (bits >> 31)
}

const fn step_key(seed: Seed, step: u64) -> u64 {
    seed.0 ^ bits_mix(step.wrapping_mul(COUNTER_SPREAD))
}

const fn key_draw_hash(key: u64, draw: u64) -> u64 {
    bits_mix(key.wrapping_add(draw.wrapping_add(1).wrapping_mul(COUNTER_SPREAD)))
}

/// Draw `draw` of step `step` under `seed`: every random number of a run is one of these, so a draw added at the end of
/// a step leaves the draws of every other step as they were. The draws of step 0 are the outputs of splitmix64 from the
/// state `seed`, whose reference vectors hold it.
pub const fn draw_hash(seed: Seed, step: u64, draw: u64) -> u64 {
    key_draw_hash(step_key(seed, step), draw)
}

/// Where a run stands in the draws of its seed: `draw_hash` of the seed, the step and the count of draws in it. Nothing
/// a draw returned is carried into the next one. `key` is `step_key` of the seed and the step.
#[derive(Clone, Debug)]
pub struct Random {
    seed: Seed,
    step: u64,
    key: u64,
    draws: u64,
}

impl Random {
    /// The first draw of step 0.
    pub const fn from_seed(seed: Seed) -> Self {
        Self { seed, step: 0, key: step_key(seed, 0), draws: 0 }
    }

    /// Goes to the first draw of the next step: a read, a scheduled job, a mutated input.
    pub fn step_next(&mut self) {
        self.step += 1;
        self.key = step_key(self.seed, self.step);
        self.draws = 0;
    }

    pub fn next_u64(&mut self) -> u64 {
        let draw = key_draw_hash(self.key, self.draws);
        self.draws += 1;
        draw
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

/// What may go wrong on the simulated platform.
///
/// A `WriteError` refuses a write before it changed the file. A `WriteTorn` replaces the file with the first part of
/// the bytes and fails; a `DiskFull` does too, and every write after it is refused until a file is removed. A
/// `RenameError` is reported by a rename that took effect half of the time. A `SyncLost` reports success and synced
/// nothing. At a `ProcessEnd`, a signal or a crash, what the process did stays, and a write it was at is torn; a
/// `PowerLoss` also loses what was not synced, each file and each name by itself. A `MemoryCeiling` is drawn once for a
/// run, and each take of memory above it is refused.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum FaultKind {
    ReadSlow,
    ReadError,
    ReadShort,
    FileMissing,
    ListError,
    OutputError,
    WriteError,
    WriteTorn,
    DiskFull,
    RenameError,
    SyncError,
    SyncLost,
    ClockJump,
    SpawnError,
    ProcessEnd,
    PowerLoss,
    MemoryCeiling,
}

const _: () = assert!(size_of::<FaultKind>() == 1);

const FAULT_KIND_COUNT: usize = FaultKind::MemoryCeiling as usize + 1;

impl FaultKind {
    /// The OS error it gives: `ENOSPC`, `EAGAIN` for the user's processes at their limit, or `EIO`.
    pub const fn error_code(self) -> i32 {
        if matches!(self, Self::DiskFull | Self::OutputError) {
            return DISK_FULL_CODE;
        }
        if matches!(self, Self::SpawnError) { SPAWN_ERROR_CODE } else { READ_ERROR_CODE }
    }
}

/// Each kind's rate at its probe point, in draws per thousand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Faults {
    per_mille: [u16; FAULT_KIND_COUNT],
}

impl Faults {
    pub const NONE: Self = Self { per_mille: [0; FAULT_KIND_COUNT] };

    /// The rates the simulation suites run under: everything a run lives through, so neither end of the process.
    pub const STANDARD: Self = Self::NONE
        .with(FaultKind::ReadSlow, 100)
        .with(FaultKind::ReadError, 20)
        .with(FaultKind::ReadShort, 20)
        .with(FaultKind::FileMissing, 10)
        .with(FaultKind::ListError, 20)
        .with(FaultKind::OutputError, 10)
        .with(FaultKind::WriteError, 20)
        .with(FaultKind::WriteTorn, 20)
        .with(FaultKind::DiskFull, 5)
        .with(FaultKind::RenameError, 20)
        .with(FaultKind::SyncError, 10)
        .with(FaultKind::SyncLost, 20)
        .with(FaultKind::ClockJump, 5)
        .with(FaultKind::SpawnError, 20)
        .with(FaultKind::MemoryCeiling, 10);

    /// These rates with `kind` at `per_mille`.
    pub const fn with(mut self, kind: FaultKind, per_mille: u16) -> Self {
        self.per_mille[kind as usize] = per_mille;
        self
    }

    /// Draws each of `kinds`, at a rate of 0 too, so the rates leave the later draws of the step as they are.
    fn draw(&self, random: &mut Random, kinds: &[FaultKind]) -> FaultsDrawn {
        let mut drawn = FaultsDrawn { is_drawn: [false; FAULT_KIND_COUNT] };
        for &kind in kinds {
            drawn.is_drawn[kind as usize] = random.happens(self.per_mille[kind as usize]);
        }
        drawn
    }
}

/// The kinds of one step's draws that happen.
struct FaultsDrawn {
    is_drawn: [bool; FAULT_KIND_COUNT],
}

impl FaultsDrawn {
    const fn holds(&self, kind: FaultKind) -> bool {
        self.is_drawn[kind as usize]
    }
}

/// One fault that fired, at a path, a rename's target or a program; the console and the memory have no name.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FaultFired {
    pub kind: FaultKind,
    pub at: PathBuf,
}

const _: () = assert!(size_of::<FaultFired>() == 32);

/// How the simulated process ends at a chosen change of the files, counted from 0 since the last restart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScheduledEnd {
    pub change: u64,
    pub power_loss: bool,
}

/// The probe points of one simulated platform: every fault is drawn here from the seed, by the rates of one table, and
/// kept in the order it fired, in the trace's log too. A point outside a trace session, a test arranging or inspecting,
/// draws nothing and never fails, but at a path that `paths_fail` names.
///
/// Once the process has ended every operation of the run still unwinding fails and changes nothing, until `restart`.
///
/// `memory_ceiling`, in units or `MEMORY_CEILING_NONE`, is drawn again with each seed and each table of rates. It
/// stands outside the lock, since the memory asks for it under its own.
pub struct FaultPoints {
    clock: Arc<SimulatedClock>,
    memory_ceiling: AtomicU32,
    memory_ceilings_drawn: AtomicU32,
    state: Mutex<FaultState>,
}

struct FaultState {
    rates: Faults,
    /// Where each `STREAM_*` of the seed stands, so a draw of one kind of step leaves those of every other.
    streams: [Random; STREAM_COUNT],
    changes_made: u64,
    scheduled_end: Option<ScheduledEnd>,
    is_ended: bool,
    is_disk_full: bool,
    paths_failing: Vec<PathBuf>,
    fired: Vec<FaultFired>,
}

/// One change of the files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Write { length: usize },
    Rename,
    Sync,
    Remove,
}

impl Change {
    /// The kinds that may meet it, the first drawn one fires.
    const fn fault_kinds(self) -> &'static [FaultKind] {
        match self {
            Self::Write { .. } => &[FaultKind::WriteError, FaultKind::WriteTorn, FaultKind::DiskFull],
            Self::Rename => &[FaultKind::RenameError],
            Self::Sync => &[FaultKind::SyncError, FaultKind::SyncLost],
            Self::Remove => &[],
        }
    }
}

/// What becomes of a change: `length` is `Some` when it takes effect, the bytes of a write that arrive or 0, `error` is
/// what its caller is told, and `power_loss` holds the draws of what a power loss right after it leaves.
struct ChangeFate {
    length: Option<usize>,
    error: Option<io::Error>,
    power_loss: Option<Random>,
}

/// The longest a clock jump is, an hour: a suspended machine, a thread starved of its core.
const CLOCK_JUMP_NS_MAX: u64 = 3_600_000_000_000;

impl FaultPoints {
    pub fn new(seed: Seed, rates: Faults) -> Self {
        let mut state = FaultState::new(seed, rates);
        let memory_ceiling = AtomicU32::new(state.memory_ceiling_draw());
        Self {
            clock: Arc::new(SimulatedClock::new()),
            memory_ceiling,
            memory_ceilings_drawn: AtomicU32::new(0),
            state: Mutex::new(state),
        }
    }

    /// Draws every fault from `seed` from now on, as `-compiler_seed` asks.
    pub fn reseed(&self, seed: Seed) {
        let mut state = lock(&self.state);
        state.streams = FaultState::new(seed, state.rates).streams;
        self.memory_ceiling_set(state.memory_ceiling_draw());
    }

    /// Draws at `rates` from now on: opens a window of faults, or with `Faults::NONE` closes it.
    pub fn rates_set(&self, rates: Faults) {
        let mut state = lock(&self.state);
        state.rates = rates;
        self.memory_ceiling_set(state.memory_ceiling_draw());
    }

    /// Fails each read of a file and each listing of a directory at one of `paths` from now on, in a session or not and
    /// whatever the rates, with `EIO`; those named before read again.
    pub fn paths_fail(&self, paths: Vec<PathBuf>) {
        lock(&self.state).paths_failing = paths;
    }

    fn path_check(&self, path: &Path) -> io::Result<()> {
        let mut state = lock(&self.state);
        let is_failing = state.paths_failing.iter().any(|failing| failing == path);
        if is_failing { Err(state.fault_add(FaultKind::ReadError, path)) } else { Ok(()) }
    }

    fn memory_ceiling_set(&self, ceiling: u32) {
        self.memory_ceiling.store(ceiling, Ordering::Relaxed);
        self.memory_ceilings_drawn.fetch_add(1, Ordering::Relaxed);
    }

    /// Every fault that fired, in order.
    pub fn fired(&self) -> Vec<FaultFired> {
        lock(&self.state).fired.clone()
    }

    pub fn end_schedule(&self, end: ScheduledEnd) {
        lock(&self.state).scheduled_end = Some(end);
    }

    fn may_lose_power(&self) -> bool {
        let state = lock(&self.state);
        state.rates.per_mille[FaultKind::PowerLoss as usize] > 0
            || state.scheduled_end.is_some_and(|end| end.power_loss)
    }

    pub fn is_ended(&self) -> bool {
        lock(&self.state).is_ended
    }

    /// Starts the process again over what the last one left, on a disk with room.
    pub fn restart(&self) {
        let mut state = lock(&self.state);
        state.is_ended = false;
        state.is_disk_full = false;
        state.scheduled_end = None;
        state.changes_made = 0;
    }

    fn change_draw(&self, change: Change, path: &Path) -> ChangeFate {
        let whole = if let Change::Write { length } = change { length } else { 0 };
        let fate = |length, error| ChangeFate { length, error, power_loss: None };
        if !crate::trace::session_is_active() {
            return fate(Some(whole), None);
        }
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        if state.is_ended {
            return fate(None, Some(error_ended()));
        }
        let index = state.changes_made;
        state.changes_made += 1;
        let random = &mut state.streams[STREAM_CHANGES];
        random.step_next();
        let drawn = state.rates.draw(random, CHANGE_FAULT_KINDS);
        let jump_ns = random.below(CLOCK_JUMP_NS_MAX);
        let part = random.below(whole as u64 + 1) as usize;
        let takes_effect = random.happens(500);
        let after = random.clone();
        if drawn.holds(FaultKind::ClockJump) {
            self.clock.advance(jump_ns);
            state.fault_add(FaultKind::ClockJump, path);
        }
        let is_write = matches!(change, Change::Write { .. });
        let scheduled = state.scheduled_end.filter(|end| end.change == index);
        let loses_power = drawn.holds(FaultKind::PowerLoss) || scheduled.is_some_and(|end| end.power_loss);
        if loses_power || scheduled.is_some() || drawn.holds(FaultKind::ProcessEnd) {
            state.is_ended = true;
            state.fault_add(if loses_power { FaultKind::PowerLoss } else { FaultKind::ProcessEnd }, path);
            // A write is torn, any other change done or not.
            let length = (takes_effect || is_write).then_some(part);
            return ChangeFate { length, error: Some(error_ended()), power_loss: loses_power.then_some(after) };
        }
        state.is_disk_full &= change != Change::Remove;
        if is_write && state.is_disk_full {
            return fate(None, Some(io::Error::from_raw_os_error(DISK_FULL_CODE)));
        }
        let Some(&kind) = change.fault_kinds().iter().find(|&&kind| drawn.holds(kind)) else {
            return fate(Some(whole), None);
        };
        state.is_disk_full |= kind == FaultKind::DiskFull;
        let error = state.fault_add(kind, path);
        let is_part = matches!(kind, FaultKind::WriteTorn | FaultKind::DiskFull);
        let is_done = is_part || (kind == FaultKind::RenameError && takes_effect);
        fate(is_done.then_some(part), (kind != FaultKind::SyncLost).then_some(error))
    }

    /// The error of a read of `path`, which holds `length` bytes, or none after the delay drawn; one of no file draws the
    /// same and is its caller's to refuse.
    fn read_draw(&self, path: &Path, length: Option<usize>) -> io::Result<()> {
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        if state.is_ended {
            return Err(error_ended());
        }
        let random = &mut state.streams[STREAM_READS];
        random.step_next();
        let drawn = state.rates.draw(random, READ_FAULT_KINDS);
        let slow_ns = random.below(READ_SLOW_NS_MAX + 1);
        let jump_ns = random.below(CLOCK_JUMP_NS_MAX);
        let part = random.below(length.unwrap_or(0).max(1) as u64);
        if drawn.holds(FaultKind::FileMissing) {
            state.fault_add(FaultKind::FileMissing, path);
            return Err(error_not_found(path));
        }
        if drawn.holds(FaultKind::ReadError) {
            return Err(state.fault_add(FaultKind::ReadError, path));
        }
        let Some(length) = length else { return Ok(()) };
        for (kind, passed_ns) in [(FaultKind::ReadSlow, slow_ns), (FaultKind::ClockJump, jump_ns)] {
            if drawn.holds(kind) {
                self.clock.advance(passed_ns);
                state.fault_add(kind, path);
            }
        }
        if drawn.holds(FaultKind::ReadShort) && length > 0 {
            state.fault_add(FaultKind::ReadShort, path);
            return Err(error_short_read(path, part, length));
        }
        Ok(())
    }

    /// Draws `kind` from its `stream`: the one fault of a write to standard output, of a listing of the directory `at` or
    /// of the start of the program `at`.
    fn call_draw(&self, stream: usize, kind: FaultKind, at: &Path) -> io::Result<()> {
        let mut state = lock(&self.state);
        if state.is_ended {
            return Err(error_ended());
        }
        let rates = state.rates;
        let random = &mut state.streams[stream];
        random.step_next();
        if rates.draw(random, &[kind]).holds(kind) { Err(state.fault_add(kind, at)) } else { Ok(()) }
    }
}

/// The kinds a change of the files draws, in the order it draws them; a new one goes to the end.
const CHANGE_FAULT_KINDS: &[FaultKind] = &[
    FaultKind::ProcessEnd,
    FaultKind::PowerLoss,
    FaultKind::WriteError,
    FaultKind::WriteTorn,
    FaultKind::DiskFull,
    FaultKind::RenameError,
    FaultKind::SyncError,
    FaultKind::SyncLost,
    FaultKind::ClockJump,
];
/// The kinds a read draws, in the order it draws them.
const READ_FAULT_KINDS: &[FaultKind] =
    &[FaultKind::FileMissing, FaultKind::ReadError, FaultKind::ReadSlow, FaultKind::ReadShort, FaultKind::ClockJump];

impl FaultState {
    fn new(seed: Seed, rates: Faults) -> Self {
        Self {
            rates,
            streams: std::array::from_fn(|stream| Random::from_seed(seed.stream(stream as u64))),
            changes_made: 0,
            scheduled_end: None,
            is_ended: false,
            is_disk_full: false,
            paths_failing: Vec::new(),
            fired: Vec::new(),
        }
    }

    fn memory_ceiling_draw(&mut self) -> u32 {
        let random = &mut self.streams[STREAM_MEMORY];
        random.step_next();
        let drawn = self.rates.draw(random, &[FaultKind::MemoryCeiling]);
        let ceiling = u32::try_from(random.below(MEMORY_CEILING_UNITS_MAX)).expect("a ceiling counts units");
        if drawn.holds(FaultKind::MemoryCeiling) { ceiling } else { MEMORY_CEILING_NONE }
    }

    /// Keeps and logs a fault that fires, and gives its OS error.
    fn fault_add(&mut self, kind: FaultKind, at: &Path) -> io::Error {
        crate::log!(Level::Info, "fault.fired", text = &format!("{kind:?} {}", at.display()));
        self.fired.push(FaultFired { kind, at: at.to_path_buf() });
        io::Error::from_raw_os_error(kind.error_code())
    }
}

/// What a run still unwinding is told of anything it asks for after its process ended.
fn error_ended() -> io::Error {
    io::Error::other("the simulated process has ended")
}

/// The longest virtual delay a slow read adds, 500 ms.
pub const READ_SLOW_NS_MAX: u64 = 500_000_000;

/// The most bytes a simulated file or directory name holds, `NAME_MAX` of Linux and its file systems.
pub const FILE_NAME_BYTES_MAX: usize = 255;

/// The OS error of a simulated read, write, rename or sync that fails, `EIO`.
pub const READ_ERROR_CODE: i32 = 5;
/// The OS error of a simulated write to a full disk or to standard output, `ENOSPC`.
pub const DISK_FULL_CODE: i32 = 28;
/// The OS error of a simulated program that does not start, `EAGAIN`.
pub const SPAWN_ERROR_CODE: i32 = 11;

// ----------------------------------------------------------------------------------------------------------- traits

/// A file's next contents, written whole to the hidden file `beside` it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Staged {
    /// The file the contents are for, symbolic links followed.
    pub path: PathBuf,
    pub beside: PathBuf,
}

const _: () = assert!(size_of::<Staged>() == 48);

/// A lock that `FileSystem::lock` took, given back when it is dropped.
pub trait FileLock {}

impl FileLock for std::fs::File {}

pub trait FileSystem: Send + Sync {
    /// Puts the file's bytes in place of those in `bytes`, a buffer that the caller may keep for the next file; after an
    /// error it holds nothing of use. The real and the simulated file system hash them into the reader's trace session,
    /// the crash report's inputs.
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()>;
    /// `read_into` a buffer of its own.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.read_into(path, &mut bytes)?;
        Ok(bytes)
    }
    /// Writes the whole file, creating its parent directories.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// The directory's entries, each joined onto `path` as given, sorted by path, with what each is, which a directory
    /// tells without a look at the entry itself, so a walk over many files asks for each directory alone.
    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>>;
    /// What the entry at `path` itself is, found by a look at it; `None` where there is none.
    fn entry_kind(&self, path: &Path) -> Option<EntryKind>;
    /// The paths of `entries`.
    fn read_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(self.entries(path)?.into_iter().map(|entry| entry.path).collect())
    }
    fn exists(&self, path: &Path) -> bool;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Makes `link` a symbolic link to `target`, creating its parent directories, so a read of `link` reaches
    /// `target`: R-105's escape through a symlink, on the simulated platform as on the real one.
    fn symlink(&self, _target: &Path, _link: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "this file system makes no symbolic link"))
    }
    /// Moves the file at `from` to `to` in one step, replacing a file at `to` and creating `to`'s parent directories,
    /// so a reader of `to` meets the old file or the new one whole, never a part of either.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Waits for the lock of the file at `path`, which it makes where there is none and which stays: one holder at a
    /// time, in this process or another, until the lock is dropped or its process ends, however that ends. The kernel
    /// keeps it, so between two machines it holds only where their network file system passes locks on.
    fn lock(&self, _path: &Path) -> io::Result<Box<dyn FileLock + '_>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "this file system has no locks"))
    }
    /// `write`, and returns once the bytes would outlast a power loss; a file system without a disk has nothing to sync.
    fn write_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write(path, bytes)
    }
    /// Returns once the names in `directory` would outlast a power loss, as after a rename. One that cannot be synced, its
    /// listing forbidden or its file system without the operation, is logged and no error.
    fn directory_sync(&self, _directory: &Path) -> io::Result<()> {
        Ok(())
    }
    /// Writes and syncs `bytes` into a hidden file beside the existing one at `path`, which a rename onto the staged
    /// path then puts in place, and leaves none behind when it fails. A missing file is a `NotFound` error. A file
    /// system without an entropy source counts its digits up from the hash of `path`, so files replaced at once in one
    /// directory draw different names.
    fn replace_stage(&self, path: &Path, bytes: &[u8]) -> io::Result<Staged> {
        file_names_check(path)?;
        let mut digits = xxhash_rust::xxh3::xxh3_64(path.as_os_str().as_encoded_bytes());
        let mut beside = path_beside(path, digits)?;
        while self.exists(&beside) {
            digits = digits.wrapping_add(1);
            beside = path_beside(path, digits)?;
        }
        if !self.exists(path) {
            return Err(error_not_found(path));
        }
        self.write_synced(&beside, bytes).inspect_err(|_| drop(self.remove_file(&beside)))?;
        Ok(Staged { path: path.to_path_buf(), beside })
    }
    /// The one absolute path of the existing entry that the absolute `path` reaches, without `.`, `..` and symbolic
    /// links, so two paths of one file compare equal; a file system without links resolves the `..` alone, each after a
    /// directory.
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        file_names_check(path)?;
        let mut resolved = PathBuf::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    self.read_dir(&resolved)?;
                    resolved.pop();
                }
                _ => resolved.push(part),
            }
        }
        if self.exists(&resolved) { Ok(resolved) } else { Err(error_not_found(path)) }
    }
    /// Whether the entry itself is a symbolic link, wherever it leads.
    fn is_symlink(&self, path: &Path) -> bool {
        self.entry_kind(path) == Some(EntryKind::Symlink)
    }
    /// Whether the entry is neither a file nor a directory, links followed, as a pipe is, whose read may never end.
    fn is_special(&self, path: &Path) -> bool {
        self.canonicalize(path).is_ok_and(|path| self.entry_kind(&path) == Some(EntryKind::Special))
    }
    /// The entry's `st_mode`, its file type and permission bits, as `stat` gives them: R-353's owner-only socket and
    /// token are `0o140600` and `0o100600`.
    fn mode(&self, _path: &Path) -> io::Result<u32> {
        crate::crash::not_supported("P4")
    }
    /// Watches each of `directories` non-recursively, since a watch on a file ends at its first rename save, through
    /// `notify-debouncer-full` with a 1 ms window, polling the files the directories hold every second where inotify
    /// is unavailable or its watch limit is reached, COMPILER_SPEC, Hot reload (compiler side). `inotify_watches_max`
    /// caps the inotify watches the call may add below the system's limit, a limit reached once a directory would
    /// pass it, so `Some(0)` starts polling at once; `nya watch` passes `None`, the system's limit alone.
    fn watch(&self, _directories: &[PathBuf], _inotify_watches_max: Option<u32>) -> io::Result<Box<dyn Watch>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "not supported yet: P4"))
    }
}

/// What an entry of a directory is, a link not followed: special is neither a file nor a directory, as a pipe is,
/// `FileSystem::is_special`.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Special,
}

const _: () = assert!(size_of::<EntryKind>() == 1);

impl EntryKind {
    fn from_type(kind: std::fs::FileType) -> Self {
        match kind {
            kind if kind.is_symlink() => Self::Symlink,
            kind if kind.is_dir() => Self::Directory,
            kind if kind.is_file() => Self::File,
            _ => Self::Special,
        }
    }
}

/// An entry of a directory: its path, as `FileSystem::read_dir` gives it, and what it is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DirectoryEntry {
    pub path: PathBuf,
    pub kind: EntryKind,
}

const _: () = assert!(size_of::<DirectoryEntry>() == 32);

/// A running watch of `FileSystem::watch`.
pub trait Watch: Send {
    /// Waits up to `timeout_ns` for the next change: the paths one debounced batch of events touched, sorted and each
    /// once, or `None` when the time passed without one.
    fn next(&mut self, timeout_ns: u64) -> io::Result<Option<Vec<PathBuf>>>;
    /// Whether the watch polls every second instead of receiving events; `nya watch` says so.
    fn polling(&self) -> bool;
    /// The window in nanoseconds within which `notify-debouncer-full` folds a save's events into one change, 1 ms,
    /// R-016.
    fn window_ns(&self) -> u64;
}

/// The hidden path beside `path` that `FileSystem::replace_stage` writes, `.<digits>.replace` with 16 hexadecimal
/// digits: `path`'s own name may be as long as a file name can be, so the name holds none of it.
fn path_beside(path: &Path, digits: u64) -> io::Result<PathBuf> {
    if path.file_name().is_none() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: names no file", path.display())));
    }
    Ok(path.with_file_name(format!(".{digits:016x}.replace")))
}

/// One file that is replaced: its path, the contents it has and the contents it gets.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Replacement {
    pub path: PathBuf,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

const _: () = assert!(size_of::<Replacement>() == 72);

/// Why nothing was replaced: the file that failed and its error, and each file replaced that could not be given its old
/// contents back, with the file beside it that holds them.
#[derive(Debug)]
pub struct ReplaceError {
    pub path: PathBuf,
    pub error: io::Error,
    pub unrestored: Vec<Staged>,
}

impl ReplaceError {
    fn new(path: &Path, error: io::Error) -> Self {
        Self { path: path.to_path_buf(), error, unrestored: Vec::new() }
    }
}

/// Gives one file its new contents in one step, so a failed or cut write, a process that ends and a power loss leave it
/// as it was or hold the new contents whole, and a reader meets one of the two. A file saved since `before` was read is
/// an error and keeps the save. Gives the path the file stands at, links followed, whose directory a run syncs once
/// when its files are all replaced: until then a power loss may bring the old contents back.
pub fn file_replace(files: &dyn FileSystem, replacement: &Replacement) -> Result<PathBuf, ReplaceError> {
    let failure = |error| ReplaceError::new(&replacement.path, error);
    let staged = files.replace_stage(&replacement.path, &replacement.after).map_err(failure)?;
    let unchanged = unchanged_check(files, replacement);
    let replaced = unchanged.and_then(|()| files.rename(&staged.beside, &staged.path).map_err(failure));
    if replaced.is_err() {
        staged_discard(files, std::slice::from_ref(&staged));
    }
    replaced.map(|()| staged.path)
}

/// Makes a file with its whole contents in one step, `file_replace` for a path where nothing stands: what stands there
/// by then is an error and stays. The digits of the hidden file are drawn, so no two calls write one.
pub fn file_create(platform: &Platform, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let files = &*platform.files;
    let mut digits = [0; 8];
    platform.entropy.fill(&mut digits);
    let beside = path_beside(path, u64::from_le_bytes(digits))?;
    let placed = files.write_synced(&beside, bytes).and_then(|()| match files.entry_kind(path) {
        Some(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists, "it was made during the run")),
        None => files.rename(&beside, path),
    });
    placed.inspect_err(|_| drop(files.remove_file(&beside)))
}

/// Replaces every file or none: all new contents and all old ones stand beside their files before the first rename, and
/// a file whose rename fails is undone, with those before it, by renames alone. A file that no longer holds its old
/// contents right before its rename was saved by someone else, which fails the run and leaves the save. No failed read,
/// write or rename loses contents: old ones that are not seen back in place, their rename failing, the file saved since
/// or not reading, stay beside it. A process that ends, or loses its power, between two of the renames leaves the files
/// before it replaced, each whole, and all old contents beside them, the one way back to a program of one version. So
/// the hidden names of the old contents are on the disk before the first rename and the renames before any old contents
/// go: each directory is synced twice.
pub fn files_replace(
    files: &Arc<dyn FileSystem>,
    executor: &dyn Executor,
    replacements: &Arc<Vec<Replacement>>,
) -> Result<(), ReplaceError> {
    let [old, new] = files_stage(files, executor, replacements)?;
    let files = files.as_ref();
    let Err(failure) = staged_rename(files, replacements, &new) else {
        staged_discard(files, &old);
        return Ok(());
    };
    // One that was renamed is not beside its file any more.
    staged_discard(files, &new);
    staged_discard(files, &old[failure.renames_tried..]);
    let mut unrestored = Vec::new();
    for (old, replacement) in old.into_iter().take(failure.renames_tried).zip(replacements.iter()) {
        if !file_restore(files, &old, replacement) {
            unrestored.push(old);
        }
    }
    Err(ReplaceError { unrestored, ..failure.error })
}

/// Stages the old contents and the new ones of each replacement beside its file, or nothing when one fails. Each file is
/// a job of its own, since most of the time is the wait for the disk.
fn files_stage(
    files: &Arc<dyn FileSystem>,
    executor: &dyn Executor,
    replacements: &Arc<Vec<Replacement>>,
) -> Result<[Vec<Staged>; 2], ReplaceError> {
    let (job_files, job_replacements) = (files.clone(), replacements.clone());
    let work = move |index: usize| {
        let Replacement { path, before, after } = &job_replacements[index];
        let stage = |bytes| job_files.replace_stage(path, bytes).map_err(|error| ReplaceError::new(path, error));
        let old = stage(before)?;
        let new = stage(after).inspect_err(|_| staged_discard(job_files.as_ref(), std::slice::from_ref(&old)))?;
        Ok((old, new))
    };
    let results = map(executor, (0..replacements.len()).collect(), Arc::new(work)).into_iter();
    let (staged, failed): (Vec<_>, Vec<_>) =
        results.map(|result| result.unwrap_or_else(|record| panic_resume(record))).partition(Result::is_ok);
    let (old, new): (Vec<Staged>, Vec<Staged>) = staged.into_iter().flatten().unzip();
    let Some(error) = failed.into_iter().find_map(Result::err) else { return Ok([old, new]) };
    staged_discard(files.as_ref(), &old);
    staged_discard(files.as_ref(), &new);
    Err(error)
}

fn staged_discard(files: &dyn FileSystem, staged: &[Staged]) {
    for staged in staged {
        let _absent = files.remove_file(&staged.beside);
    }
}

/// Why `staged_rename` stopped, and the renames tried until then, the failed one among them.
struct RenameFailure {
    renames_tried: usize,
    error: ReplaceError,
}

/// Renames each new file into place, its directory synced before the first rename, for the hidden names of the old
/// contents beside it, and after the last. Every file is compared before the first rename, so an early save needs no
/// undo, and again before its own. A directory that does not sync undoes them all, since the old contents beside the
/// files are the only ones the disk is known to hold.
fn staged_rename(files: &dyn FileSystem, replacements: &[Replacement], new: &[Staged]) -> Result<(), RenameFailure> {
    let failure = |renames_tried, error| RenameFailure { renames_tried, error };
    directories_sync(files, new.iter().map(|next| &next.path)).map_err(|error| failure(0, error))?;
    for replacement in replacements {
        unchanged_check(files, replacement).map_err(|error| failure(0, error))?;
    }
    for (index, (next, replacement)) in new.iter().zip(replacements).enumerate() {
        unchanged_check(files, replacement).map_err(|error| failure(index, error))?;
        let renamed = files.rename(&next.beside, &next.path);
        renamed.map_err(|error| failure(index + 1, ReplaceError::new(&replacement.path, error)))?;
    }
    directories_sync(files, new.iter().map(|next| &next.path)).map_err(|error| failure(new.len(), error))
}

/// Syncs the directory of each of `paths`, each directory once.
pub fn directories_sync<'paths, Paths>(files: &dyn FileSystem, paths: Paths) -> Result<(), ReplaceError>
where
    Paths: Iterator<Item = &'paths PathBuf>,
{
    let directories: BTreeSet<&Path> = paths.filter_map(|path| path.parent()).collect();
    for directory in directories {
        files.directory_sync(directory).map_err(|error| ReplaceError::new(directory, error))?;
    }
    Ok(())
}

/// An error when the file no longer holds the contents the replacement was made from.
fn unchanged_check(files: &dyn FileSystem, replacement: &Replacement) -> Result<(), ReplaceError> {
    match files.read(&replacement.path) {
        Ok(read) if read == replacement.before => Ok(()),
        Ok(_) => Err(ReplaceError::new(&replacement.path, io::Error::other("it changed during the run"))),
        Err(error) => Err(ReplaceError::new(&replacement.path, error)),
    }
}

/// Gives a file whose rename was tried its old contents back and returns whether they are seen in place. A rename that
/// reported an error may have taken effect, so what the file holds decides, and one that does not read may hold a save:
/// only contents seen to be this run's are written over, only old ones seen in place are discarded.
fn file_restore(files: &dyn FileSystem, old: &Staged, replacement: &Replacement) -> bool {
    let holds = |bytes: &[u8]| files.read(&old.path).is_ok_and(|read| read == bytes);
    if holds(&replacement.after) && files.rename(&old.beside, &old.path).is_ok() {
        return true;
    }
    let is_in_place = holds(&replacement.before);
    if is_in_place {
        staged_discard(files, std::slice::from_ref(old));
    }
    is_in_place
}

/// The deepest a walk of a directory tree goes. A path Linux takes holds 4096 bytes, so only a tree of symbolic links
/// that leads back into itself, or one made to be deep, nests further.
pub const DIRECTORY_DEPTH_MAX: u32 = 256;

/// Copies every file under `from_directory` of `from` to the same relative path under `to_directory` of `to`.
pub fn directory_copy(
    from: &dyn FileSystem,
    from_directory: &Path,
    to: &dyn FileSystem,
    to_directory: &Path,
) -> io::Result<()> {
    for path in directory_files(from, from_directory)? {
        let relative = path.strip_prefix(from_directory).map_err(io::Error::other)?;
        to.write(&to_directory.join(relative), &from.read(&path)?)?;
    }
    Ok(())
}

/// Every file under `directory` of `files`, depth first in path order; a directory that does not list and one deeper
/// than `DIRECTORY_DEPTH_MAX` are errors.
pub fn directory_files(files: &dyn FileSystem, directory: &Path) -> io::Result<Vec<PathBuf>> {
    entries_files(files, files.read_dir(directory)?)
}

/// `directory_files` of a directory whose `entries` are read.
fn entries_files(files: &dyn FileSystem, entries: Vec<PathBuf>) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut directories = vec![entries.into_iter()];
    while let Some(entries) = directories.last_mut() {
        let Some(path) = entries.next() else {
            directories.pop();
            continue;
        };
        match files.read_dir(&path) {
            Ok(_) if directories.len() == DIRECTORY_DEPTH_MAX as usize => return Err(depth_error(&path)),
            Ok(entries) => directories.push(entries.into_iter()),
            // Listed but not found, it is a symbolic link to nothing.
            Err(error) if matches!(error.kind(), io::ErrorKind::NotADirectory | io::ErrorKind::NotFound) => {
                found.push(path);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(found)
}

fn depth_error(directory: &Path) -> io::Error {
    let shown = directory.display();
    io::Error::other(format!("{shown} nests more than {DIRECTORY_DEPTH_MAX} directories: move it up or remove it"))
}

/// Monotonic time in nanoseconds since the clock's creation.
pub trait Clock: Send + Sync {
    fn now_ns(&self) -> u64;
    /// Moves a virtual clock on, as the `SimulatedExecutor` does at each job; real time passes by itself.
    fn advance(&self, _nanoseconds: u64) {}
}

/// Why a process's arguments are not all text: what the `InvalidData` error of `Environment::arguments` carries.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ArgumentsNotUtf8 {
    /// The first argument that is not UTF-8, counted from 1.
    pub position: usize,
    /// Every argument, a byte that is not UTF-8 as U+FFFD: only for reading how to report the error.
    pub lossy: Vec<String>,
}

impl fmt::Display for ArgumentsNotUtf8 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "argument {} is not UTF-8: {}", self.position, self.lossy[self.position - 1])
    }
}

impl std::error::Error for ArgumentsNotUtf8 {}

pub trait Environment: Send + Sync {
    /// The process arguments without the program name; an argument that is not UTF-8 is an `InvalidData` error naming
    /// its position, never a silently changed path, and carries `ArgumentsNotUtf8`.
    fn arguments(&self) -> io::Result<Vec<String>>;
    fn variable(&self, name: &str) -> Option<String>;
    fn thread_count(&self) -> usize;
    fn current_directory(&self) -> io::Result<PathBuf>;
    fn executable_path(&self) -> io::Result<PathBuf>;
    fn temporary_directory(&self) -> PathBuf;
}

pub trait Console: Send + Sync {
    /// Writes to standard output, a failure kept for `output_error`.
    fn output_write(&self, bytes: &[u8]);
    fn error_write(&self, bytes: &[u8]);
    fn output_is_terminal(&self) -> bool;
    fn error_is_terminal(&self) -> bool {
        false
    }
    /// The first write to standard output that failed, `None` while every write went through or the reader closed the
    /// stream, whose bytes nobody waits for: a command that lost its output never exits 0, R-337.
    fn output_error(&self) -> Option<String>;
    /// Why a write to `stream` failed first, so that nothing written after it need arrive, `None` while none did.
    fn stream_end(&self, stream: ProcessStream) -> Option<StreamEnd> {
        (stream == ProcessStream::Output && self.output_error().is_some()).then_some(StreamEnd::Failed)
    }
    /// Reads standard input into `buffer`, `Ok(0)` at its end: what `nya format -` formats and `nya lsp` reads its
    /// client's messages from.
    fn input_read(&self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "this console has no standard input"))
    }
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

/// One of the two streams a process writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProcessStream {
    Output,
    Error,
}

/// Why a stream takes no more bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreamEnd {
    /// Its reader closed it, having read all it wanted.
    ReaderGone,
    /// The environment refused a write, a full disk's.
    Failed,
}

impl StreamEnd {
    fn from_error(error: &io::Error) -> Self {
        if error.kind() == io::ErrorKind::BrokenPipe { Self::ReaderGone } else { Self::Failed }
    }
}

/// Takes bytes a process wrote to a stream and returns whether the stream still takes more.
pub type StreamReceiver<'a> = dyn FnMut(ProcessStream, &[u8]) -> bool + 'a;

/// How `Processes::run_streamed` runs a process, and what it tells of it.
///
/// - `are_own` says by `ProcessStream` whether the process writes to this process's own stream, a terminal, itself, so
///   that it sees one, its size and every change of it. `receive` gets nothing of such a stream.
/// - `has_input` says whether it reads this process's own standard input. One without reads the end at once.
/// - `started` is called once the process runs its program, whose file may change from then on.
pub struct StreamedRun<'run> {
    pub are_own: [bool; 2],
    pub has_input: bool,
    pub started: &'run mut dyn FnMut(),
    pub receive: &'run mut StreamReceiver<'run>,
}

/// A child process started by `Processes::spawn`, spoken to over its standard input and output: the macro host of
/// R-081, which the language server restarts when it dies.
pub trait Child: Send {
    /// Writes all of `bytes` to the child's standard input; a child that died is a `BrokenPipe` error.
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Reads what the child wrote to its standard output into `buffer`, blocking until some arrives; 0 at its end.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize>;
    /// Ends the child at once, as a crash would.
    fn kill(&mut self) -> io::Result<()>;
}

pub trait Processes: Send + Sync {
    /// Runs the command to its end and returns its exit code and output.
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput>;

    /// Runs the command to its end, gives `run.receive` the bytes of each stream
    /// as they come, in their order, and returns the exit code, `None` when a signal ended the process. A stream that
    /// takes no more is closed, so the process ends as it would writing to a closed stream itself. A process that it
    /// left running is not waited for, and what that one writes after its end is lost.
    fn run_streamed(&self, command: &ProcessCommand, run: StreamedRun<'_>) -> io::Result<Option<i32>> {
        let ran = self.run(command)?;
        (run.started)();
        for (stream, bytes) in [(ProcessStream::Output, &ran.stdout), (ProcessStream::Error, &ran.stderr)] {
            if !bytes.is_empty() {
                (run.receive)(stream, bytes);
            }
        }
        Ok(ran.code)
    }

    /// Starts the command as a child that lives until it exits or is killed, R-081; processes that start no child
    /// refuse with an `Unsupported` error naming the program.
    fn spawn(&self, command: &ProcessCommand) -> io::Result<Box<dyn Child>> {
        let message = format!("{}: these processes start no child", command.program.display());
        Err(io::Error::new(io::ErrorKind::Unsupported, message))
    }
}

/// A git commit's SHA-1 id, R-292: v1 reads SHA-1 repositories only.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct GitCommit(pub [u8; 20]);

/// One entry of a commit's tree as the remote serves it, before the checkout writes or refuses it, R-292.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum GitEntry {
    File {
        bytes: Vec<u8>,
        executable: bool,
    },
    /// A symbolic link and the target it points to.
    Symlink(Vec<u8>),
    /// A nested submodule: the commit the tree records for it.
    Gitlink(GitCommit),
}

/// The network side of a git import, R-286: `gix` over `rustls` for real, seeded repositories for the simulation.
/// A repository is named by its HTTPS URL, `https://<host>/<path>`.
pub trait GitRemote: Send + Sync {
    /// The repository's URL as the remote reports it after redirects, R-291; a missing repository, a SHA-256 one,
    /// R-292, an unreachable host and a refused login are errors naming them. The loader probes the prefixes of an
    /// import without `@` with it, R-286.
    fn location(&self, url: &str) -> io::Result<String>;
    /// The commit that `name`, a tag, a full 40 hex digit commit id or `HEAD` for the default branch, names in the
    /// repository now; a missing repository or name and an unreachable host are errors naming them.
    fn resolve(&self, url: &str, name: &str) -> io::Result<GitCommit>;
    /// The commit's tree, fetched shallow: every path, as raw bytes, with its entry, in the tree's order.
    fn fetch(&self, url: &str, commit: GitCommit) -> io::Result<Vec<(Vec<u8>, GitEntry)>>;
}

/// Removes every file under `directory`, so a build there starts with no cache; a directory that does not exist holds
/// nothing to remove. Directories are not removed: on the real file system the emptied ones stay, while the simulated
/// one holds no directory apart from the files under it, so there `directory` no longer exists afterwards.
pub fn files_remove(files: &dyn FileSystem, directory: &Path) -> io::Result<()> {
    let entries = match files.read_dir(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    entries_files(files, entries)?.iter().try_for_each(|path| files.remove_file(path))
}

/// One end of a connection over a local socket.
pub trait LocalStream: Send {
    /// Reads into `buffer`, waiting at most `timeout_ns`: `Ok(0)` once the peer closed, a `TimedOut` error past the
    /// wait.
    fn read(&mut self, buffer: &mut [u8], timeout_ns: u64) -> io::Result<usize>;
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Closes this end's writing side, so the peer reads its end.
    fn write_close(&mut self) -> io::Result<()>;
}

/// Local sockets, the warm database's of R-351 and the hot reload agent's of R-353: a Unix socket, a named pipe or a
/// localhost TCP port.
pub trait LocalSocket: Send + Sync {
    /// Connects to the socket at `path`.
    fn connect(&self, path: &Path) -> io::Result<Box<dyn LocalStream>>;
}

/// The link `nya watch` and `nya run` hold to the hot reload agent in the program they run, R-018, R-019, R-353:
/// really a `LocalSocket` connection, or TCP over `adb forward` on Android, R-287, to the built program; simulated,
/// an in-memory model of the program. Its operations join with the agent's protocol, their first user, at P4.
pub trait AgentLink: Send + Sync {}

// ------------------------------------------------------------------------------------------------------------- real

#[derive(Default)]
pub struct RealFileSystem {}

impl RealFileSystem {
    pub fn new() -> Self {
        Self {}
    }
}

/// Runs `place`, which puts a file at `path`, and only when its directory is missing or no directory makes the directory
/// and runs it again, so a file whose directory stands costs no further call. The error is then that of making the
/// directory, or the second run's once the directory stands.
fn with_parent_directory<Value>(path: &Path, place: impl Fn() -> io::Result<Value>) -> io::Result<Value> {
    let error = match place() {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    if !matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) {
        return Err(error);
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    place()
}

/// The next entry `listed` holds, which std makes a block for, its path joined with the directory's.
fn directory_entry_next(listed: &mut std::fs::ReadDir) -> Option<io::Result<DirectoryEntry>> {
    let _exempt = exempt_enter(Exemption::DirectoryEntries);
    let entry_build = |entry: std::fs::DirEntry| {
        // The system gives the type with the entry, and std looks at the entry where a file system does not.
        let kind = EntryKind::from_type(entry.file_type()?);
        Ok(DirectoryEntry { path: entry.path(), kind })
    };
    Some(listed.next()?.and_then(entry_build))
}

/// Creates a file where none is, which on Unix nobody but its owner may open.
fn file_owned_create(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)
}

/// The mode of a file for a copy of another group: that group and everyone, the last one among them, get what both had.
/// No program runs as the group.
#[cfg(unix)]
const fn mode_of_other_group(mode: u32) -> u32 {
    let shared = mode & mode >> 3 & 0o007;
    mode & !0o2077 | shared << 3 | shared
}

/// Syncs a file through the handle that wrote it: Windows syncs through none that was opened for reading.
fn file_sync(file: &std::fs::File) -> io::Result<()> {
    file.sync_all().inspect(|()| crate::counter!("files.synced", 1))
}

impl FileSystem for RealFileSystem {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        bytes.clear();
        let mut file = std::fs::File::open(path)?;
        // It reserves the file's length.
        file.read_to_end(bytes).inspect_err(|error| {
            if error.kind() == io::ErrorKind::OutOfMemory {
                let length = file.metadata().map_or(0, |metadata| metadata.len());
                crate::crash::read_refusal_raise(usize::try_from(length).unwrap_or(usize::MAX));
            }
        })?;
        crate::trace::input_hash_record(path, bytes);
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        with_parent_directory(path, || std::fs::write(path, bytes))
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let mut entries = Vec::new();
        let mut listed = std::fs::read_dir(path)?;
        while let Some(entry) = directory_entry_next(&mut listed) {
            entries.push(entry?);
        }
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(entries)
    }

    fn exists(&self, path: &Path) -> bool {
        std::fs::exists(path).is_ok_and(|exists| exists)
    }

    /// By `metadata`, since a pipe behind a link, as `/dev/stdin` may be, has no path to look at.
    fn is_special(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|entry| !entry.is_file() && !entry.is_dir())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        with_parent_directory(to, || std::fs::rename(from, to))
    }

    fn lock(&self, path: &Path) -> io::Result<Box<dyn FileLock + '_>> {
        let file = with_parent_directory(path, || {
            std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(path)
        })?;
        file.lock()?;
        Ok(Box::new(file))
    }

    fn write_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        with_parent_directory(path, || {
            let mut file = std::fs::File::create(path)?;
            file.write_all(bytes)?;
            file_sync(&file)
        })
    }

    fn directory_sync(&self, directory: &Path) -> io::Result<()> {
        // Only Unix opens a directory as a file; elsewhere the file system's own journal keeps the names.
        if !cfg!(unix) {
            return Ok(());
        }
        let Err(error) = std::fs::File::open(directory).and_then(|directory| directory.sync_all()) else {
            crate::counter!("files.directories_synced", 1);
            return Ok(());
        };
        // Of what fsync(2) names, these are a disk's failure; any other says that this directory cannot be synced.
        let is_disk_full = matches!(error.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded);
        if is_disk_full || error.raw_os_error() == Some(READ_ERROR_CODE) {
            return Err(error);
        }
        crate::log!(Level::Warn, "files.directory_not_synced", text = &format!("{}: {error}", directory.display()));
        Ok(())
    }

    #[cfg(unix)]
    fn symlink(&self, target: &Path, link: &Path) -> io::Result<()> {
        with_parent_directory(link, || std::os::unix::fs::symlink(target, link))
    }

    /// Follows a symbolic link to the file it names and refuses a read-only one. Keeps the file's permissions, of which
    /// group and others get only what both had where the new file has another group. The file beside it is this call's
    /// alone, created under a name of random digits that no file has, and has its permissions before it has a byte.
    fn replace_stage(&self, path: &Path, bytes: &[u8]) -> io::Result<Staged> {
        let path = std::fs::canonicalize(path)?;
        let original = std::fs::metadata(&path)?;
        #[allow(unused_mut, reason = "only Unix has groups")]
        let mut permissions = original.permissions();
        if permissions.readonly() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{}: read-only", path.display())));
        }
        let (beside, mut file) = loop {
            let mut digits = [0; 8];
            RealEntropy {}.fill(&mut digits);
            let beside = path_beside(&path, u64::from_le_bytes(digits))?;
            match file_owned_create(&beside) {
                Ok(file) => break (beside, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        };
        #[cfg(unix)]
        if file.metadata()?.gid() != original.gid() {
            permissions.set_mode(mode_of_other_group(permissions.mode()));
        }
        let written = file.set_permissions(permissions).and_then(|()| file.write_all(bytes));
        let written = written.and_then(|()| file_sync(&file));
        drop(file);
        if let Err(error) = written {
            let _absent = std::fs::remove_file(&beside);
            return Err(error);
        }
        Ok(Staged { path, beside })
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        std::fs::symlink_metadata(path).ok().map(|entry| EntryKind::from_type(entry.file_type()))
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
        let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
        let lossy = arguments.iter().map(|argument| argument.to_string_lossy().into_owned()).collect();
        match arguments.iter().position(|argument| argument.to_str().is_none()) {
            None => Ok(lossy),
            Some(index) => {
                let error = ArgumentsNotUtf8 { position: index + 1, lossy };
                Err(io::Error::new(io::ErrorKind::InvalidData, error))
            }
        }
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

/// The process's standard streams; bytes written to a closed stream are dropped, and any other failed write to standard
/// output is kept for `output_error`. `stream_ends` is indexed by `ProcessStream`.
#[derive(Default)]
pub struct RealConsole {
    output_error: Mutex<Option<String>>,
    stream_ends: [Mutex<Option<StreamEnd>>; 2],
}

impl RealConsole {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Console for RealConsole {
    fn output_write(&self, bytes: &[u8]) {
        let mut output = std::io::stdout().lock();
        if let Err(error) = output.write_all(bytes).and_then(|()| output.flush()) {
            let end = StreamEnd::from_error(&error);
            lock(&self.stream_ends[ProcessStream::Output as usize]).get_or_insert(end);
            if end == StreamEnd::Failed {
                lock(&self.output_error).get_or_insert(error.to_string());
            }
        }
    }

    fn error_write(&self, bytes: &[u8]) {
        if let Err(error) = std::io::stderr().lock().write_all(bytes) {
            lock(&self.stream_ends[ProcessStream::Error as usize]).get_or_insert(StreamEnd::from_error(&error));
        }
    }

    fn stream_end(&self, stream: ProcessStream) -> Option<StreamEnd> {
        *lock(&self.stream_ends[stream as usize])
    }

    fn output_is_terminal(&self) -> bool {
        std::io::stdout().is_terminal()
    }

    fn error_is_terminal(&self) -> bool {
        std::io::stderr().is_terminal()
    }

    fn input_read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        std::io::stdin().lock().read(buffer)
    }

    fn output_error(&self) -> Option<String> {
        lock(&self.output_error).clone()
    }
}

/// `getrandom` of the OS.
pub struct RealEntropy {}

impl Entropy for RealEntropy {
    /// Panics when the OS has no entropy to give, an internal error the crash funnel reports.
    fn fill(&self, bytes: &mut [u8]) {
        if let Err(error) = getrandom::fill(bytes) {
            panic!("the OS entropy source failed: {error}");
        }
    }
}

/// `std::process::Command`.
pub struct RealProcesses {}

/// The most bytes of a process's stream passed on at once, a pipe's capacity on Linux.
const STREAM_READ_BYTES: usize = 64 * 1024;

fn std_command_build(command: &ProcessCommand) -> std::process::Command {
    let _exempt = exempt_enter(Exemption::ProcessArguments);
    let mut process = std::process::Command::new(&command.program);
    process.args(&command.arguments).envs(command.environment.iter().map(|(name, value)| (name, value)));
    if let Some(directory) = &command.directory {
        process.current_dir(directory);
    }
    process
}

/// What one read of a process's stream gave.
struct StreamChunk {
    stream: ProcessStream,
    bytes: Vec<u8>,
}

const STREAM_STACK_BYTES: usize = 256 * 1024;
const END_MARK_BYTES: usize = 16;
/// How long the end of a stream waits for room in a pipe that does not wait itself.
const MARK_RETRY_INTERVAL: Duration = Duration::from_millis(1);
/// The most bytes a process without privileges may give a pipe on Linux, unless `fs.pipe-max-size` was changed, and
/// more than a pipe of any other system holds. A new pipe holds 64 KiB.
const PIPE_BYTES_MAX: usize = 1 << 20;

/// The two streams of a process, by `ProcessStream`, and how its end is told in them, which another process it left
/// running may hold open for as long as it likes: once the process has ended, `mark`, bytes that nobody else knows, goes
/// into each pipe behind all it wrote. `is_marked` is set before that, so that what was read while it is not holds no
/// part of the mark. `are_closed` holds the streams whose receiver takes no more.
struct ProcessStreams {
    mark: [u8; END_MARK_BYTES],
    is_marked: AtomicBool,
    writers: [PipeWriter; 2],
    are_closed: [AtomicBool; 2],
}

impl ProcessStreams {
    /// Waits for the process and marks its end. A pipe is the process's own, which may have left it full and
    /// non-blocking, so the mark waits for the reader to make room; it goes in whole or not at all, being shorter than
    /// what a pipe takes in one step. Any other error is that of a pipe whose reader is gone.
    fn end_mark(&self, child: &Mutex<std::process::Child>) -> io::Result<()> {
        let ended = lock(child).wait();
        self.is_marked.store(true, Ordering::SeqCst);
        for mut writer in &self.writers {
            while writer.write_all(&self.mark).is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock) {
                std::thread::sleep(MARK_RETRY_INTERVAL);
            }
        }
        ended.map(drop)
    }
}

/// Runs the command and gives `run.receive` what it writes to its two streams, in the order it comes, until it ends.
/// `stack_of` gives the bytes of the stack of each of its threads, right before it starts: that of the output, of the
/// error and of the end.
fn command_stream(
    mut command: std::process::Command,
    stack_of: &dyn Fn(usize) -> usize,
    run: StreamedRun<'_>,
) -> io::Result<ExitStatus> {
    let mut mark = [0; END_MARK_BYTES];
    RealEntropy {}.fill(&mut mark);
    let (output, output_writer) = io::pipe()?;
    let (error, error_writer) = io::pipe()?;
    // The pipe of an own stream carries the mark of the end alone.
    let [output_is_own, error_is_own] = run.are_own;
    if !output_is_own {
        command.stdout(output_writer.try_clone()?);
    }
    if !error_is_own {
        command.stderr(error_writer.try_clone()?);
    }
    if !run.has_input {
        command.stdin(std::process::Stdio::null());
    }
    let writers = [output_writer, error_writer];
    let streams = &ProcessStreams { mark, is_marked: AtomicBool::default(), writers, are_closed: Default::default() };
    // It returns once the process runs its program.
    let child = &Mutex::new(command.spawn()?);
    (run.started)();
    // Its copies of the pipes' ends for writing go with it.
    drop(command);
    // Holding no more than one read keeps a program that outruns the reader waiting, as a pipe does.
    let (error_sender, receiver) = sync_channel(0);
    let output_sender = error_sender.clone();
    std::thread::scope(|scope| {
        let spawn = |thread, work: Box<dyn FnOnce() -> io::Result<()> + Send>| {
            std::thread::Builder::new().stack_size(stack_of(thread)).spawn_scoped(scope, work)
        };
        // The one that waits holds the process, so it starts once nothing is left that has to kill it.
        let started = spawn(0, Box::new(|| pipe_forward(ProcessStream::Output, output, output_sender, streams)))
            .and_then(move |output_thread| {
                let error_forward = || pipe_forward(ProcessStream::Error, error, error_sender, streams);
                let error_thread = spawn(1, Box::new(error_forward))?;
                Ok([output_thread, error_thread, spawn(2, Box::new(|| streams.end_mark(child)))?])
            });
        let ended = started.and_then(move |threads| {
            for StreamChunk { stream, bytes } in receiver {
                if !(run.receive)(stream, &bytes) {
                    streams.are_closed[stream as usize].store(true, Ordering::Relaxed);
                }
            }
            threads.into_iter().try_for_each(|thread| thread.join().expect("a stream's thread does not panic"))
        });
        // The receiver is gone here, so a thread that did start stops at the mark or at its next chunk.
        ended.inspect_err(|_| {
            let _killed = lock(child).kill();
            let _ended = streams.end_mark(child);
        })
    })?;
    lock(child).wait()
}

/// Sends what `pipe` gives until the mark of its process's end or until the stream is closed, then closes it. More bytes
/// than a pipe holds, read since that end, are the end as well: the process's own came before them.
fn pipe_forward<Pipe>(
    stream: ProcessStream,
    mut pipe: Pipe,
    sender: SyncSender<StreamChunk>,
    streams: &ProcessStreams,
) -> io::Result<()>
where
    Pipe: Read,
{
    let mut buffer = vec![0; STREAM_READ_BYTES];
    // What was read and not sent: once the process has ended, the last bytes may be the beginning of the mark.
    let mut waiting = Vec::new();
    let mut read_since_end = 0;
    while !streams.are_closed[stream as usize].load(Ordering::Relaxed) && read_since_end <= PIPE_BYTES_MAX {
        let was_marked = streams.is_marked.load(Ordering::SeqCst);
        let count = match pipe.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        read_since_end += if was_marked { count } else { 0 };
        waiting.extend_from_slice(&buffer[..count]);
        let is_marked = streams.is_marked.load(Ordering::SeqCst);
        let mark_start = waiting.windows(END_MARK_BYTES).position(|bytes| is_marked && bytes == streams.mark);
        let held = if is_marked { waiting.len().min(END_MARK_BYTES - 1) } else { 0 };
        let rest = waiting.split_off(mark_start.unwrap_or(waiting.len() - held));
        let bytes = std::mem::replace(&mut waiting, rest);
        let is_sent = bytes.is_empty() || sender.send(StreamChunk { stream, bytes }).is_ok();
        if count == 0 || mark_start.is_some() || !is_sent {
            break;
        }
    }
    Ok(())
}

impl Processes for RealProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let output = std_command_build(command).output()?;
        Ok(ProcessOutput { code: output.status.code(), stdout: output.stdout, stderr: output.stderr })
    }

    fn run_streamed(&self, command: &ProcessCommand, run: StreamedRun<'_>) -> io::Result<Option<i32>> {
        Ok(command_stream(std_command_build(command), &|_| STREAM_STACK_BYTES, run)?.code())
    }

    fn spawn(&self, _command: &ProcessCommand) -> io::Result<Box<dyn Child>> {
        crate::not_supported("P5")
    }
}

/// `gix` over `rustls`, shallow fetches of one commit, R-286.
pub struct RealGitRemote {}

impl GitRemote for RealGitRemote {
    fn location(&self, _url: &str) -> io::Result<String> {
        crate::not_supported("P5")
    }

    fn resolve(&self, _url: &str, _name: &str) -> io::Result<GitCommit> {
        crate::not_supported("P5")
    }

    fn fetch(&self, _url: &str, _commit: GitCommit) -> io::Result<Vec<(Vec<u8>, GitEntry)>> {
        crate::not_supported("P5")
    }
}

/// Local sockets of the host: Unix sockets, named pipes on Windows.
pub struct RealLocalSocket {}

impl LocalSocket for RealLocalSocket {
    fn connect(&self, _path: &Path) -> io::Result<Box<dyn LocalStream>> {
        crate::crash::not_supported("P4")
    }
}

/// The link to the built program's agent over its owner-only socket.
pub struct RealAgentLink {}

impl AgentLink for RealAgentLink {}

// -------------------------------------------------------------------------------------------------------- simulated

/// Virtual nanoseconds, advanced by the scheduler, `jobs::SIMULATED_JOB_NS` a job, and by slow reads.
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

    fn advance(&self, nanoseconds: u64) {
        self.advance(nanoseconds);
    }
}

/// One file's bytes, and whether they are on the disk rather than in the system's memory alone.
#[derive(Clone)]
struct SimulatedFile {
    bytes: Vec<u8>,
    is_synced: bool,
}

/// The files by name. `names_unsynced` holds each name whose directory was not synced since it changed, with the file the
/// disk still has under it, noted only where the power may go.
#[derive(Default)]
struct SimulatedFiles {
    files: BTreeMap<PathBuf, SimulatedFile>,
    names_unsynced: BTreeMap<PathBuf, Option<SimulatedFile>>,
    /// Each symbolic link and the path it names, relative to the link's directory unless it is absolute.
    links: BTreeMap<PathBuf, PathBuf>,
}

/// The most symbolic links one path may follow, Linux's 40; past it the path is a loop.
const LINKS_FOLLOWED_MAX: u32 = 40;

impl SimulatedFiles {
    /// Puts `file` under the name `path`, or nothing, and returns what stood there. A test's own arrangement, outside
    /// every session, is on the disk at once.
    fn name_set(&mut self, faults: &FaultPoints, path: &Path, file: Option<SimulatedFile>) -> Option<SimulatedFile> {
        if !crate::trace::session_is_active() {
            self.names_unsynced.remove(path);
        } else if faults.may_lose_power() && !self.names_unsynced.contains_key(path) {
            self.names_unsynced.insert(path.to_path_buf(), self.files.get(path).cloned());
        }
        match file {
            Some(file) => self.files.insert(path.to_path_buf(), file),
            None => self.files.remove(path),
        }
    }

    /// Leaves what a disk may hold of the changes not synced: each name as it is or as it was, and of each file's bytes
    /// none, a first part or all.
    fn power_lose(&mut self, random: &mut Random) {
        for (path, before) in std::mem::take(&mut self.names_unsynced) {
            if random.happens(500) {
                continue;
            }
            match before {
                Some(file) => self.files.insert(path, file),
                None => self.files.remove(&path),
            };
        }
        for file in self.files.values_mut().filter(|file| !file.is_synced) {
            match random.below(3) {
                0 => file.bytes.clear(),
                1 => file.bytes.truncate(random.below(file.bytes.len() as u64 + 1) as usize),
                _ => {}
            }
            file.is_synced = true;
        }
    }

    fn is_directory(&self, path: &Path) -> bool {
        names_below(&self.files, path).chain(names_below(&self.links, path)).next().is_some()
    }

    /// Where a path's file is held. Without links that is `path_resolve`'s lexical answer.
    fn path_follow<'path>(&self, path: &'path Path) -> io::Result<Cow<'path, Path>> {
        match self.links.is_empty() {
            true => path_resolve(path),
            false => self.links_follow(&path_absolute(path)?).map(Cow::Owned),
        }
    }

    /// Where a path's own entry is held, a link that it names not followed.
    fn entry_follow<'path>(&self, path: &'path Path) -> io::Result<Cow<'path, Path>> {
        if self.links.is_empty() {
            return path_resolve(path);
        }
        let absolute = path_absolute(path)?;
        let Some(name) = absolute.file_name() else { return self.links_follow(&absolute).map(Cow::Owned) };
        let mut entry = self.links_follow(absolute.parent().expect("a path with a name has a parent"))?;
        entry.push(name);
        Ok(Cow::Owned(entry))
    }

    /// An absolute path with its links followed and without `.` and `..`, each `..` after a directory. The entry
    /// itself need not exist.
    fn links_follow(&self, path: &Path) -> io::Result<PathBuf> {
        let parts = |path: &Path| path.components().rev().map(|part| part.as_os_str().to_owned()).collect::<Vec<_>>();
        let mut resolved = PathBuf::new();
        let mut waiting = parts(path);
        let mut followed = 0;
        while let Some(part) = waiting.pop() {
            if part == "." {
                continue;
            }
            if part == ".." {
                if !self.is_directory(&resolved) {
                    return Err(error_not_found(path));
                }
                resolved.pop();
                continue;
            }
            // An absolute target starts at the root again, as `push` does.
            resolved.push(part);
            let Some(target) = self.links.get(&resolved) else { continue };
            followed += 1;
            if followed > LINKS_FOLLOWED_MAX {
                return Err(io::Error::other(format!("{}: too many levels of symbolic links", path.display())));
            }
            resolved.pop();
            waiting.extend(parts(target));
        }
        Ok(resolved)
    }
}

/// An in-memory `BTreeMap` of files. A read, write, rename, sync or removal inside a trace session, the compiler's run,
/// is a probe point of `FaultPoints`; one outside a session, a test arranging or inspecting, draws nothing and so leaves
/// every later fault as it was. Directories are implicit: a path is a directory while a file lies below it. Every file is
/// held by its absolute path, a relative one resolved against `SIMULATED_CURRENT_DIRECTORY`.
pub struct SimulatedFileSystem {
    state: Mutex<SimulatedFiles>,
    faults: Arc<FaultPoints>,
    locks_held: Mutex<BTreeSet<PathBuf>>,
    lock_dropped: Condvar,
}

/// A lock of the simulated file system, which makes no file for it.
struct SimulatedLock<'files> {
    files: &'files SimulatedFileSystem,
    path: PathBuf,
}

impl FileLock for SimulatedLock<'_> {}

impl Drop for SimulatedLock<'_> {
    fn drop(&mut self) {
        lock(&self.files.locks_held).remove(&self.path);
        self.files.lock_dropped.notify_all();
    }
}

impl SimulatedFileSystem {
    pub fn new(seed: Seed, faults: Faults) -> Self {
        Self::with_fault_points(Arc::new(FaultPoints::new(seed, faults)))
    }

    pub fn with_fault_points(faults: Arc<FaultPoints>) -> Self {
        Self { state: Mutex::default(), faults, locks_held: Mutex::default(), lock_dropped: Condvar::new() }
    }

    /// The virtual clock its slow reads and clock jumps advance, which `Platform::simulated` shares as the platform's.
    pub fn clock(&self) -> Arc<SimulatedClock> {
        self.faults.clock.clone()
    }

    /// Syncs the entry at `path` by `sync`, which its place is given to.
    fn sync(&self, path: &Path, sync: impl FnOnce(&mut SimulatedFiles, &Path)) -> io::Result<()> {
        let _owner = owner_enter(Owner::Harness);
        let mut state = lock(&self.state);
        let place = state.path_follow(path)?;
        let fate = self.faults.change_draw(Change::Sync, path);
        if fate.length.is_some() {
            sync(&mut state, &place);
        }
        Self::change_end(&mut state, fate)
    }

    /// Ends a change of the files: the power goes when its fate says so, and its caller is told the error.
    fn change_end(state: &mut SimulatedFiles, fate: ChangeFate) -> io::Result<()> {
        if let Some(mut random) = fate.power_loss {
            state.power_lose(&mut random);
        }
        fate.error.map_or(Ok(()), Err)
    }
}

/// The paths in `names` that lie below `directory`, sorted.
fn names_below<'names, V>(
    names: &'names BTreeMap<PathBuf, V>,
    directory: &Path,
) -> impl Iterator<Item = &'names PathBuf> {
    let after = names.range::<Path, _>((Bound::Excluded(directory), Bound::Unbounded));
    after.map(|(name, _)| name).take_while(move |name| name.starts_with(directory))
}

/// A read that stopped after `read` of the file's `length` bytes.
fn error_short_read(path: &Path, read: u64, length: usize) -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, format!("{}: short read, {read} of {length} bytes", path.display()))
}

/// Whether a file may be placed at `path`: no file lies below it and none of its ancestors is a file.
fn file_place_check(files: &BTreeMap<PathBuf, SimulatedFile>, path: &Path) -> io::Result<()> {
    if names_below(files, path).next().is_some() {
        return Err(error_is_directory(path));
    }
    if let Some(ancestor) = path.ancestors().skip(1).find(|ancestor| files.contains_key(*ancestor)) {
        let message = format!("{}: {} is a file", path.display(), ancestor.display());
        return Err(io::Error::new(io::ErrorKind::NotADirectory, message));
    }
    Ok(())
}

fn error_is_directory(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::IsADirectory, format!("{}: is a directory", path.display()))
}

fn error_not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("{}: no such file or directory", path.display()))
}

/// Refuses a path with a file or directory name longer than `FILE_NAME_BYTES_MAX`, as the OS does in every call.
fn file_names_check(path: &Path) -> io::Result<()> {
    if path.components().any(|component| component.as_os_str().len() > FILE_NAME_BYTES_MAX) {
        return Err(io::Error::new(io::ErrorKind::InvalidFilename, format!("{}: file name too long", path.display())));
    }
    Ok(())
}

/// A relative path below the simulated current directory, an absolute one as it is; the empty path names nothing.
fn path_absolute(path: &Path) -> io::Result<Cow<'_, Path>> {
    if path.as_os_str().is_empty() {
        return Err(error_not_found(path));
    }
    file_names_check(path)?;
    match path.is_absolute() {
        true => Ok(Cow::Borrowed(path)),
        false => Ok(Cow::Owned(Path::new(SIMULATED_CURRENT_DIRECTORY).join(path))),
    }
}

/// `path` as the simulated files hold it: a relative path below the simulated current directory, as the OS resolves
/// one, each `..` folded with the segment before it, the root its own parent, and the empty path naming nothing. The
/// fold is lexical, for files without a symbolic link, so the folded segment need not exist and may be a file.
fn path_resolve(path: &Path) -> io::Result<Cow<'_, Path>> {
    let absolute = path_absolute(path)?;
    if !absolute.components().any(|component| component == Component::ParentDir) {
        return Ok(absolute);
    }
    let mut folded = PathBuf::new();
    for component in absolute.components() {
        if component == Component::ParentDir {
            folded.pop();
        } else {
            folded.push(component);
        }
    }
    Ok(Cow::Owned(folded))
}

impl FileSystem for SimulatedFileSystem {
    fn read_into(&self, path: &Path, bytes: &mut Vec<u8>) -> io::Result<()> {
        let _owner = owner_enter(Owner::Harness);
        self.faults.path_check(path)?;
        let state = lock(&self.state);
        let place = state.path_follow(path)?;
        let file = state.files.get(&*place);
        if crate::trace::session_is_active() {
            self.faults.read_draw(path, file.map(|file| file.bytes.len()))?;
        }
        let Some(file) = file else {
            return Err(if state.is_directory(&place) { error_is_directory(path) } else { error_not_found(path) });
        };
        file.bytes.clone_into(bytes);
        crate::trace::input_hash_record(path, bytes);
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let _owner = owner_enter(Owner::Harness);
        let mut state = lock(&self.state);
        let place = state.path_follow(path)?;
        file_place_check(&state.files, &place)?;
        let fate = self.faults.change_draw(Change::Write { length: bytes.len() }, path);
        if let Some(length) = fate.length {
            let is_synced = !crate::trace::session_is_active();
            let written = SimulatedFile { bytes: bytes[..length].to_vec(), is_synced };
            match state.files.get_mut(&*place) {
                // The name stays the same file's, whose old bytes are gone from the disk too.
                Some(file) => *file = written,
                None => drop(state.name_set(&self.faults, &place, Some(written))),
            }
        }
        Self::change_end(&mut state, fate)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let _owner = owner_enter(Owner::Harness);
        let mut state = lock(&self.state);
        let (source, target) = (state.entry_follow(from)?, state.entry_follow(to)?);
        if !state.files.contains_key(&*source) && !state.links.contains_key(&*source) {
            return Err(error_not_found(from));
        }
        if source == target {
            return Ok(());
        }
        file_place_check(&state.files, &target)?;
        let fate = self.faults.change_draw(Change::Rename, to);
        if fate.length.is_some() {
            if let Some(link) = state.links.remove(&*source) {
                state.name_set(&self.faults, &target, None);
                state.links.insert(target.into_owned(), link);
            } else {
                let file = state.name_set(&self.faults, &source, None);
                state.links.remove(&*target);
                state.name_set(&self.faults, &target, file);
            }
        }
        Self::change_end(&mut state, fate)
    }

    fn lock(&self, path: &Path) -> io::Result<Box<dyn FileLock + '_>> {
        let _owner = owner_enter(Owner::Harness);
        let held = lock(&self.locks_held);
        let free = self.lock_dropped.wait_while(held, |held| held.contains(path));
        free.unwrap_or_else(PoisonError::into_inner).insert(path.to_path_buf());
        Ok(Box::new(SimulatedLock { files: self, path: path.to_path_buf() }))
    }

    fn write_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write(path, bytes)?;
        self.sync(path, |state, place| state.files.get_mut(place).into_iter().for_each(|file| file.is_synced = true))
    }

    fn directory_sync(&self, directory: &Path) -> io::Result<()> {
        self.sync(directory, |state, place| state.names_unsynced.retain(|name, _| name.parent() != Some(place)))
    }

    fn entries(&self, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let _owner = owner_enter(Owner::Harness);
        let state = lock(&self.state);
        let directory = state.path_follow(path)?;
        if state.files.contains_key(&*directory) {
            return Err(io::Error::new(io::ErrorKind::NotADirectory, format!("{}: not a directory", path.display())));
        }
        let mut entries: Vec<DirectoryEntry> = Vec::new();
        let mut entry_add = |below: &Path, kind| {
            let mut names = below.components().skip(directory.components().count());
            let name = names.next().expect("it lies below the directory");
            // The names are sorted, so those of one entry stand together and only the first joins a path.
            if entries.last().is_none_or(|entry| entry.path.file_name() != Some(name.as_os_str())) {
                let kind = if names.next().is_some() { EntryKind::Directory } else { kind };
                entries.push(DirectoryEntry { path: path.join(name), kind });
            }
        };
        names_below(&state.files, &directory).for_each(|file| entry_add(file, EntryKind::File));
        names_below(&state.links, &directory).for_each(|link| entry_add(link, EntryKind::Symlink));
        self.faults.path_check(path)?;
        if entries.is_empty() {
            return Err(error_not_found(path));
        }
        if crate::trace::session_is_active() {
            self.faults.call_draw(STREAM_LISTINGS, FaultKind::ListError, path)?;
        }
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        entries.dedup_by(|entry, before| entry.path == before.path);
        Ok(entries)
    }

    fn entry_kind(&self, path: &Path) -> Option<EntryKind> {
        let _owner = owner_enter(Owner::Harness);
        let state = lock(&self.state);
        let entry = state.entry_follow(path).ok()?;
        if state.links.contains_key(&*entry) {
            return Some(EntryKind::Symlink);
        }
        if state.files.contains_key(&*entry) {
            return Some(EntryKind::File);
        }
        state.is_directory(&entry).then_some(EntryKind::Directory)
    }

    /// It holds files, directories and links alone.
    fn is_special(&self, _path: &Path) -> bool {
        false
    }

    fn exists(&self, path: &Path) -> bool {
        let _owner = owner_enter(Owner::Harness);
        let state = lock(&self.state);
        state.path_follow(path).is_ok_and(|path| state.files.contains_key(&*path) || state.is_directory(&path))
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let _owner = owner_enter(Owner::Harness);
        let mut state = lock(&self.state);
        let entry = state.entry_follow(path)?;
        if !state.links.contains_key(&*entry) && !state.files.contains_key(&*entry) {
            return Err(error_not_found(path));
        }
        let fate = self.faults.change_draw(Change::Remove, path);
        if fate.length.is_some() && state.links.remove(&*entry).is_none() {
            state.name_set(&self.faults, &entry, None);
        }
        Self::change_end(&mut state, fate)
    }

    fn symlink(&self, target: &Path, link: &Path) -> io::Result<()> {
        let _owner = owner_enter(Owner::Harness);
        let mut state = lock(&self.state);
        let entry = state.entry_follow(link)?;
        if state.files.contains_key(&*entry) || state.links.contains_key(&*entry) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: exists", link.display())));
        }
        file_place_check(&state.files, &entry)?;
        state.links.insert(entry.into_owned(), target.to_path_buf());
        Ok(())
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        let _owner = owner_enter(Owner::Harness);
        let state = lock(&self.state);
        let resolved = state.links_follow(&path_absolute(path)?)?;
        if state.files.contains_key(&resolved) || state.is_directory(&resolved) {
            Ok(resolved)
        } else {
            Err(error_not_found(path))
        }
    }
}

#[derive(Default)]
struct ConsoleState {
    output: Vec<u8>,
    error: Vec<u8>,
    input: Vec<u8>,
    /// How much of `input` has been read.
    input_position: usize,
    /// The first failed write to standard output.
    output_error: Option<String>,
}

/// Captured standard output and error, compared by the test, and the standard input it gives, empty by default. Each
/// write to standard output fails with `ENOSPC` at its faults' rate, drawn from the seed: its bytes are lost, and a
/// later write may go through.
pub struct SimulatedConsole {
    state: Mutex<ConsoleState>,
    faults: Arc<FaultPoints>,
}

impl Default for SimulatedConsole {
    fn default() -> Self {
        Self::with_fault_points(Arc::new(FaultPoints::new(Seed(0), Faults::NONE)))
    }
}

impl SimulatedConsole {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_fault_points(faults: Arc<FaultPoints>) -> Self {
        Self { state: Mutex::default(), faults }
    }

    /// A console whose standard input holds `input`, which a command reading its input, `nya lsp`'s session or `nya
    /// format -`, reads to its end.
    pub fn with_input(input: Vec<u8>) -> Self {
        let console = Self::new();
        lock(&console.state).input = input;
        console
    }

    pub fn output(&self) -> Vec<u8> {
        lock(&self.state).output.clone()
    }

    pub fn error(&self) -> Vec<u8> {
        lock(&self.state).error.clone()
    }
}

impl Console for SimulatedConsole {
    fn output_write(&self, bytes: &[u8]) {
        let mut state = lock(&self.state);
        match self.faults.call_draw(STREAM_OUTPUTS, FaultKind::OutputError, Path::new("")) {
            Ok(()) => state.output.extend_from_slice(bytes),
            Err(error) => drop(state.output_error.get_or_insert(error.to_string())),
        }
    }

    fn error_write(&self, bytes: &[u8]) {
        lock(&self.state).error.extend_from_slice(bytes);
    }

    fn output_is_terminal(&self) -> bool {
        false
    }

    fn input_read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut state = lock(&self.state);
        let rest = &state.input[state.input_position..];
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        state.input_position += count;
        Ok(count)
    }

    fn output_error(&self) -> Option<String> {
        lock(&self.state).output_error.clone()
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
        random.step_next();
        for chunk in bytes.chunks_mut(8) {
            let draw = random.next_u64().to_le_bytes();
            chunk.copy_from_slice(&draw[..chunk.len()]);
        }
    }
}

/// What a scripted program does when it is run.
pub type ProcessScript = dyn Fn(&ProcessCommand) -> io::Result<ProcessOutput> + Send + Sync;

/// Processes that run a script in the place of every program, and none without one; a run is a probe point.
pub struct SimulatedProcesses {
    script: Option<Box<ProcessScript>>,
    faults: Arc<FaultPoints>,
}

impl SimulatedProcesses {
    pub fn new(faults: Arc<FaultPoints>) -> Self {
        Self { script: None, faults }
    }

    pub fn scripted(faults: Arc<FaultPoints>, script: Box<ProcessScript>) -> Self {
        Self { script: Some(script), faults }
    }
}

impl Processes for SimulatedProcesses {
    fn run(&self, command: &ProcessCommand) -> io::Result<ProcessOutput> {
        let Some(script) = &self.script else {
            let message = format!("{}: the simulated platform spawns no process", command.program.display());
            return Err(io::Error::new(io::ErrorKind::Unsupported, message));
        };
        if crate::trace::session_is_active() {
            self.faults.call_draw(STREAM_SPAWNS, FaultKind::SpawnError, &command.program)?;
        }
        script(command)
    }
}

// ---------------------------------------------------------------------------------------------- simulated program

/// Local sockets as in-memory pairs.
pub struct SimulatedLocalSocket {}

impl LocalSocket for SimulatedLocalSocket {
    fn connect(&self, _path: &Path) -> io::Result<Box<dyn LocalStream>> {
        crate::crash::not_supported("P4")
    }
}

/// One step of the simulated program, in the order it runs them. Thread 0, the main thread, runs from the first
/// step.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ProgramStep {
    /// Thread `thread` starts running, as a worker of a `thread.group` or a pool does, R-019.
    ThreadStart { thread: u32 },
    /// Thread `thread` calls `hot.safe_point()`, R-019.
    SafePoint { thread: u32 },
    /// Thread `thread` calls the function of stable symbol `symbol`, R-025, through its slot, R-019.
    Call { thread: u32, symbol: String },
    /// `bytes` are saved over `path` on the platform's files, as an editor saves.
    Save { path: PathBuf, bytes: Vec<u8> },
    /// The program runs on, its virtual time still, until the agent holds a pending patch, so the steps after it
    /// count from the patch's arrival.
    PatchAwait,
    /// Virtual time passes.
    Wait { milliseconds: u64 },
    /// Another process of the user connects to the hot reload agent's socket, presents `presented` where the token
    /// belongs, nothing when empty, and keeps its side open, R-353.
    Intruder { presented: Vec<u8> },
    /// The program exits with `code`, which `nya watch` exits with, R-337.
    Exit { code: u8 },
}

/// What the simulated program saw of a step, in step order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ProgramObservation {
    /// The call of step `step` ran the code of revision `revision`, R-018.
    Called { step: u32, revision: u64 },
    /// The agent's side closed the intruder's connection of step `step`.
    IntruderClosed { step: u32 },
    /// The intruder's connection of step `step` was still open when the program exited.
    IntruderKept { step: u32 },
}

/// The in-memory model of the program behind the hot reload agent link, which `nya watch` and `nya run` run in place
/// of the built program on the simulated platform, COMPILER_SPEC, Deterministic simulation with seeds and faults:
/// it runs its steps against the link and records what it observed, R-018, R-019, R-353. A simulated platform's
/// default program has no steps.
pub struct SimulatedProgram {
    steps: Vec<ProgramStep>,
}

impl SimulatedProgram {
    pub fn new(steps: Vec<ProgramStep>) -> Self {
        Self { steps }
    }

    pub fn steps(&self) -> &[ProgramStep] {
        &self.steps
    }

    /// What the program observed, one entry per `Call` and `Intruder` step.
    pub fn observations(&self) -> Vec<ProgramObservation> {
        crate::crash::not_supported("P4")
    }
}

impl AgentLink for SimulatedProgram {}

/// A dependency a git repository records as a submodule: its checkout under the root, `vendor/<host>/<path>`, the
/// HTTPS remote `.gitmodules` lists for it and the commit the root's head records, R-286, R-291.
pub struct Submodule {
    pub path: PathBuf,
    pub url: String,
    pub commit: [u8; 20],
}

/// Makes `root` on `files` a git repository whose head commit holds the files already under it and records each of
/// `submodules` at its commit, listed in `.gitmodules`, with the submodule's own repository at that commit holding the
/// files already under its path, as a clone with its submodules leaves a pinned project, R-286.
pub fn git_repository_write(_files: &dyn FileSystem, _root: &Path, _submodules: &[Submodule]) -> io::Result<()> {
    crate::not_supported("P5")
}

/// The seeded remote's failure rates, each in draws per thousand at its probe point, COMPILER_SPEC, Failure modes: a
/// host refusing to connect at a resolve or a fetch, and a fetch cut at a seeded byte.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GitFaults {
    pub unreachable_per_mille: u16,
    pub cut_per_mille: u16,
}

impl GitFaults {
    pub const NONE: Self = Self { unreachable_per_mille: 0, cut_per_mille: 0 };

    /// The rates the simulation suites run under.
    pub const STANDARD: Self = Self { unreachable_per_mille: 100, cut_per_mille: 100 };
}

/// A failure the simulated remote gives every request to one host, beside the seeded ones of `GitFaults`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GitFailure {
    /// The host refuses to connect, as offline.
    Unreachable,
    /// The host refuses the login: no credential helper answered, R-286.
    LoginRefused,
}

/// Seeded in-memory repositories: commits, tags and failures drawn from the seed, so a compile fetching git imports
/// replays from it, R-286.
pub struct SimulatedGitRemote {}

impl SimulatedGitRemote {
    /// No repository yet; resolves and fetches fail at `faults`' rates, drawn from `seed`.
    pub fn new(_seed: Seed, _faults: GitFaults) -> Self {
        crate::not_supported("P5")
    }

    /// Adds a commit holding `tree` to the repository at `url`, creating the repository, and returns its id; the
    /// first commit added is the default branch's, `main`.
    pub fn commit_add(&self, _url: &str, _tree: Vec<(Vec<u8>, GitEntry)>) -> GitCommit {
        crate::not_supported("P5")
    }

    /// Points the tag at the commit, moving it where it already names another, as an upstream moving a tag does.
    pub fn tag_set(&self, _url: &str, _tag: &str, _commit: GitCommit) {
        crate::not_supported("P5")
    }

    /// How many fetches reached the remote so far, so a test sees that a command fetched nothing.
    pub fn fetch_count(&self) -> u64 {
        crate::not_supported("P5")
    }

    /// Points the branch at the commit, creating or moving it; `main` is the default branch, R-286.
    pub fn branch_set(&self, _url: &str, _branch: &str, _commit: GitCommit) {
        crate::not_supported("P5")
    }

    /// Answers every request for `from` with the repository at `to`, as an HTTP redirect of a renamed upstream does,
    /// R-291.
    pub fn redirect(&self, _from: &str, _to: &str) {
        crate::not_supported("P5")
    }

    /// Makes the repository at `url` a SHA-256 one, which v1 refuses, R-292.
    pub fn object_format_sha256(&self, _url: &str) {
        crate::not_supported("P5")
    }

    /// Fails every later request to `host` with `failure`, or serves it again with `None`.
    pub fn host_failure(&self, _host: &str, _failure: Option<GitFailure>) {
        crate::not_supported("P5")
    }

    /// Every fetch that reached the remote so far, in order: the URL asked for and the commit.
    pub fn fetches(&self) -> Vec<(String, GitCommit)> {
        crate::not_supported("P5")
    }
}

impl GitRemote for SimulatedGitRemote {
    fn location(&self, _url: &str) -> io::Result<String> {
        crate::not_supported("P5")
    }

    fn resolve(&self, _url: &str, _name: &str) -> io::Result<GitCommit> {
        crate::not_supported("P5")
    }

    fn fetch(&self, _url: &str, _commit: GitCommit) -> io::Result<Vec<(Vec<u8>, GitEntry)>> {
        crate::not_supported("P5")
    }
}

/// The remote of a platform with no network: every host refuses to connect.
pub struct UnreachableGitRemote {}

impl GitRemote for UnreachableGitRemote {
    fn location(&self, url: &str) -> io::Result<String> {
        Err(unreachable_error(url))
    }

    fn resolve(&self, url: &str, _name: &str) -> io::Result<GitCommit> {
        Err(unreachable_error(url))
    }

    fn fetch(&self, url: &str, _commit: GitCommit) -> io::Result<Vec<(Vec<u8>, GitEntry)>> {
        Err(unreachable_error(url))
    }
}

fn unreachable_error(url: &str) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionRefused, format!("{url}: the platform reaches no network"))
}

// ----------------------------------------------------------------------------------------------------------- memory

/// The highest ceiling a simulated run draws, 64 MB: low enough that a run over a few files can meet it.
const MEMORY_CEILING_UNITS_MAX: u64 = 1024;
const MEMORY_CEILING_NONE: u32 = u32::MAX;

/// A machine whose memory ends at the ceiling `faults` drew, if any, and whose units are never zeros.
pub struct SimulatedBudget {
    faults: Arc<FaultPoints>,
}

impl Budget for SimulatedBudget {
    fn units_allowed(&self, wanted: u32, taken: u32) -> bool {
        let ceiling = self.faults.memory_ceiling.load(Ordering::Relaxed);
        ceiling == MEMORY_CEILING_NONE || taken.saturating_add(wanted) <= ceiling || !crate::trace::session_is_active()
    }

    fn units_patterned(&self) -> bool {
        true
    }

    fn refusals_drawn(&self) -> u32 {
        self.faults.memory_ceilings_drawn.load(Ordering::Relaxed)
    }

    fn take_refused(&self) {
        // Without a ceiling the machine itself refused.
        if self.faults.memory_ceiling.load(Ordering::Relaxed) != MEMORY_CEILING_NONE {
            let _error = lock(&self.faults.state).fault_add(FaultKind::MemoryCeiling, Path::new(""));
        }
    }
}

// --------------------------------------------------------------------------------------------------------- platform

const STREAM_READS: usize = 1;
const STREAM_ENTROPY: usize = 2;
const STREAM_OUTPUTS: usize = 3;
const STREAM_CHANGES: usize = 4;
const STREAM_SPAWNS: usize = 5;
const STREAM_MEMORY: usize = 6;
const STREAM_LISTINGS: usize = 7;
const STREAM_COUNT: usize = STREAM_LISTINGS + 1;

/// One `Arc` per trait and the seed; a job and the database each hold a clone. The executor is no field: `cli::run`
/// builds it after parsing its flags. The simulated implementations share the probe points of `faults`, which nothing on
/// a real platform asks. `invariants` holds the run to the laws of its crates at its quiet points.
/// `memory` is that of every run on the platform, and maps nothing before its first take.
#[derive(Clone)]
pub struct Platform {
    pub seed: Seed,
    /// Whether the implementations are the seeded ones, so `cli::run` schedules on the `SimulatedExecutor`.
    pub simulated: bool,
    pub faults: Arc<FaultPoints>,
    pub invariants: Arc<Invariants>,
    pub files: Arc<dyn FileSystem>,
    pub clock: Arc<dyn Clock>,
    pub environment: Arc<dyn Environment>,
    pub console: Arc<dyn Console>,
    pub entropy: Arc<dyn Entropy>,
    pub processes: Arc<dyn Processes>,
    pub sockets: Arc<dyn LocalSocket>,
    /// The link to the agent of the program `nya watch` and `nya run` run.
    pub agent: Arc<dyn AgentLink>,
    pub git: Arc<dyn GitRemote>,
    pub memory: Memory,
}

impl Platform {
    /// The real implementations, seeded from `Entropy` so a run still names its seed.
    pub fn real() -> Self {
        let entropy = RealEntropy {};
        let mut seed = [0; 8];
        entropy.fill(&mut seed);
        let seed = Seed(u64::from_le_bytes(seed));
        Self {
            seed,
            simulated: false,
            faults: Arc::new(FaultPoints::new(seed, Faults::NONE)),
            invariants: Arc::new(Invariants::new(seed, BUILD_ITEM_SHARE)),
            files: Arc::new(RealFileSystem::new()),
            clock: Arc::new(RealClock::new()),
            environment: Arc::new(RealEnvironment::new()),
            console: Arc::new(RealConsole::new()),
            entropy: Arc::new(entropy),
            processes: Arc::new(RealProcesses {}),
            sockets: Arc::new(RealLocalSocket {}),
            agent: Arc::new(RealAgentLink {}),
            git: Arc::new(RealGitRemote {}),
            memory: Memory::new(Box::new(Unlimited)),
        }
    }

    /// The seeded implementations: files in memory with `faults`, virtual time, a fixed environment of one thread and
    /// no variables, a captured console with `faults`, entropy drawn from the seed, processes that refuse to spawn,
    /// sockets in memory, a program of no steps, a network that no host answers on and memory with a seeded ceiling.
    pub fn simulated(seed: Seed, faults: Faults) -> Self {
        let faults = Arc::new(FaultPoints::new(seed, faults));
        Self {
            seed,
            simulated: true,
            invariants: Arc::new(Invariants::new(seed, 1)),
            files: Arc::new(SimulatedFileSystem::with_fault_points(faults.clone())),
            clock: faults.clock.clone(),
            environment: Arc::new(SimulatedEnvironment::new(Vec::new(), Vec::new(), 1)),
            console: Arc::new(SimulatedConsole::with_fault_points(faults.clone())),
            entropy: Arc::new(SimulatedEntropy::new(seed.stream(STREAM_ENTROPY as u64))),
            processes: Arc::new(SimulatedProcesses::new(faults.clone())),
            sockets: Arc::new(SimulatedLocalSocket {}),
            agent: Arc::new(SimulatedProgram::new(Vec::new())),
            git: Arc::new(UnreachableGitRemote {}),
            memory: Memory::new(Box::new(SimulatedBudget { faults: faults.clone() })),
            faults,
        }
    }
}

// ------------------------------------------------------------------------------------------------- hot reload model

/// A save the simulated file system applies once the virtual clock reaches `at_ns`, raising the events an editor's
/// save raises for `nya watch`'s watch.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SimulatedSave {
    pub at_ns: u64,
    pub path: PathBuf,
    pub text: Vec<u8>,
}

/// The in-memory model of a running `debug` program behind the simulated `AgentLink`, COMPILER_SPEC, Deterministic
/// simulation with seeds and faults: thread `n`, in start order from the main thread at 0, reaches `hot.safe_point()`
/// every `safe_point_intervals_ns[n]` of virtual time from a seeded phase, or never where it is `None`, a thread that
/// holds every patch pending, R-019; it calls each of `calls`, stable symbols, R-025, at its first safe point, and it
/// returns `exit_code` from `main` at `exit_at_ns`, which `nya watch` exits with, R-337.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProgramModel {
    pub safe_point_intervals_ns: Vec<Option<u64>>,
    pub calls: Vec<String>,
    pub exit_at_ns: u64,
    pub exit_code: u8,
}

/// Faults on the simulated agent link: a connection presenting no token at a virtual time, R-353, and the link
/// closing at the moment the agent holds the session's `n`-th patch pending, counted from 1, before any safe point
/// can apply it, so the loss is mid-patch by construction; `nya watch` then reconnects.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct AgentFaults {
    pub tokenless_connection_at_ns: Option<u64>,
    pub link_closed_at_pending: Option<u32>,
}

impl Platform {
    /// `Platform::simulated(seed, faults)` with the simulated `AgentLink` to `program` under `agent_faults`, and
    /// `saves` applied to its files as the virtual clock reaches each: the hot reload simulation `nya watch` runs on.
    pub fn simulated_watch(
        _seed: Seed,
        _faults: Faults,
        _program: ProgramModel,
        _agent_faults: AgentFaults,
        _saves: Vec<SimulatedSave>,
    ) -> Self {
        crate::not_supported("P4")
    }
}

// ----------------------------------------------------------------------------------------------------- seeded tests

/// A seeded test: its target and name print in the replay line, `seeds_full` is the fixed budget both modes of
/// `cargo xtask ci` run, `ci_budget` multiplying it at a phase gate.
pub struct SeededTest {
    pub target: &'static str,
    pub name: &'static str,
    pub seeds_full: u64,
}

impl SeededTest {
    /// A seeded test of `seeds_full` seeds.
    pub const fn new(target: &'static str, name: &'static str, seeds_full: u64) -> Self {
        Self { target, name, seeds_full }
    }
}

/// Whether the run is `cargo xtask ci full`, `NYA_CI=full`; unset reads `fast`. Panics on any other value, a
/// misconfigured run.
pub fn ci_full(environment: &dyn Environment) -> bool {
    match environment.variable("NYA_CI").as_deref() {
        None | Some("fast") => false,
        Some("full") => true,
        Some(other) => panic!("NYA_CI is `{other}`, and it is one of fast and full"),
    }
}

/// How many times its fixed budget a seeded test runs, and a fuzz test its input budget, in a phase gate's `cargo xtask
/// ci full`, the long run of PROJECT_SPEC, Development: at least the budgets of the removed nightly mode, R-378's
/// million inputs becoming its ten million.
pub const GATE_SEED_FACTOR: u64 = 100;
pub const GATE_INPUT_FACTOR: u64 = 10;

/// Whether the run is a phase gate's `cargo xtask ci full`: `NYA_CI=full` with `NYA_GATE=1`, which `cargo xtask ci
/// full` exports when `TODO.md`'s header names the current phase as its `gate:`. Panics on a misconfigured `NYA_CI`, as
/// `ci_full` does.
pub fn ci_gate(environment: &dyn Environment) -> bool {
    ci_full(environment) && environment.variable("NYA_GATE").as_deref() == Some("1")
}

/// The directory a fuzz target that keeps a program from one input to the next writes each input to before it runs, one
/// file each, their names in the order they ran: `cargo xtask fuzz` sets it and replays that directory.
pub const FUZZ_INPUTS_VARIABLE: &str = "NYA_FUZZ_INPUTS";

/// A fuzz test's input budget: `full`, its fixed budget in either mode, and `GATE_INPUT_FACTOR` times it at a phase
/// gate.
pub fn ci_budget(full: u64, environment: &dyn Environment) -> u64 {
    if ci_gate(environment) { full.saturating_mul(GATE_INPUT_FACTOR) } else { full }
}

/// The seeds a test runs: `NYA_SEED` alone when set, else those `KEPT_SEEDS` holds for it, then `0..seeds_full` in
/// either mode and `GATE_SEED_FACTOR` times as many at a phase gate, each once. Panics on an `NYA_SEED` that is no decimal
/// or `0x` hexadecimal `u64`.
pub fn seeds_pick(test: &SeededTest, environment: &dyn Environment) -> Vec<Seed> {
    if let Some(text) = environment.variable("NYA_SEED") {
        return vec![seed_parse(text.trim())];
    }
    let factor = if ci_gate(environment) { GATE_SEED_FACTOR } else { 1 };
    seeds_order(KEPT_SEEDS, test, test.seeds_full.saturating_mul(factor))
}

/// The seeds `kept` holds for the test, then those of `0..range` it does not hold.
pub fn seeds_order(kept: &[KeptSeed], test: &SeededTest, range: u64) -> Vec<Seed> {
    let own = kept.iter().filter(|row| row.target == test.target && row.test == test.name);
    let own: Vec<Seed> = own.map(|row| row.seed).collect();
    let others = (0..range).map(Seed).filter(|seed| !own.contains(seed));
    own.iter().copied().chain(others).collect()
}

/// One seed a test failed on, kept in the change that fixed it, by `SeededTest`'s target and name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeptSeed {
    pub target: &'static str,
    pub test: &'static str,
    pub seed: Seed,
    pub found: &'static str,
}

/// The seeds that failed once, which their test runs before its range from then on.
pub const KEPT_SEEDS: &[KeptSeed] = &[KeptSeed {
    target: "simulation",
    test: "session::session_after_a_window_of_faults_equals_a_fresh_database",
    seed: Seed(16),
    found: "the server never asked again for a prelude whose first read found no file",
}];

fn seed_parse(text: &str) -> Seed {
    let parsed = match text.strip_prefix("0x") {
        Some(hexadecimal) => u64::from_str_radix(hexadecimal, 16),
        None => text.parse(),
    };
    match parsed {
        Ok(seed) => Seed(seed),
        Err(error) => panic!("NYA_SEED is `{text}`, no u64: {error}"),
    }
}

/// Panics when a test over the standard faults met none: `failed` counts the reads that failed over its seeds, none
/// when its reads are no fault points. A run of fewer seeds than the budget, a replay, may meet none.
pub fn failed_reads_assert(test: &SeededTest, failed: usize) {
    let seeds = seeds_pick(test, &RealEnvironment::new()).len();
    assert!(seeds < test.seeds_full as usize || failed > 0, "{}: no read failed over {seeds} seeds", test.name);
}

/// A panic payload's message, when it has one, a job's resumed panic among them.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> Option<&str> {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .or_else(|| payload.downcast_ref::<PanicRecord>().map(|record| record.message.as_str()))
}

/// Runs `case` over the picked seeds until more failed than a failure names, and panics with what `SeedFailures::raise`
/// tells of those. A case's own panic is a failure; one without a message, `harness::not_supported`'s among them,
/// passes through unchanged when it is the first failure of the run.
pub fn seeded_run<Case>(test: &SeededTest, mut case: Case)
where
    Case: FnMut(Seed) -> Result<(), String>,
{
    let seeds = seeds_pick(test, &RealEnvironment::new());
    let mut failures = SeedFailures::default();
    let mut judged = 0;
    for &seed in &seeds {
        failures.seed_judge(judged, seed, &mut case);
        judged += 1;
        let is_unsupported = failures.first.as_ref().is_some_and(|first| first.message.is_err());
        if is_unsupported || failures.failed.len() > FAILURE_SEEDS_NAMED_MAX {
            break;
        }
    }
    failures.raise(test, &seeds[..judged]);
}

/// The most cases `seeded_run_parallel` runs at once: a case that builds with clang and runs what it built holds some
/// hundred megabytes, and the gate's `fence` gives everything that runs beside it 16 GB.
pub const SEEDED_WORKERS_MAX: usize = 16;

/// `seeded_run` for cases that take long and share nothing: one job per seed, on as many threads as the machine gives
/// the process, `SEEDED_WORKERS_MAX` at most. It tells the first failure `seeded_run` tells, whichever case ends first,
/// and counts over every seed, since it never stops early.
pub fn seeded_run_parallel<Case>(test: &SeededTest, case: Case)
where
    Case: Fn(Seed) -> Result<(), String> + Send + Sync + 'static,
{
    let seeds = seeds_pick(test, &RealEnvironment::new());
    let threads = RealEnvironment::new().thread_count().min(SEEDED_WORKERS_MAX).min(seeds.len());
    let failures = Arc::new(Mutex::new(SeedFailures::default()));
    let judged = failures.clone();
    let judge = move |(position, seed): (usize, Seed)| {
        let mut own = SeedFailures::default();
        own.seed_judge(position, seed, &case);
        lock(&judged).merge(own);
    };
    let jobs = seeds.iter().copied().enumerate().collect();
    for ended in map(&ThreadExecutor::new(threads), jobs, Arc::new(judge)) {
        ended.unwrap_or_else(|record| panic_resume(record));
    }
    let mut failures = std::mem::take(&mut *lock(&failures));
    failures.failed.sort_unstable();
    failures.raise(test, &seeds);
}

/// Where in the checkout the trace of a seeded test's failed case goes, a file for each test and seed.
pub const TEST_TRACE_DIRECTORY: &str = "out/crash/tests";
/// The last events of each session a failed case's trace holds.
const FAILURE_EVENTS_MAX: usize = 1 << 16;
/// The last log lines a failed case prints.
const FAILURE_LOG_LINES_MAX: usize = 20;
/// The failed seeds a failure names one by one; past them it gives their count alone.
const FAILURE_SEEDS_NAMED_MAX: usize = 64;

/// Why the seed at `position` of the run did not pass, or the payload of a panic without a message,
/// `harness::not_supported`'s among them, and the sessions the case began.
struct SeedFailure {
    position: usize,
    message: Result<String, Box<dyn std::any::Any + Send>>,
    sessions: SessionsWatched,
}

/// The seeds of a test's run that failed, by their positions in it. Only the first keeps its message and the sessions
/// its case began, whose rings are large. The kept seeds run first, so the return of an old failure is what is told.
#[derive(Default)]
struct SeedFailures {
    failed: Vec<usize>,
    first: Option<SeedFailure>,
}

impl SeedFailures {
    fn seed_judge(&mut self, position: usize, seed: Seed, mut case: impl FnMut(Seed) -> Result<(), String>) {
        let caught = || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case(seed)));
        let (ended, sessions) = sessions_watch(caught);
        let message = match ended {
            Ok(Ok(())) => return,
            Ok(Err(message)) => Ok(format!("failed: {message}")),
            Err(payload) => {
                panic_message(payload.as_ref()).map(|message| format!("panicked: {message}")).ok_or(payload)
            }
        };
        self.merge(Self { failed: vec![position], first: Some(SeedFailure { position, message, sessions }) });
    }

    fn merge(&mut self, other: Self) {
        self.failed.extend(other.failed);
        let failures = self.first.take().into_iter().chain(other.first);
        self.first = failures.min_by_key(|failure| failure.position);
    }

    /// Returns when none of the `judged` seeds failed. Else panics with the first one's message, its replay line
    /// `NYA_SEED=<n> cargo test --test <target> <name>`, the build, every failed seed, the case's last log lines and the
    /// path of its trace, written here.
    fn raise(self, test: &SeededTest, judged: &[Seed]) {
        let Some(SeedFailure { position, message, sessions }) = self.first else { return };
        let Seed(seed) = judged[position];
        let message = message.unwrap_or_else(|payload| std::panic::resume_unwind(payload));
        let SeededTest { target, name, .. } = test;
        let build = tested_build_line();
        let traces = sessions.traces(FAILURE_EVENTS_MAX);
        let trace_name = format!("{target}-{}-{seed}.json", name.replace("::", "-"));
        let trace_path = checkout_root().join(TEST_TRACE_DIRECTORY).join(trace_name);
        let write = |json: String| RealFileSystem::new().write(&trace_path, json.as_bytes());
        let trace = match write(traces_chrome_json(&traces, &build, Seed(seed))) {
            Ok(()) if traces.is_empty() => "empty, the case began no trace session".to_owned(),
            Ok(()) => trace_path.display().to_string(),
            Err(error) => format!("{} was not written: {error}", trace_path.display()),
        };
        let (failed_count, run) = (self.failed.len(), judged.len());
        let named = self.failed.iter().take(FAILURE_SEEDS_NAMED_MAX);
        let named: String = named.map(|&position| format!(" {}", judged[position].0)).collect();
        let unnamed = if failed_count > FAILURE_SEEDS_NAMED_MAX { " and more" } else { "" };
        let log = traces.last().map(|last| last.log_lines(FAILURE_LOG_LINES_MAX)).unwrap_or_default();
        let log: String = log.iter().map(|line| format!("\nlog: {line}")).collect();
        panic!(
            "seed {seed} {message}\nNYA_SEED={seed} cargo test --test {target} {name}\nbuild: {build}\n\
             {failed_count} of {run} seeds failed:{named}{unnamed}\ntrace: {trace}{log}"
        )
    }
}

/// The checkout this crate was built in, where its tests run.
fn checkout_root() -> PathBuf {
    let crate_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_directory.ancestors().nth(2).unwrap_or(crate_directory).to_path_buf()
}

/// The build a failed test tells: the commit, `-dirty` behind it when a file differs from it, and the mode. Git is asked
/// at the failure and not at the build, which would build this crate, and with it every other, again after each commit.
fn tested_build_line() -> String {
    let command = ProcessCommand {
        program: PathBuf::from("git"),
        arguments: ["describe", "--always", "--dirty", "--exclude=*", "--abbrev=40"].map(str::to_owned).to_vec(),
        directory: Some(checkout_root()),
        environment: Vec::new(),
    };
    let described = RealProcesses {}.run(&command).ok().filter(|output| output.code == Some(0));
    let commit =
        described.map_or_else(|| "unknown".to_owned(), |output| String::from_utf8_lossy(&output.stdout).into());
    let mode = if cfg!(debug_assertions) { "debug" } else { "release" };
    format!("nya commit {} mode {mode}", commit.trim())
}

/// Whether a wall-time clause runs: only in `cargo xtask ci full` on the reference machine, `NYA_CI=full` with
/// `NYA_REFERENCE=1`, which `cargo xtask ci full` exports once the host's CPU is `[reference_machine]`'s; otherwise it
/// writes `ci: skip <name> wall time` to the console and returns false.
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
    fn a_path_that_fails_fails_alone_and_until_it_is_named_no_more() {
        let platform = Platform::simulated(Seed(0), Faults::NONE);
        for path in ["/a.nl", "/b/c.nl"] {
            platform.files.write(Path::new(path), b"scope x;\n").expect("the simulated file system writes");
        }
        platform.faults.paths_fail(["/a.nl", "/b"].map(PathBuf::from).to_vec());
        let error = platform.files.read(Path::new("/a.nl")).expect_err("the named file fails");
        assert_eq!(error.raw_os_error(), Some(READ_ERROR_CODE));
        let unlisted = platform.files.entries(Path::new("/b")).expect_err("the named directory fails");
        assert_eq!(unlisted.raw_os_error(), Some(READ_ERROR_CODE));
        let not_listed = platform.files.entries(Path::new("/a.nl")).expect_err("a file has no entries");
        assert_eq!(not_listed.kind(), io::ErrorKind::NotADirectory, "it is a file still");
        assert_eq!(platform.files.read(Path::new("/b/c.nl")).expect("another path reads"), b"scope x;\n");
        assert!(platform.files.exists(Path::new("/a.nl")), "a failing path still exists");
        platform.faults.paths_fail(Vec::new());
        assert_eq!(platform.files.read(Path::new("/a.nl")).expect("it reads again"), b"scope x;\n");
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

    /// Gives one of its parts to each read.
    struct Parts<'bytes> {
        parts: std::slice::Iter<'bytes, &'bytes [u8]>,
    }

    impl Read for Parts<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let part = self.parts.next().copied().unwrap_or_default();
            buffer[..part.len()].copy_from_slice(part);
            Ok(part.len())
        }
    }

    /// The streams of a process that has ended.
    fn streams_ended(mark: [u8; END_MARK_BYTES]) -> ProcessStreams {
        let writers = [(); 2].map(|()| io::pipe().expect("a pipe opens").1);
        ProcessStreams { mark, is_marked: AtomicBool::new(true), writers, are_closed: Default::default() }
    }

    /// The mark ends a stream wherever the reads break it, and bytes that only begin like it go through.
    #[test]
    fn a_stream_ends_at_its_mark_alone() {
        let mark: [u8; END_MARK_BYTES] = *b"0123456789abcdef";
        let streams = streams_ended(mark);
        let forwarded = |parts: &[&[u8]]| {
            let pipe = Parts { parts: parts.iter() };
            let (sender, receiver) = sync_channel(parts.len());
            pipe_forward(ProcessStream::Output, pipe, sender, &streams).expect("the parts read");
            receiver.into_iter().flat_map(|chunk: StreamChunk| chunk.bytes).collect::<Vec<u8>>()
        };
        for split in 1..END_MARK_BYTES {
            let (before, after) = mark.split_at(split);
            assert_eq!(forwarded(&[b"text", before, after, b"late"]), b"text", "{split} bytes of the mark first");
            assert_eq!(
                forwarded(&[b"text", before, &mark, b"late"]),
                [b"text", before].concat(),
                "{split} bytes like it"
            );
        }
    }

    /// A process left running that writes faster than the mark finds room does not hold a stream open: once more was
    /// read than a pipe holds, all of the ended process's own bytes were.
    #[test]
    fn a_stream_without_room_for_its_mark_ends() {
        let streams = streams_ended(*b"0123456789abcdef");
        let (sender, receiver) = sync_channel(0);
        let count = std::thread::scope(|scope| {
            scope.spawn(|| pipe_forward(ProcessStream::Output, io::repeat(b'x'), sender, &streams));
            let mut count = 0;
            for chunk in receiver {
                count += chunk.bytes.len();
                // Ends a stream that would not end itself.
                streams.are_closed[0].store(count > 8 << 20, Ordering::Relaxed);
            }
            count
        });
        assert!((1 << 20..2 << 20).contains(&count), "the stream ended after {count} bytes");
    }

    /// Where the machine refuses one of the threads, the call says so at once and the process is dead: one that is
    /// silent, and one that waits for room in either pipe.
    #[cfg(unix)]
    #[test]
    fn a_process_whose_stream_gets_no_thread_is_killed() {
        const REFUSED_STACK_BYTES: usize = 1 << 60;
        for script in ["exec sleep 60", "exec cat /dev/zero", "exec cat /dev/zero >&2"] {
            for refused in 0..3 {
                let (sender, ended) = sync_channel(1);
                let started = Instant::now();
                std::thread::spawn(move || {
                    let mut command = std::process::Command::new("sh");
                    command.args(["-c", script]);
                    let stack_of = |thread| {
                        // By now the program has filled its pipe and the threads before wait.
                        std::thread::sleep(Duration::from_millis(50));
                        if thread == refused { REFUSED_STACK_BYTES } else { STREAM_STACK_BYTES }
                    };
                    let run = StreamedRun {
                        are_own: [false; 2],
                        has_input: true,
                        started: &mut || {},
                        receive: &mut |_, _| true,
                    };
                    let _gone = sender.send(command_stream(command, &stack_of, run).is_err());
                });
                let is_refused = ended.recv_timeout(Duration::from_secs(20));
                assert_eq!(is_refused, Ok(true), "`{script}` without thread {refused}, {:?}", started.elapsed());
            }
        }
    }

    /// A copy that belongs to another group gives that group no more than everyone.
    #[cfg(unix)]
    #[test]
    fn a_copy_in_another_group_is_open_to_no_new_reader() {
        assert_eq!(mode_of_other_group(0o640), 0o600);
        assert_eq!(mode_of_other_group(0o664), 0o644);
        assert_eq!(mode_of_other_group(0o604), 0o600);
        assert_eq!(mode_of_other_group(0o2775), 0o755);
    }
}
