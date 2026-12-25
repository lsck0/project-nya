//! The meter of R-378's gates: how many calls each part of the compiler makes to the allocator, and the most bytes each
//! holds at once.
//!
//! A metered run goes through these steps:
//!
//! 1. `MeterRun::begin` takes a meter and makes the calling thread count into it.
//! 2. `owner_enter` names the part of the compiler that works from here on; what nobody named is `Owner::Unowned`.
//! 3. `owned_capture` and `owned_install` make a job count into its spawner's meter, under its spawner's owner.
//! 4. `CountingAllocator` counts each call and its bytes for the owner of the thread that makes it.
//! 5. `MeterRun::counts` and `MeterRun::bytes_held_peak` read what was counted.
//!
//! The owners are named only in a build with debug assertions, so a release build spends nothing on them, and
//! only `tests/scaling/` and `tests/frontend/` install the allocator.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

macro_rules! owners {
    ($($owner:ident = $name:literal,)*) => {
        /// The part of the compiler an allocator call is counted for.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        pub enum Owner { $($owner),* }

        impl Owner {
            /// Every owner, each at the index of its counts.
            pub const ALL: &[Owner] = &[$(Owner::$owner),*];

            /// The name of its row in `benches/budgets.toml`, `[scaling.<name>]`.
            pub fn name(self) -> &'static str {
                match self { $(Owner::$owner => $name),* }
            }
        }
    };
}

owners! {
    Unowned = "unowned",
    // salsa's own calls, which the designer leaves outside the rule.
    Salsa = "salsa",
    // What `Exemption` lists.
    Exempt = "exempt",
    Harness = "harness",
    Load = "load",
    Syntax = "syntax",
    Names = "names",
    Fold = "fold",
    Expand = "expand",
    Check = "check",
    Constants = "constants",
    Layout = "layout",
    Lower = "lower",
    Codegen = "codegen",
    Link = "link",
    Bind = "bind",
    Driver = "driver",
    LanguageServer = "language_server",
    // Bookkeeping that only a build with debug assertions does.
    Assertion = "assertion",
}

/// What the designer exempts from the rule by name, PROJECT_SPEC, Decisions. Its calls are counted under
/// `Owner::Exempt`, whose row holds those a program of `tests/scaling/` reaches: of the three the messages alone, since
/// its files and processes are simulated. `DirectoryEntries` is the block std makes per entry of a directory it lists,
/// `ProcessArguments` std's copies of a child process's arguments, and `IncomingMessages` what `lsp_server` makes of a
/// message it reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Exemption {
    DirectoryEntries,
    ProcessArguments,
    IncomingMessages,
}

/// The meter a thread counts into, 0 for none, else its index in `METERS` plus one, and the owner it works for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Owned {
    meter: u8,
    owner: Owner,
}

const _: () = assert!(size_of::<Owned>() == 2);

thread_local! {
    // Without a destructor and without lazy setup, so the allocator may read it at any time.
    static OWNED: Cell<Owned> = const { Cell::new(Owned { meter: 0, owner: Owner::Unowned }) };
}

/// Puts the owner before it back when dropped, on an unwind too.
#[must_use]
pub struct OwnerGuard {
    before: Owned,
}

impl Drop for OwnerGuard {
    #[inline]
    fn drop(&mut self) {
        if cfg!(debug_assertions) {
            OWNED.set(self.before);
        }
    }
}

/// Counts the calling thread's calls for `owner` until the guard drops.
#[inline]
pub fn owner_enter(owner: Owner) -> OwnerGuard {
    let before = owned_capture();
    owned_install(Owned { owner, ..before })
}

/// Counts what a dated decision exempts apart from its caller, until the guard drops.
#[inline]
pub fn exempt_enter(_exemption: Exemption) -> OwnerGuard {
    owner_enter(Owner::Exempt)
}

/// The meter and the owner of the calling thread, for a job it spawns.
#[inline]
pub fn owned_capture() -> Owned {
    if cfg!(debug_assertions) { OWNED.get() } else { Owned { meter: 0, owner: Owner::Unowned } }
}

/// Makes the calling thread count as `owned` says until the guard drops.
#[inline]
pub fn owned_install(owned: Owned) -> OwnerGuard {
    let before = owned_capture();
    if cfg!(debug_assertions) {
        OWNED.set(owned);
    }
    OwnerGuard { before }
}

/// The owner the calling thread's calls count for.
pub fn owner_current() -> Owner {
    owned_capture().owner
}

// ----------------------------------------------------------------------------------------------------------- meters

const OWNER_COUNT: usize = Owner::ALL.len();
/// The runs that may be metered at once, one per test thread.
const METER_COUNT: usize = 255;

/// `bytes_held` of an owner is below 0 once it frees more than it took, what another owner took among it.
struct Meter {
    taken: AtomicBool,
    calls: [AtomicU64; OWNER_COUNT],
    bytes_held: [AtomicI64; OWNER_COUNT],
    bytes_held_peak: [AtomicI64; OWNER_COUNT],
}

static METERS: [Meter; METER_COUNT] = [const {
    Meter {
        taken: AtomicBool::new(false),
        calls: [const { AtomicU64::new(0) }; OWNER_COUNT],
        bytes_held: [const { AtomicI64::new(0) }; OWNER_COUNT],
        bytes_held_peak: [const { AtomicI64::new(0) }; OWNER_COUNT],
    }
}; METER_COUNT];

/// The allocator calls counted for each owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counts([u64; OWNER_COUNT]);

impl Counts {
    pub fn owner_calls(&self, owner: Owner) -> u64 {
        self.0[owner as usize]
    }
}

/// A metered run of the calling thread and of every job spawned under it, until it drops.
pub struct MeterRun {
    meter: &'static Meter,
    _counting: OwnerGuard,
}

impl MeterRun {
    /// Counts from 0. Panics when `METER_COUNT` runs are metered already.
    pub fn begin() -> Self {
        let free = METERS.iter().position(|meter| !meter.taken.swap(true, Ordering::Acquire));
        let Some(index) = free else { panic!("{METER_COUNT} runs are metered at once") };
        let meter = &METERS[index];
        meter.calls.iter().for_each(|calls| calls.store(0, Ordering::Relaxed));
        for bytes in meter.bytes_held.iter().chain(&meter.bytes_held_peak) {
            bytes.store(0, Ordering::Relaxed);
        }
        let meter_number = u8::try_from(index + 1).expect("`METER_COUNT` is a byte's");
        let counting = owned_install(Owned { meter: meter_number, owner: Owner::Unowned });
        Self { meter, _counting: counting }
    }

    /// The calls so far. Those of a job are in it once the executor's `run` returned.
    pub fn counts(&self) -> Counts {
        Counts(std::array::from_fn(|index| self.meter.calls[index].load(Ordering::Relaxed)))
    }

    /// The most bytes that the run's threads held at once for `owner`, of what they took and freed under it.
    pub fn bytes_held_peak(&self, owner: Owner) -> u64 {
        self.meter.bytes_held_peak[owner as usize].load(Ordering::Relaxed) as u64
    }
}

impl Drop for MeterRun {
    fn drop(&mut self) {
        self.meter.taken.store(false, Ordering::Release);
    }
}

/// The meter of the calling thread and its owner's index there.
fn thread_meter() -> Option<(&'static Meter, usize)> {
    let owned = OWNED.get();
    let index = usize::from(owned.meter).checked_sub(1)?;
    Some((&METERS[index], owned.owner as usize))
}

/// Counts a call that gives memory, and that its owner holds `bytes` more.
fn call_count(bytes: i64) {
    if let Some((meter, owner)) = thread_meter() {
        meter.calls[owner].fetch_add(1, Ordering::Relaxed);
        bytes_count(meter, owner, bytes);
    }
}

fn bytes_count(meter: &Meter, owner: usize, bytes: i64) {
    let held = meter.bytes_held[owner].fetch_add(bytes, Ordering::Relaxed) + bytes;
    meter.bytes_held_peak[owner].fetch_max(held, Ordering::Relaxed);
}

// -------------------------------------------------------------------------------------------------------- allocator

/// The allocator `Inner`, each call that gives memory counted; a `realloc` is one, since a vector that doubles grows.
pub struct CountingAllocator<Inner>(pub Inner);

// SAFETY: every method hands its arguments to `Inner`'s as they came and returns what that gave, so what `GlobalAlloc`
// asks holds as it does for `Inner`. `call_count` neither allocates nor unwinds: it reads a thread-local cell that has
// no destructor and adds to a static, as `bytes_count` does.
unsafe impl<Inner> GlobalAlloc for CountingAllocator<Inner>
where
    Inner: GlobalAlloc,
{
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        call_count(layout.size() as i64);
        // SAFETY: the caller's promise about `layout`.
        unsafe { self.0.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        call_count(layout.size() as i64);
        // SAFETY: the caller's promise about `layout`.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        call_count(size as i64 - layout.size() as i64);
        // SAFETY: the caller's promise about `block`, `layout` and `size`.
        unsafe { self.0.realloc(block, layout, size) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if let Some((meter, owner)) = thread_meter() {
            bytes_count(meter, owner, -(layout.size() as i64));
        }
        // SAFETY: the caller's promise about `block` and `layout`.
        unsafe { self.0.dealloc(block, layout) }
    }
}
