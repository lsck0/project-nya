//! The compiler's own memory, COMPILER_SPEC, Interned ids and arenas: address space reserved in blocks of 1 GB and
//! handed out in units of 64 KiB. What holds a part of it is one of four types, one for each lifetime:
//!
//! 1. `Memory::take` finds the lowest free run of units, `units_run_take`, and maps another reservation when there is
//!    none, `reservation_map`. It gives a `Span`, whose `Drop` gives the units back, `Reservation::run_give_back`.
//! 2. `scratch_with` and `Scratch::scope` open a scope of the thread's scratch, `scope_run`. A `Column` takes its rows
//!    from the scope, `ScratchCell::bytes_take`, and the scope's end frees them, `ScratchCell::scope_end`. The end of
//!    the outermost scope adds what the thread did to its memory's counts, `ScratchCell::outermost_scope_end`.
//! 3. `KeptStore::append` copies the columns of an answer into one block, `block_take`, and gives its handle, `Rows`.
//!    The last handle frees the block, `block_free`, and the last block its unit.
//! 4. An `OwnedColumn` has units of its own as long as it lives.
//!
//! No type of these four shows a caller a byte that was not written. After a reservation is mapped, nothing here calls
//! the allocator. A refusal by the machine or by the `Budget` unwinds with `OutOfMemory` as the panic's payload.
//!
//! Every `unsafe` block names the claim that makes it sound:
//!
//! - **One owner.** Units belong to one `Span`: `Memory` marks them under its lock, a `Span` cannot be cloned, and it
//!   holds the `Memory` whose reservation it lies in.
//! - **Scopes nest.** A scratch address is used for `'scratch` alone. A scope is a call of a closure that is generic
//!   over the lifetime, so nothing of it leaves it, scopes end in reverse order, and what is written to an outer scope
//!   while an inner one is open raises the floor below which no inner scope resets. A `ScratchCell` stays on its
//!   thread.
//! - **Written first.** A column's length covers only rows that were written.
//! - **Never written again.** A block of `Rows` is written before its handle exists and only read after. Its column
//!   types are the handle's, since `ColumnTypes` is sealed and `append` alone makes a handle.
//! - **Last one out.** A block is freed by its last handle and a kept unit by its last block: each count falls with
//!   `Release`, and an `Acquire` fence stands before the return. A unit a lane still appends to holds one count more.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::panic::panic_any;
use std::ptr::{self, NonNull};
use std::slice;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Every span starts at a multiple of it.
pub const UNIT_BYTES: usize = 64 << 10;
/// What is mapped at once, 16,384 units.
pub const RESERVATION_BYTES: usize = 1 << 30;
/// A refused reservation is asked for again at half its size, down to this.
pub const RESERVATION_BYTES_MIN: usize = 64 << 20;
/// A take above it gets a mapping of its own.
pub const SHARED_TAKE_BYTES_MAX: usize = 256 << 20;
const RESERVATIONS_MAX: usize = 256;

/// The strictest alignment a row may have.
const ROW_ALIGN_MAX: usize = 16;
/// The first line of a unit, `Budget::units_patterned`.
const LINE_BYTES: usize = 64;
const PATTERN: u8 = 0xa5;

fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------------------------------------------ the operating system

/// The three calls of the operating system: `map` gives zeros at a multiple of `UNIT_BYTES`, `unmap` ends a mapping,
/// and `give_back` returns pages that read as zeros afterwards.
#[cfg(not(all(test, miri)))]
pub(crate) mod pages {
    use super::{NonNull, UNIT_BYTES, ptr};
    use std::ffi::c_int;

    const _: () = assert!(cfg!(all(target_os = "linux", target_pointer_width = "64")), "a new host brings its mapping");

    const PROT_READ_WRITE: c_int = 0x1 | 0x2;
    const MAP_PRIVATE_ANONYMOUS_NORESERVE: c_int = 0x02 | 0x20 | 0x4000;
    const MADV_DONTNEED: c_int = 4;

    unsafe extern "C" {
        fn mmap(start: *mut u8, bytes: usize, access: c_int, flags: c_int, file: c_int, offset: i64) -> *mut u8;
        fn munmap(start: *mut u8, bytes: usize) -> c_int;
        fn madvise(start: *mut u8, bytes: usize, advice: c_int) -> c_int;
    }

    /// One unit more is mapped, and what lies before and after the first multiple of a unit is unmapped.
    pub fn map(bytes: usize) -> Option<NonNull<u8>> {
        let mapped_bytes = bytes.checked_add(UNIT_BYTES)?;
        // SAFETY: an anonymous mapping at an address of the system's choice touches no memory that exists.
        let mapped =
            unsafe { mmap(ptr::null_mut(), mapped_bytes, PROT_READ_WRITE, MAP_PRIVATE_ANONYMOUS_NORESERVE, -1, 0) };
        if mapped.addr() == usize::MAX {
            return None;
        }
        let before = mapped.addr().next_multiple_of(UNIT_BYTES) - mapped.addr();
        let start = mapped.wrapping_add(before);
        // SAFETY: both ranges are whole pages of the mapping just made, outside the part that is returned.
        unsafe {
            unmap(mapped, before);
            unmap(start.wrapping_add(bytes), UNIT_BYTES - before);
        }
        NonNull::new(start)
    }

    /// # Safety
    /// The range is whole pages of a mapping of `map` that nothing uses any more.
    pub unsafe fn unmap(start: *mut u8, bytes: usize) {
        // SAFETY: the caller's promise. Refused, as for no bytes, it leaves the pages mapped and unused.
        let _refused = unsafe { munmap(start, bytes) };
    }

    /// # Safety
    /// The range is whole units of a mapping of `map` that nobody owns.
    pub unsafe fn give_back(start: *mut u8, bytes: usize) {
        // SAFETY: the caller's promise. Refused, it leaves the pages as they are, which is allowed: units come dirty.
        let _refused = unsafe { madvise(start, bytes, MADV_DONTNEED) };
    }
}

/// The same three over the allocator, for the tests under Miri, which runs no such call of the operating system.
#[cfg(all(test, miri))]
pub(crate) mod pages {
    use super::{NonNull, UNIT_BYTES};
    use std::alloc::{Layout, alloc_zeroed, dealloc};

    fn layout(bytes: usize) -> Layout {
        Layout::from_size_align(bytes, UNIT_BYTES).expect("a mapping is a layout")
    }

    pub fn map(bytes: usize) -> Option<NonNull<u8>> {
        // SAFETY: a mapping has at least one unit.
        NonNull::new(unsafe { alloc_zeroed(layout(bytes)) })
    }

    /// # Safety
    /// `start` and `bytes` are a mapping of `map` that nothing uses any more.
    pub unsafe fn unmap(start: *mut u8, bytes: usize) {
        // SAFETY: the caller's promise.
        unsafe { dealloc(start, layout(bytes)) }
    }

    /// # Safety
    /// The range is whole units of a mapping of `map` that nobody owns.
    pub unsafe fn give_back(start: *mut u8, bytes: usize) {
        // SAFETY: the caller's promise.
        unsafe { start.write_bytes(0, bytes) }
    }
}

// --------------------------------------------------------------------------------------- the reservation and its units

/// Asked before each mapping and each take: it may count and refuse, and refuses nothing unless it says so. It is asked
/// under the memory's lock, so its answers must not allocate, panic or take memory.
pub trait Budget: Send + Sync {
    fn mapping_allowed(&self, _bytes: usize) -> bool {
        true
    }
    fn units_allowed(&self, _wanted: u32, _taken: u32) -> bool {
        true
    }
    /// Whether the first line of every unit is filled with a pattern at its take, as a simulation does, so that code
    /// that expects zeros fails at once.
    fn units_patterned(&self) -> bool {
        false
    }
    /// Told of each take that was refused, outside the memory's lock.
    fn take_refused(&self) {}
    /// How often it drew what it refuses. Once that has changed, a thread gives back what it kept of its scratch and
    /// asks for it again. It meets the refusals a new memory would if no other thread holds units, which
    /// `units_allowed` is told of: a command draws anew before its executor starts, and a test on one thread.
    fn refusals_drawn(&self) -> u32 {
        0
    }
}

/// The budget of a real run: the machine alone refuses.
pub struct Unlimited;

impl Budget for Unlimited {}

/// The machine, the `Budget` or a full table of reservations refused memory: the payload a take unwinds with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutOfMemory {
    pub wanted_bytes: usize,
    pub taken_bytes: usize,
}

impl fmt::Display for OutOfMemory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { wanted_bytes, taken_bytes } = self;
        write!(formatter, "no memory for {wanted_bytes} bytes beside the {taken_bytes} bytes held")
    }
}

impl std::error::Error for OutOfMemory {}

/// What a `Memory` has mapped and handed out, on all threads together. `units_taken` counts the units of every span,
/// `units_apart` those among them with a mapping of their own, and `owned_growths` how often an `OwnedColumn` asked for
/// more units than it was made with, the most by one column being `owned_growths_max`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MemoryCounts {
    pub reservations: u32,
    pub units_taken: u32,
    pub units_apart: u32,
    pub units_peak: u32,
    pub owned_growths: u64,
    pub owned_growths_max: u32,
    pub scratch: ScratchCounts,
}

/// What the scratch of a memory's threads did in the outermost scopes that have ended: the most bytes one thread had in
/// use, the spans taken beside the first of a thread, and how often columns asked for more room than they were made
/// with, the most by one column being `growths_max`. A stage that sizes its scratch and columns from its input has only
/// the first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ScratchCounts {
    pub peak_bytes: usize,
    pub further_spans: u64,
    pub growths: u64,
    pub growths_max: u32,
}

impl ScratchCounts {
    const NONE: Self = Self { peak_bytes: 0, further_spans: 0, growths: 0, growths_max: 0 };

    fn add(&mut self, counts: Self) {
        self.peak_bytes = self.peak_bytes.max(counts.peak_bytes);
        self.further_spans += counts.further_spans;
        self.growths += counts.growths;
        self.growths_max = self.growths_max.max(counts.growths_max);
    }
}

/// What the live invariants of a memory read. Of the units in its reservations, `units_flagged` are flagged as taken,
/// and `units_unfound` lie free where no take looks. `scopes_open` counts the calling thread's scopes of scratch.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MemoryAccount {
    pub units_taken: u32,
    pub units_apart: u32,
    pub units_flagged: u32,
    pub units_unfound: u32,
    pub scopes_open: u32,
}

/// The reservations of one platform. A clone is the same memory. It ends with its last clone, span and kept answer.
#[derive(Clone)]
pub struct Memory {
    shared: Arc<MemoryShared>,
}

const _: () = assert!(size_of::<Memory>() == 8);

struct MemoryShared {
    budget: Box<dyn Budget>,
    state: Mutex<MemoryState>,
}

/// The first `counts.reservations` of `reservations` are mapped.
struct MemoryState {
    reservations: [Reservation; RESERVATIONS_MAX],
    counts: MemoryCounts,
}

/// One mapping. Its first unit holds a flag for each unit, set while it is taken, and is never handed out.
/// No unit below `first_free` is free, and none from `never_used_from` on was ever handed out.
#[derive(Clone, Copy)]
struct Reservation {
    start: *mut u8,
    units: u32,
    first_free: u32,
    never_used_from: u32,
}

const _: () = assert!(size_of::<Reservation>() == 24);

// SAFETY: one owner: `start` is the mapping's address, which the state owns and uses under its lock alone.
unsafe impl Send for Reservation {}

/// Raw units that one owner has alone, dirty as their last owner left them. `Drop` gives them back.
pub struct Span {
    memory: Memory,
    start: NonNull<u8>,
    units: u32,
}

const _: () = assert!(size_of::<Span>() == 24);

// SAFETY: one owner: the units may be used and given back from any thread, `Memory` being `Sync`. A shared `Span` gives
// its address and size alone.
unsafe impl Send for Span {}
// SAFETY: as above.
unsafe impl Sync for Span {}

impl Memory {
    /// Maps nothing yet.
    pub fn new(budget: Box<dyn Budget>) -> Self {
        let none = Reservation { start: ptr::null_mut(), units: 0, first_free: 0, never_used_from: 0 };
        let state = MemoryState { reservations: [none; RESERVATIONS_MAX], counts: MemoryCounts::default() };
        Self { shared: Arc::new(MemoryShared { budget, state: Mutex::new(state) }) }
    }

    /// The lowest free run of `units`, at least one. Unwinds with `OutOfMemory`.
    pub fn take(&self, units: u32) -> Span {
        self.try_take(units).unwrap_or_else(|refusal| panic_any(refusal))
    }

    /// `take` where unwinding is not allowed, as in a callback of C++.
    pub fn try_take(&self, units: u32) -> Result<Span, OutOfMemory> {
        self.span_take(units.max(1), units as usize * UNIT_BYTES > SHARED_TAKE_BYTES_MAX)
    }

    /// A mapping of its own, whatever its size, unmapped when the span drops. Unwinds with `OutOfMemory`.
    pub fn take_apart(&self, bytes: usize) -> Span {
        let span = self.span_take(units_holding(bytes), true).unwrap_or_else(|refusal| panic_any(refusal));
        assert!(span.bytes() >= bytes, "a span holds what is asked");
        span
    }

    /// `units` in a mapping of their own, if `is_apart`, or in a reservation.
    fn span_take(&self, units: u32, is_apart: bool) -> Result<Span, OutOfMemory> {
        let budget = self.shared.budget.as_ref();
        let start = self.run_find(units, is_apart).inspect_err(|_| budget.take_refused())?;
        let span = Span { memory: self.clone(), start, units };
        if budget.units_patterned() {
            for unit in 0..units as usize {
                // SAFETY: one owner: the units are `span`'s, and a line lies inside its unit.
                unsafe { start.as_ptr().add(unit * UNIT_BYTES).write_bytes(PATTERN, LINE_BYTES) };
            }
        }
        Ok(span)
    }

    /// Finds a free run of `units` and counts it as taken.
    fn run_find(&self, units: u32, is_apart: bool) -> Result<NonNull<u8>, OutOfMemory> {
        let budget = self.shared.budget.as_ref();
        let mut state = lock(&self.shared.state);
        let taken = state.counts.units_taken;
        let wanted_bytes = units as usize * UNIT_BYTES;
        let refusal = OutOfMemory { wanted_bytes, taken_bytes: taken as usize * UNIT_BYTES };
        let taken_after = taken.checked_add(units).ok_or(refusal)?;
        if !budget.units_allowed(units, taken) {
            return Err(refusal);
        }
        let start = if !is_apart {
            units_run_take(&mut state, units, budget)
        } else if budget.mapping_allowed(wanted_bytes) {
            pages::map(wanted_bytes)
        } else {
            None
        };
        let start = start.ok_or(refusal)?;
        state.counts.units_taken = taken_after;
        state.counts.units_apart += if is_apart { units } else { 0 };
        state.counts.units_peak = state.counts.units_peak.max(taken_after);
        Ok(start)
    }

    /// Gives the pages of free units back to the machine but for the lowest `keep_bytes` of them, for a server that
    /// idles.
    pub fn free_pages_return(&self, keep_bytes: usize) {
        let mut state = lock(&self.shared.state);
        let mut keep_units = keep_bytes / UNIT_BYTES;
        for reservation in state.mapped() {
            keep_units = reservation.free_pages_return(keep_units);
        }
    }

    pub fn counts(&self) -> MemoryCounts {
        lock(&self.shared.state).counts
    }

    /// Counts one more growth of an owned column that has now asked for `column_growths`.
    fn owned_growth_count(&self, column_growths: u32) {
        let counts = &mut lock(&self.shared.state).counts;
        counts.owned_growths += 1;
        counts.owned_growths_max = counts.owned_growths_max.max(column_growths);
    }

    /// Counts the flags of its reservations beside what its spans took, all at one moment. It reads a byte for each
    /// unit that was ever handed out.
    pub fn account(&self) -> MemoryAccount {
        let scopes_open = SCRATCH.with(|cell| cell.depth.get());
        let mut state = lock(&self.shared.state);
        let MemoryCounts { units_taken, units_apart, .. } = state.counts;
        let mut account = MemoryAccount { units_taken, units_apart, scopes_open, ..MemoryAccount::default() };
        for reservation in state.mapped() {
            reservation.account_add(&mut account);
        }
        account
    }
}

impl MemoryState {
    fn mapped(&mut self) -> &mut [Reservation] {
        &mut self.reservations[..self.counts.reservations as usize]
    }
}

/// A free run in the first reservation that has one, or in one mapped for it.
fn units_run_take(state: &mut MemoryState, units: u32, budget: &dyn Budget) -> Option<NonNull<u8>> {
    if let Some(start) = state.mapped().iter_mut().find_map(|reservation| reservation.run_take(units)) {
        return Some(start);
    }
    let next = state.reservations.get_mut(state.counts.reservations as usize)?;
    *next = reservation_map(units, budget)?;
    state.counts.reservations += 1;
    next.run_take(units)
}

/// Maps 1 GB, or the largest half of it down to 64 MiB that is not refused and holds a run of `units`.
fn reservation_map(units: u32, budget: &dyn Budget) -> Option<Reservation> {
    let bytes_needed = RESERVATION_BYTES_MIN.max((units as usize + 1) * UNIT_BYTES);
    let mut bytes = RESERVATION_BYTES;
    while bytes >= bytes_needed {
        let start = if budget.mapping_allowed(bytes) { pages::map(bytes) } else { None };
        if let Some(start) = start {
            let units = unit_count(bytes / UNIT_BYTES);
            let mut mapped = Reservation { start: start.as_ptr(), units, first_free: 1, never_used_from: 1 };
            mapped.taken_flags()[0] = true;
            return Some(mapped);
        }
        bytes /= 2;
    }
    None
}

/// The units that hold `bytes`, at least one. What more than `u32::MAX` units would hold is asked for as that many, 256
/// TiB, which no machine gives.
fn units_holding(bytes: usize) -> u32 {
    u32::try_from(bytes.max(1).div_ceil(UNIT_BYTES)).unwrap_or(u32::MAX)
}

#[inline]
fn unit_count(units: usize) -> u32 {
    u32::try_from(units).expect("a mapping has at most u32::MAX units")
}

impl Reservation {
    fn taken_flags(&mut self) -> &mut [bool] {
        // SAFETY: one owner: the flags lie in the first unit, which no span covers, and the state's lock, which `&mut
        // self` stands for, keeps every other use away. A mapping starts as zeros, each a `false`, and a unit has more
        // bytes than a reservation units.
        unsafe { slice::from_raw_parts_mut(self.start.cast(), self.units as usize) }
    }

    fn unit_start(&self, unit: usize) -> *mut u8 {
        self.start.wrapping_add(unit * UNIT_BYTES)
    }

    /// Marks the lowest free run of `units` as taken.
    fn run_take(&mut self, units: u32) -> Option<NonNull<u8>> {
        let mut run_start = self.first_free as usize;
        let flags = self.taken_flags();
        run_start += flags[run_start..].iter().position(|taken| !taken)?;
        let first_free = run_start;
        let run_end = loop {
            let run_end = run_start + units as usize;
            let run = flags.get_mut(run_start..run_end)?;
            match run.iter().rposition(|taken| *taken) {
                Some(taken) => run_start += taken + 1,
                None => {
                    run.fill(true);
                    break run_end;
                }
            }
        };
        self.first_free = unit_count(if run_start == first_free { run_end } else { first_free });
        self.never_used_from = self.never_used_from.max(unit_count(run_end));
        NonNull::new(self.unit_start(run_start))
    }

    /// Whether the run of `units` at `start` was this reservation's, which then has it back.
    fn run_give_back(&mut self, start: NonNull<u8>, units: u32) -> bool {
        let offset = start.addr().get().wrapping_sub(self.start.addr());
        let run_start = offset / UNIT_BYTES;
        let Some(run) = self.taken_flags().get_mut(run_start..run_start + units as usize) else { return false };
        run.fill(false);
        self.first_free = self.first_free.min(unit_count(run_start));
        true
    }

    fn account_add(&mut self, account: &mut MemoryAccount) {
        let (first_free, used_end) = (self.first_free as usize, self.never_used_from as usize);
        // The first unit holds the flags and is no span's.
        let used_flags = &self.taken_flags()[1..used_end];
        let (flags_before, flags_after) = used_flags.split_at(first_free - 1);
        let taken_before = flags_count(flags_before);
        account.units_flagged += taken_before + flags_count(flags_after);
        account.units_unfound += self.first_free - 1 - taken_before;
    }

    /// Returns the pages of its free units but for the first `keep_units`, and how many are left to keep.
    fn free_pages_return(&mut self, mut keep_units: usize) -> usize {
        let used_end = self.never_used_from as usize;
        let reservation = *self;
        let mut run_start = 0;
        for run in self.taken_flags()[..used_end].chunk_by(|unit, next| unit == next) {
            if !run[0] {
                let kept = keep_units.min(run.len());
                keep_units -= kept;
                // SAFETY: one owner: the units are free, and stay so while the lock is held.
                unsafe { pages::give_back(reservation.unit_start(run_start + kept), (run.len() - kept) * UNIT_BYTES) };
            }
            run_start += run.len();
        }
        keep_units
    }
}

fn flags_count(flags: &[bool]) -> u32 {
    flags.iter().map(|flag| u32::from(*flag)).sum()
}

impl Span {
    /// The first of `bytes` bytes, at a multiple of `UNIT_BYTES`.
    pub fn start(&self) -> NonNull<u8> {
        self.start
    }

    pub fn bytes(&self) -> usize {
        self.units as usize * UNIT_BYTES
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if cfg!(test) {
            // The largest spans are filled in part, since the fill touches every page.
            let filled_bytes = self.bytes().min(RESERVATION_BYTES_MIN);
            // SAFETY: one owner: the units are still the span's.
            unsafe { self.start.as_ptr().write_bytes(PATTERN, filled_bytes) };
        }
        let mut state = lock(&self.memory.shared.state);
        state.counts.units_taken -= self.units;
        let (start, units) = (self.start, self.units);
        let was_shared = state.mapped().iter_mut().any(|reservation| reservation.run_give_back(start, units));
        state.counts.units_apart -= if was_shared { 0 } else { self.units };
        drop(state);
        if !was_shared {
            // SAFETY: one owner: a span outside every reservation is a mapping of its own.
            unsafe { pages::unmap(self.start.as_ptr(), self.bytes()) };
        }
    }
}

impl Drop for MemoryShared {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        for reservation in state.mapped() {
            // SAFETY: one owner: every span holds this memory, so none is left.
            unsafe { pages::unmap(reservation.start, reservation.units as usize * UNIT_BYTES) };
        }
    }
}

// --------------------------------------------------------------------------------------------------- a thread's memory

thread_local! {
    static CURRENT: RefCell<Option<Memory>> = const { RefCell::new(None) };
    static CURRENT_GUARDS: Cell<u32> = const { Cell::new(0) };
    static WORKER_INDEX: Cell<u32> = const { Cell::new(0) };
}

/// The memory of the platform the thread works for, or for a thread without one, such as a unit test's, the process's.
pub fn current() -> Memory {
    current_if_entered().unwrap_or_else(|| process_memory().clone())
}

/// What `current_replace` installed on this thread, as a job takes it from the thread that spawns it.
pub fn current_if_entered() -> Option<Memory> {
    CURRENT.with_borrow(Clone::clone)
}

fn process_memory() -> &'static Memory {
    static PROCESS: OnceLock<Memory> = OnceLock::new();
    PROCESS.get_or_init(|| Memory::new(Box::new(Unlimited)))
}

/// Makes `memory` the thread's `current` one until the guard drops; no guard when it is that already, as for a job on
/// the thread that spawned it. Guards are dropped in reverse order.
pub fn current_replace(memory: Option<&Memory>) -> Option<CurrentGuard> {
    let shared_of = |memory: &Memory| Arc::as_ptr(&memory.shared);
    let current = CURRENT.with_borrow(|current| current.as_ref().map(shared_of));
    if current == memory.map(shared_of) {
        return None;
    }
    let guards = CURRENT_GUARDS.get() + 1;
    CURRENT_GUARDS.set(guards);
    Some(CurrentGuard { previous: CURRENT.replace(memory.cloned()), guards, _on_this_thread: PhantomData })
}

/// Restores, when dropped, the memory the thread had before `current_replace`. `guards` counts it and those of the
/// thread that were there before it. One dropped before a later one restores it as well, for whoever goes on with the
/// thread, and then panics, and the later one restores nothing.
pub struct CurrentGuard {
    previous: Option<Memory>,
    guards: u32,
    _on_this_thread: PhantomData<*const ()>,
}

impl Drop for CurrentGuard {
    fn drop(&mut self) {
        let guards = CURRENT_GUARDS.get();
        if guards < self.guards {
            return;
        }
        CURRENT_GUARDS.set(self.guards - 1);
        let _entered = CURRENT.replace(self.previous.take());
        // A thread that unwinds already reports its first panic, and a second one here would end the process.
        assert!(guards == self.guards || std::thread::panicking(), "the memory entered last is left first");
    }
}

/// The thread's number among the workers of its executor, from 1; 0 for a thread that is none.
pub fn worker_index() -> u32 {
    WORKER_INDEX.get()
}

/// Called once by each worker of an executor as it starts.
pub fn worker_index_set(index: u32) {
    WORKER_INDEX.set(index);
}

// ------------------------------------------------------------------------------------------------------------- scratch

/// The first span of a thread's scratch, 1 MiB.
const SCRATCH_UNITS_FIRST: u32 = 16;
/// Each further span is at least twice the one before, so these hold at least 16 TiB, more than a machine has.
const SCRATCH_SPANS_MAX: usize = 24;

/// What the end of a scope leaves alone, since a scope outside it was written to while it was open: nothing before
/// `position` is freed, and `depth` is the outermost scope written to.
#[derive(Clone, Copy)]
struct Floor {
    position: usize,
    depth: u32,
}

impl Floor {
    const NONE: Self = Self { position: 0, depth: u32::MAX };
}

/// A thread's bump arena over its spans. A position counts the bytes of the spans before the current one too, so that
/// positions of different spans compare.
///
/// `top` is the first free byte, in the current span, which goes from `start`, at the position `bytes_before`, to `end`
/// and is number `span` of the thread's `spans`, which stand first in the table. `depth` counts the scopes open on
/// the thread. `floor` is the innermost one's, which its `ScopeGuard` changes back to that of the scope outside.
/// `refusals_drawn` is the budget's as the first span was taken, and `peak_bytes` the most in use since then. `counts`
/// is what the open scopes did, which the outermost one's end adds to the memory's.
struct ScratchCell {
    top: Cell<*mut u8>,
    start: Cell<*mut u8>,
    end: Cell<*mut u8>,
    bytes_before: Cell<usize>,
    depth: Cell<u32>,
    floor: Cell<Floor>,
    peak_bytes: Cell<usize>,
    counts: Cell<ScratchCounts>,
    span: Cell<usize>,
    refusals_drawn: Cell<u32>,
    spans: RefCell<[Option<Span>; SCRATCH_SPANS_MAX]>,
}

thread_local! {
    static SCRATCH: ScratchCell = const {
        ScratchCell {
            top: Cell::new(ptr::null_mut()),
            start: Cell::new(ptr::null_mut()),
            end: Cell::new(ptr::null_mut()),
            bytes_before: Cell::new(0),
            depth: Cell::new(0),
            floor: Cell::new(Floor::NONE),
            peak_bytes: Cell::new(0),
            counts: Cell::new(ScratchCounts::NONE),
            span: Cell::new(0),
            refusals_drawn: Cell::new(0),
            spans: RefCell::new([const { None }; SCRATCH_SPANS_MAX]),
        }
    };
}

/// A scope of the thread's scratch, whose columns live until its closure ends, by return or by unwinding.
#[derive(Clone, Copy)]
pub struct Scratch<'scratch> {
    cell: &'scratch ScratchCell,
    depth: u32,
}

const _: () = assert!(size_of::<Scratch<'_>>() == 16);

/// Opens a scope above whatever scope is open on this thread, as a query that runs inside another does. Unwinds with
/// `OutOfMemory`.
pub fn scratch_with<Answer, Work>(work: Work) -> Answer
where
    Work: for<'scratch> FnOnce(Scratch<'scratch>) -> Answer,
{
    SCRATCH.with(|cell| {
        if cell.depth.get() == 0 {
            cell.first_span_prepare();
        }
        scope_run(cell, work)
    })
}

/// Runs `work` in a scope of its own, which `ScopeGuard` ends.
fn scope_run<Answer, Work>(cell: &ScratchCell, work: Work) -> Answer
where
    Work: for<'inner> FnOnce(Scratch<'inner>) -> Answer,
{
    struct ScopeGuard<'cell> {
        cell: &'cell ScratchCell,
        position_before: usize,
        floor_outside: Floor,
    }
    impl Drop for ScopeGuard<'_> {
        fn drop(&mut self) {
            self.cell.scope_end(self.position_before, self.floor_outside);
        }
    }
    let floor_outside = cell.floor.replace(Floor::NONE);
    let guard = ScopeGuard { cell, position_before: cell.position(), floor_outside };
    let depth = cell.depth.get() + 1;
    cell.depth.set(depth);
    work(Scratch { cell: guard.cell, depth })
}

impl<'scratch> Scratch<'scratch> {
    /// An empty column with room for `capacity` rows. Unwinds with `OutOfMemory`.
    ///
    /// A scope kept open over many items makes its columns, with the room they need, before the first item's scope.
    /// What an item's scope takes for it lies above the item's own rows, so they stay until the outer scope ends.
    pub fn column<T>(self, capacity: usize) -> Column<'scratch, T>
    where
        T: Copy,
    {
        let () = row_type_check::<T>();
        let mut column = Column {
            start: NonNull::dangling(),
            length: 0,
            capacity: 0,
            cell: self.cell,
            depth: self.depth,
            growths: 0,
        };
        if capacity > 0 {
            column.capacity = capacity_grown(0, capacity);
            let bytes = rows_bytes::<T>(self.cell, column.capacity);
            column.start = self.cell.bytes_take(self.depth, bytes, align_of::<T>()).cast();
        }
        column
    }

    /// `count` rows of `value`, for tables of slots and bit sets.
    pub fn filled<T>(self, count: usize, value: T) -> Column<'scratch, T>
    where
        T: Copy,
    {
        let mut column = self.column(count);
        column.resize(count, value);
        column
    }

    /// Opens a scope inside this one, as `scratch_with` does, without looking the thread's scratch up.
    pub fn scope<Answer, Work>(self, work: Work) -> Answer
    where
        Work: for<'inner> FnOnce(Scratch<'inner>) -> Answer,
    {
        scope_run(self.cell, work)
    }
}

/// Refuses, when it is compiled, a row without a size and one aligned to more than 16 bytes.
const fn row_type_check<T>() {
    const {
        assert!(size_of::<T>() > 0, "a row has a size");
        assert!(align_of::<T>() <= ROW_ALIGN_MAX, "a row is aligned to at most 16 bytes");
    }
}

impl ScratchCell {
    fn position(&self) -> usize {
        self.bytes_before.get() + (self.top.get().addr() - self.start.get().addr())
    }

    /// Leaves the thread at the start of a first span of the `current` memory. It keeps one of a scope before, unless
    /// that one was another memory's, as of a simulated platform that ran on this thread before, or was taken before
    /// its budget last drew. Such a one is given back first, so the budget is asked as on a thread without one.
    fn first_span_prepare(&self) {
        let is_current = CURRENT.with_borrow(|current| {
            let current = &current.as_ref().unwrap_or_else(|| process_memory()).shared;
            let drawn = current.budget.refusals_drawn();
            let is_of_current = |first: &Span| Arc::ptr_eq(&first.memory.shared, current);
            self.refusals_drawn.replace(drawn) == drawn && self.spans.borrow()[0].as_ref().is_some_and(is_of_current)
        });
        if !is_current {
            self.spans.borrow_mut()[0] = None;
            let first = current().take(SCRATCH_UNITS_FIRST);
            self.spans.borrow_mut()[0] = Some(first);
            self.peak_bytes.set(0);
            self.current_span_set(0);
        }
    }

    fn counts_add(&self, more: ScratchCounts) {
        let mut counts = self.counts.get();
        counts.add(more);
        self.counts.set(counts);
    }

    /// Puts `top` at the start of the span numbered `index`.
    fn current_span_set(&self, index: usize) {
        let spans = self.spans.borrow();
        let Some(span) = &spans[index] else { return };
        self.span.set(index);
        self.start.set(span.start.as_ptr());
        self.top.set(span.start.as_ptr());
        self.end.set(span.start.as_ptr().wrapping_add(span.bytes()));
        self.bytes_before.set(spans[..index].iter().flatten().map(Span::bytes).sum());
    }

    /// `bytes` bytes at a multiple of `align` that live as long as the scope of `depth`.
    fn bytes_take(&self, depth: u32, bytes: usize, align: usize) -> NonNull<u8> {
        let mut start = self.top.get().map_addr(|top| top.next_multiple_of(align));
        if self.end.get().addr().saturating_sub(start.addr()) < bytes {
            self.further_span_take(bytes);
            start = self.top.get();
        }
        self.top_raise(depth, start.wrapping_add(bytes));
        // SAFETY: one owner: a scope is open, so the thread has a span, and `start` lies in it.
        unsafe { NonNull::new_unchecked(start) }
    }

    /// Moves `top` up for the scope of `depth`, the one place where scratch is handed out. The scopes inside that one,
    /// if any is open, then leave what lies before `top` alone.
    fn top_raise(&self, depth: u32, top: *mut u8) {
        self.top.set(top);
        if depth != self.depth.get() {
            self.floor.set(Floor { position: self.position(), depth: depth.min(self.floor.get().depth) });
        }
    }

    /// Goes on in the next span that holds `bytes`: one left from a scope that ended, or a new one of twice the size of
    /// the last or of what is asked.
    #[cold]
    fn further_span_take(&self, bytes: usize) {
        let holds = |span: &Option<Span>| span.as_ref().is_some_and(|span| span.bytes() >= bytes);
        let left_from_before = self.spans.borrow()[self.span.get() + 1..].iter().position(holds);
        if let Some(further) = left_from_before {
            return self.current_span_set(self.span.get() + 1 + further);
        }
        let count = self.spans.borrow().iter().flatten().count();
        if count == SCRATCH_SPANS_MAX {
            panic_any(OutOfMemory { wanted_bytes: bytes, taken_bytes: self.position() });
        }
        let bytes_last = self.spans.borrow()[count - 1].as_ref().map_or(0, Span::bytes);
        let span = current().take(units_holding(bytes.max(2 * bytes_last)));
        assert!(span.bytes() >= bytes, "a span holds what is asked");
        self.spans.borrow_mut()[count] = Some(span);
        self.counts_add(ScratchCounts { further_spans: 1, ..ScratchCounts::NONE });
        self.current_span_set(count);
    }

    /// Ends the innermost scope: goes back to where it began, or to the floor when an outer scope was written to since.
    /// The scope outside takes the floor over only when one further out was written to: what was written to itself, its
    /// own end frees.
    fn scope_end(&self, position_before: usize, floor_outside: Floor) {
        let peak_bytes = self.position();
        if peak_bytes > self.peak_bytes.get() {
            self.peak_bytes.set(peak_bytes);
            self.counts_add(ScratchCounts { peak_bytes, ..ScratchCounts::NONE });
        }
        let depth = self.depth.get();
        self.depth.set(depth - 1);
        let floor = self.floor.get();
        let freed_from = position_before.max(floor.position);
        self.floor.set(if floor.depth < depth - 1 {
            Floor { position: floor.position, depth: floor.depth.min(floor_outside.depth) }
        } else {
            floor_outside
        });
        while freed_from < self.bytes_before.get() {
            self.current_span_set(self.span.get() - 1);
            self.top.set(self.end.get());
        }
        let top = self.start.get().wrapping_add(freed_from - self.bytes_before.get());
        if cfg!(test) {
            // SAFETY: scopes nest: what lies from here to `top` was the scope's that ends.
            unsafe { top.write_bytes(PATTERN, self.top.get().addr() - top.addr()) };
        }
        self.top.set(top);
        if depth == 1 && self.counts.get() != ScratchCounts::NONE {
            self.outermost_scope_end();
        }
    }

    /// Adds what the thread's scopes did to its memory's counts, and keeps the first span alone.
    #[cold]
    fn outermost_scope_end(&self) {
        let mut spans = self.spans.borrow_mut();
        if let Some(first) = &spans[0] {
            lock(&first.memory.shared.state).counts.scratch.add(self.counts.take());
        }
        spans[1..].fill_with(|| None);
    }
}

/// The operations of a growing column, one text for `Column` and `OwnedColumn`: both hold `start`, the first
/// row, `length` and `capacity`, and give `grow`, which makes room for at least as many rows as asked.
macro_rules! growing_column {
    ([$($generics:tt)*] $name:ty) => {
        impl<$($generics)*> $name where T: Copy {
            pub fn capacity(&self) -> usize {
                self.capacity as usize
            }

            pub fn push(&mut self, value: T) {
                if self.length == self.capacity {
                    self.grow(self.length as usize + 1);
                }
                // SAFETY: the column has room for one row more, and no borrow of its rows lives beside `&mut self`.
                unsafe { self.start.as_ptr().add(self.length as usize).write(value) };
                self.length += 1;
            }

            pub fn pop(&mut self) -> Option<T> {
                let value = self.last().copied()?;
                self.length -= 1;
                Some(value)
            }

            pub fn truncate(&mut self, length: usize) {
                if length < self.len() {
                    self.length = row_count(length);
                }
            }

            pub fn clear(&mut self) {
                self.length = 0;
            }

            pub fn extend_from_slice(&mut self, values: &[T]) {
                let length = self.len() + values.len();
                if length > self.capacity() {
                    self.grow(length);
                }
                // SAFETY: the column has room for the values, and `values` lies elsewhere, since `&mut self` is alone.
                unsafe { self.start.as_ptr().add(self.len()).copy_from_nonoverlapping(values.as_ptr(), values.len()) };
                self.length = row_count(length);
            }

            /// Cuts the column to `length` rows, or fills it up to them with `value`.
            pub fn resize(&mut self, length: usize, value: T) {
                if length > self.capacity() {
                    self.grow(length);
                }
                for index in self.len()..length {
                    // SAFETY: the column has room for `length` rows.
                    unsafe { self.start.as_ptr().add(index).write(value) };
                }
                self.length = row_count(length);
            }

            /// Puts `value` before the row at `index`, at most the length.
            pub fn insert(&mut self, index: usize, value: T) {
                let length = self.len();
                assert!(index <= length, "row {index} of {length} is inserted");
                self.push(value);
                self[index..].rotate_right(1);
            }
        }

        impl<$($generics)*> Deref for $name {
            type Target = [T];

            fn deref(&self) -> &[T] {
                // SAFETY: written first: `length` rows are, and the memory lives as long as the column.
                unsafe { slice::from_raw_parts(self.start.as_ptr(), self.length as usize) }
            }
        }

        impl<$($generics)*> DerefMut for $name {
            fn deref_mut(&mut self) -> &mut [T] {
                // SAFETY: as in `deref`, and the column alone has its rows.
                unsafe { slice::from_raw_parts_mut(self.start.as_ptr(), self.length as usize) }
            }
        }
    };
}

/// The capacity a column of `capacity` rows grows to for `needed` ones; a column has at most `u32::MAX`.
fn capacity_grown(capacity: u32, needed: usize) -> u32 {
    row_count(needed).max(capacity.saturating_mul(2))
}

#[inline]
fn row_count(rows: usize) -> u32 {
    u32::try_from(rows).expect("a column holds at most u32::MAX rows")
}

/// The bytes of `rows` rows. More than a `usize` counts are refused as memory no machine has.
fn rows_bytes<T>(cell: &ScratchCell, rows: u32) -> usize {
    let bytes = (rows as usize).checked_mul(size_of::<T>());
    bytes.unwrap_or_else(|| panic_any(OutOfMemory { wanted_bytes: usize::MAX, taken_bytes: cell.position() }))
}

/// A growing array in a scope, without a free. Growing copies it upward and leaves a hole until the scope ends, unless
/// it is the last one written. `growths` counts them.
pub struct Column<'scratch, T> {
    start: NonNull<T>,
    length: u32,
    capacity: u32,
    cell: &'scratch ScratchCell,
    depth: u32,
    growths: u32,
}

const _: () = assert!(size_of::<Column<'_, u32>>() == 32);

growing_column!(['scratch, T] Column<'scratch, T>);

impl<'scratch, T> Column<'scratch, T>
where
    T: Copy,
{
    #[cold]
    fn grow(&mut self, needed: usize) {
        let capacity = capacity_grown(self.capacity, needed);
        let cell = self.cell;
        let bytes = rows_bytes::<T>(cell, capacity);
        self.growths += 1;
        cell.counts_add(ScratchCounts { growths: 1, growths_max: self.growths, ..ScratchCounts::NONE });
        let start = self.start.as_ptr().cast::<u8>();
        let is_last = start.wrapping_add(self.capacity as usize * size_of::<T>()) == cell.top.get();
        let fits = cell.end.get().addr().saturating_sub(start.addr()) >= bytes;
        if self.capacity > 0 && is_last && start >= cell.start.get() && fits {
            cell.top_raise(self.depth, start.wrapping_add(bytes));
        } else {
            let grown = cell.bytes_take(self.depth, bytes, align_of::<T>()).cast::<T>();
            if self.capacity > 0 {
                // SAFETY: scopes nest: the new place was handed out just now, the old one is the column's until its
                // scope ends, and `length` rows of it are written.
                unsafe { grown.copy_from_nonoverlapping(self.start, self.length as usize) };
            }
            self.start = grown;
        }
        self.capacity = capacity;
    }

    /// The rows for the rest of the scope, never to grow again.
    pub fn freeze(self) -> &'scratch [T] {
        // SAFETY: written first, and scopes nest: the memory is the scope's until `'scratch` ends, and the column, the
        // only one to write to it, is gone.
        unsafe { slice::from_raw_parts(self.start.as_ptr(), self.length as usize) }
    }
}

// ------------------------------------------------------------------------------------------------------- owned columns

/// A growing array in units of its own, at least 64 KiB: for what exists once for each worker or build, never for a
/// file or function. Growing takes a run of twice the size and copies the rows; `growths` counts it, as does
/// `MemoryCounts::owned_growths`. `start` is the first row, in `span`, so that a read asks nothing of the span.
pub struct OwnedColumn<T> {
    start: NonNull<T>,
    span: Option<Span>,
    length: u32,
    capacity: u32,
    growths: u32,
}

const _: () = assert!(size_of::<OwnedColumn<u32>>() == 48);

// SAFETY: one owner: the rows lie in the column's own span, and it lends them as a `Vec` does.
unsafe impl<T> Send for OwnedColumn<T> where T: Copy + Send {}
// SAFETY: as above.
unsafe impl<T> Sync for OwnedColumn<T> where T: Copy + Sync {}

growing_column!([T] OwnedColumn<T>);

impl<T> OwnedColumn<T>
where
    T: Copy,
{
    /// An empty column with room for at least `capacity` rows. Unwinds with `OutOfMemory`.
    pub fn new(memory: &Memory, capacity: usize) -> Self {
        let bytes = (row_count(capacity) as usize).saturating_mul(size_of::<T>());
        let column = Self::over(memory.take(units_holding(bytes)));
        assert!(column.capacity() >= capacity, "a column holds the rows asked for");
        column
    }

    /// An empty column in the units of `span`, such as one of `Memory::take_apart`.
    pub fn over(span: Span) -> Self {
        let () = row_type_check::<T>();
        let capacity = u32::try_from(span.bytes() / size_of::<T>()).unwrap_or(u32::MAX);
        Self { start: span.start.cast(), span: Some(span), length: 0, capacity, growths: 0 }
    }

    #[cold]
    fn grow(&mut self, needed: usize) {
        let memory = self.span.as_ref().map_or_else(current, |span| span.memory.clone());
        self.growths += 1;
        memory.owned_growth_count(self.growths);
        let mut grown = Self::new(&memory, capacity_grown(self.capacity, needed) as usize);
        grown.extend_from_slice(self);
        grown.growths = self.growths;
        *self = grown;
    }
}

/// A column without units, whose first row takes them from the `current` memory.
impl<T> Default for OwnedColumn<T> {
    fn default() -> Self {
        let () = row_type_check::<T>();
        Self { start: NonNull::dangling(), span: None, length: 0, capacity: 0, growths: 0 }
    }
}

// -------------------------------------------------------------------------------------------------------- kept answers

/// How long a block of a `KeptStore` is expected to live: until the next edit of its file or of its declaration, or as
/// long as the session, as the arguments of interned keys do. Blocks of different lives share no unit, so that a
/// long-lived one does not hold the memory of many short-lived ones.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Life {
    File,
    Declaration,
    Session,
}

const LIVES: usize = 3;
/// A block above it that does not fit into its lane's unit gets a run of units of its own.
const LANE_BLOCK_BYTES_MAX: usize = 16 << 10;
/// What a lane adds to `UnitHeader::live_bytes` while it appends to the unit. Blocks are multiples of 16 bytes.
const OPEN_TOKEN: u32 = 1;
/// More handles than any program has; at twice as many the count would wrap, and a block be freed too early.
const HANDLES_MAX: u32 = u32::MAX / 2;

/// The answers of a program, each in one block. It is shared by reference; a block outlives it when a handle does.
/// `lanes` has one for each worker and `Life`, the first ones for the threads that are no worker.
pub struct KeptStore {
    lanes: Box<[Lane]>,
    memory: Memory,
}

/// The unit one worker appends blocks of one `Life` to, on cache lines of its own.
#[repr(align(128))]
struct Lane {
    open: Mutex<OpenUnit>,
    counts: Arc<LaneCounts>,
}

/// The unit a lane appends to, and the offset of its first free byte. Before its first unit a lane has a null `header`
/// and a full `used`, so that no block fits.
struct OpenUnit {
    header: *mut UnitHeader,
    used: usize,
}

// SAFETY: one owner: the unit cannot be given back while the lane holds its token, and its header is shared through
// atomics and values that are `Sync`.
unsafe impl Send for OpenUnit {}

/// A lane's bytes, which the handles that free its blocks count down from any thread.
#[repr(align(128))]
#[derive(Default)]
struct LaneCounts {
    live_bytes: AtomicU64,
    held_bytes: AtomicU64,
}

/// What a `KeptStore` holds: the bytes of its blocks and of the units they lie in, both exact.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct KeptCounts {
    pub live_bytes: u64,
    pub held_bytes: u64,
}

/// At the start of each run of units of a store. It owns the run. `live_bytes` are those of the blocks with a handle,
/// and `OPEN_TOKEN` while a lane appends to the unit.
#[repr(C, align(64))]
struct UnitHeader {
    live_bytes: AtomicU32,
    span: Span,
    counts: Arc<LaneCounts>,
}

/// At the start of each block, a multiple of 16 bytes: then one `u32` count for each column, then the columns.
#[repr(C)]
struct RowsHeader {
    handles: AtomicU32,
    bytes: u32,
}

const _: () = assert!(size_of::<UnitHeader>() == 64);
const _: () = assert!(size_of::<RowsHeader>() == 8);
const _: () = assert!(size_of::<Rows<(u32, u8)>>() == 8);

impl KeptStore {
    /// A store for the answers of `workers` workers and any other thread. It takes nothing before the first `append`.
    pub fn new(memory: Memory, workers: usize) -> Self {
        let lane = |_| Lane {
            open: Mutex::new(OpenUnit { header: ptr::null_mut(), used: UNIT_BYTES }),
            counts: Arc::new(LaneCounts::default()),
        };
        Self { lanes: (0..(workers + 1) * LIVES).map(lane).collect(), memory }
    }

    /// Copies `columns` into one block and gives its first handle. It runs no code of the caller. Unwinds with
    /// `OutOfMemory`, the store as it was.
    pub fn append<Columns>(&self, life: Life, columns: Columns::Slices<'_>) -> Rows<Columns>
    where
        Columns: ColumnTypes,
    {
        let bytes = Columns::block_bytes(columns);
        if bytes == 0 {
            return Rows::default();
        }
        let Ok(bytes) = u32::try_from(bytes) else {
            panic_any(OutOfMemory { wanted_bytes: bytes, taken_bytes: 0 });
        };
        let own_lane = self.lanes.get(worker_index() as usize * LIVES + life as usize);
        let lane = own_lane.unwrap_or_else(|| &self.lanes[life as usize]);
        let block = lane.block_take(&self.memory, bytes);
        // SAFETY: one owner: `block_take` handed `bytes` bytes out at a multiple of 16, and no handle exists yet. The
        // unit stays while the block's bytes count as live.
        unsafe {
            block.cast::<RowsHeader>().write(RowsHeader { handles: AtomicU32::new(1), bytes });
            Columns::block_write(block, columns);
        }
        Rows { block: Some(block.cast()), _columns: PhantomData }
    }

    pub fn counts(&self, life: Life) -> KeptCounts {
        let mut counts = KeptCounts::default();
        for lane in self.lanes.iter().skip(life as usize).step_by(LIVES) {
            counts.live_bytes += lane.counts.live_bytes.load(Ordering::Relaxed);
            counts.held_bytes += lane.counts.held_bytes.load(Ordering::Relaxed);
        }
        counts
    }
}

impl Lane {
    /// `bytes` bytes for a block, counted as live: in the lane's unit, or in the next one, or in a run of its own.
    fn block_take(&self, memory: &Memory, bytes: u32) -> NonNull<u8> {
        let mut open = lock(&self.open);
        let fits = open.used + bytes as usize <= UNIT_BYTES;
        let block = if !fits && bytes as usize > LANE_BLOCK_BYTES_MAX {
            // SAFETY: one owner: the run was just taken for the header and `bytes` bytes behind it.
            unsafe { self.unit_take(memory, bytes, bytes).cast::<u8>().add(size_of::<UnitHeader>()) }
        } else {
            if !fits {
                let next =
                    OpenUnit { header: self.unit_take(memory, bytes, OPEN_TOKEN), used: size_of::<UnitHeader>() };
                *open = next;
            }
            let offset = open.used;
            open.used += bytes as usize;
            // SAFETY: last one out: the lane's token keeps the unit, and the block lies inside it.
            unsafe {
                (*open.header).live_bytes.fetch_add(bytes, Ordering::Relaxed);
                open.header.cast::<u8>().add(offset)
            }
        };
        self.counts.live_bytes.fetch_add(u64::from(bytes), Ordering::Relaxed);
        // SAFETY: both places lie behind the header of a unit.
        unsafe { NonNull::new_unchecked(block) }
    }

    /// A run of units with room for a header and `bytes` bytes behind it, whose count starts at `live_bytes`.
    fn unit_take(&self, memory: &Memory, bytes: u32, live_bytes: u32) -> *mut UnitHeader {
        let units = unit_count((size_of::<UnitHeader>() + bytes as usize).div_ceil(UNIT_BYTES));
        let span = memory.take(units);
        self.counts.held_bytes.fetch_add(span.bytes() as u64, Ordering::Relaxed);
        let header = span.start.as_ptr().cast::<UnitHeader>();
        // SAFETY: one owner: the run is `span`'s and starts at a multiple of 64. The span moves into the run it owns.
        unsafe {
            header.write(UnitHeader { live_bytes: AtomicU32::new(live_bytes), span, counts: self.counts.clone() })
        };
        header
    }
}

/// The lane goes on in another unit or ends.
impl Drop for OpenUnit {
    fn drop(&mut self) {
        if !self.header.is_null() {
            // SAFETY: last one out: the token is the lane's, which gives it up here.
            unsafe { unit_release(self.header, OPEN_TOKEN) };
        }
    }
}

/// Takes `live_bytes` off the unit's count and gives the unit back when nothing is left.
///
/// # Safety
/// The unit's count holds these bytes for the caller, who does not use the unit again.
#[inline]
unsafe fn unit_release(header: *mut UnitHeader, live_bytes: u32) {
    // SAFETY: the unit stays while the caller's bytes are counted, and is given back by the one who takes the last.
    unsafe {
        if (*header).live_bytes.fetch_sub(live_bytes, Ordering::Release) == live_bytes {
            unit_give_back(header);
        }
    }
}

/// # Safety
/// The unit's count is 0, which the caller alone saw it reach.
#[cold]
unsafe fn unit_give_back(header: *mut UnitHeader) {
    fence(Ordering::Acquire);
    // SAFETY: last one out: nobody else uses the unit, so its header moves out, and its span gives the unit back last.
    let UnitHeader { span, counts, .. } = unsafe { header.read() };
    counts.held_bytes.fetch_sub(span.bytes() as u64, Ordering::Relaxed);
}

/// Frees a block whose last handle is gone.
///
/// # Safety
/// The block is one of `KeptStore::append`, and nothing uses it any more.
#[cold]
unsafe fn block_free(block: NonNull<RowsHeader>) {
    let header = block.as_ptr().map_addr(|address| address & !(UNIT_BYTES - 1)).cast::<UnitHeader>();
    // SAFETY: a block starts in the first unit of its run, whose header stays while the block's bytes are counted.
    unsafe {
        let bytes = block.as_ref().bytes;
        let counts = &(*header).counts;
        counts.live_bytes.fetch_sub(u64::from(bytes), Ordering::Relaxed);
        unit_release(header, bytes);
    }
}

/// A handle to one immutable block of columns, `None` when all of them are empty. A clone counts in the block itself.
/// Two are equal when they are the same block or their columns are equal.
pub struct Rows<Columns> {
    block: Option<NonNull<RowsHeader>>,
    _columns: PhantomData<Columns>,
}

// SAFETY: never written again: every thread only reads the columns, whose types are `Send` and `Sync`, and both counts
// are atomic.
unsafe impl<Columns> Send for Rows<Columns> where Columns: ColumnTypes {}
// SAFETY: as above.
unsafe impl<Columns> Sync for Rows<Columns> where Columns: ColumnTypes {}

impl<Columns> Rows<Columns>
where
    Columns: ColumnTypes,
{
    /// The columns, one slice each.
    pub fn columns(&self) -> Columns::Slices<'_> {
        // SAFETY: never written again: `append` wrote the block with these column types, and this handle keeps it.
        unsafe { Columns::block_read(self.block.map(NonNull::cast)) }
    }
}

impl<Columns> Clone for Rows<Columns> {
    fn clone(&self) -> Self {
        if let Some(block) = self.block {
            // SAFETY: last one out: this handle keeps the block.
            let handles = unsafe { block.as_ref() }.handles.fetch_add(1, Ordering::Relaxed);
            if handles > HANDLES_MAX {
                std::process::abort();
            }
        }
        Self { block: self.block, _columns: PhantomData }
    }
}

impl<Columns> Drop for Rows<Columns> {
    fn drop(&mut self) {
        let Some(block) = self.block else { return };
        // SAFETY: last one out: this handle keeps the block until its own count is gone.
        if unsafe { block.as_ref() }.handles.fetch_sub(1, Ordering::Release) == 1 {
            fence(Ordering::Acquire);
            // SAFETY: last one out: it was the last handle.
            unsafe { block_free(block) };
        }
    }
}

/// No column has a row.
impl<Columns> Default for Rows<Columns> {
    fn default() -> Self {
        Self { block: None, _columns: PhantomData }
    }
}

/// What a row of a `Rows` is.
pub trait ColumnRow: Copy + Send + Sync + 'static {}

impl<Row> ColumnRow for Row where Row: Copy + Send + Sync + 'static {}

/// The column types of a `Rows`: a tuple of 1 to 24 types that are `ColumnRow`.
pub trait ColumnTypes: sealed::Columns {}

mod sealed {
    use super::NonNull;

    /// Implemented for the tuples of `ColumnTypes` alone, so that no caller lays out a block.
    pub trait Columns: 'static {
        /// One slice for each column.
        type Slices<'rows>: Copy;

        /// The bytes of the block of `slices`, a multiple of 16, or 0 when each is empty.
        fn block_bytes(slices: Self::Slices<'_>) -> usize;

        /// # Safety
        /// `block` starts `block_bytes(slices)` bytes that the caller owns, at a multiple of 16, at most `u32::MAX`.
        unsafe fn block_write(block: NonNull<u8>, slices: Self::Slices<'_>);

        /// # Safety
        /// `block`, if any, was written by `block_write` of these columns and is only read during `'rows`.
        unsafe fn block_read<'rows>(block: Option<NonNull<u8>>) -> Self::Slices<'rows>;
    }
}

/// Goes over the columns of a block in their order: `block_bytes`, `block_write` and `block_read` add up the same
/// offsets with it. Behind the block's header stand a count for each column, then the columns.
struct ColumnCursor {
    count_offset: usize,
    offset: usize,
}

impl ColumnCursor {
    fn new(column_count: usize) -> Self {
        let count_offset = size_of::<RowsHeader>();
        let offset = (count_offset + column_count * size_of::<u32>()).next_multiple_of(ROW_ALIGN_MAX);
        Self { count_offset, offset }
    }

    /// Places a column of `count` rows behind the ones before it and returns its offset.
    fn column_place<T>(&mut self, count: usize) -> usize {
        let () = row_type_check::<T>();
        let start = self.offset.next_multiple_of(align_of::<T>());
        self.count_offset += size_of::<u32>();
        self.offset = start + count * size_of::<T>();
        start
    }

    /// # Safety
    /// As `block_write`; the cursor placed the columns before this one.
    unsafe fn column_write<T>(&mut self, block: NonNull<u8>, rows: &[T])
    where
        T: Copy,
    {
        // SAFETY: the caller's promise: the count and the rows lie in the block, which nobody else knows of yet. A row
        // has a size, `row_type_check`, so a block of at most `u32::MAX` bytes has no more rows than that.
        unsafe {
            let count = u32::try_from(rows.len()).unwrap_unchecked();
            block.add(self.count_offset).cast::<u32>().write(count);
            let start = self.column_place::<T>(rows.len());
            block.add(start).cast::<T>().as_ptr().copy_from_nonoverlapping(rows.as_ptr(), rows.len());
        }
    }

    /// # Safety
    /// As `block_read`; the cursor placed the columns before this one.
    unsafe fn column_read<'rows, T>(&mut self, block: NonNull<u8>) -> &'rows [T] {
        // SAFETY: the caller's promise: `column_write` wrote the same type at the same offset.
        unsafe {
            let count = block.add(self.count_offset).cast::<u32>().read() as usize;
            let start = self.column_place::<T>(count);
            slice::from_raw_parts(block.add(start).cast::<T>().as_ptr(), count)
        }
    }
}

/// Implements `ColumnTypes` for the tuple of the types given and for each of its ends, and equality and hash by
/// content, which std has only for tuples of up to 12. A type's name also names its slice.
macro_rules! column_types {
    () => {};
    ($first:ident $($rest:ident)*) => {
        column_types!(@tuple $first $($rest)*);
        column_types!($($rest)*);
    };
    (@tuple $($column:ident)+) => {
        impl<$($column),+> ColumnTypes for ($($column,)+) where $($column: ColumnRow,)+ {}

        #[allow(non_snake_case, reason = "a type's name also names its slice")]
        impl<$($column),+> sealed::Columns for ($($column,)+) where $($column: ColumnRow,)+ {
            type Slices<'rows> = ($(&'rows [$column],)+);

            fn block_bytes(($($column,)+): Self::Slices<'_>) -> usize {
                if true $(&& $column.is_empty())+ {
                    return 0;
                }
                let mut cursor = ColumnCursor::new([$(stringify!($column)),+].len());
                $(cursor.column_place::<$column>($column.len());)+
                cursor.offset.next_multiple_of(ROW_ALIGN_MAX)
            }

            unsafe fn block_write(block: NonNull<u8>, ($($column,)+): Self::Slices<'_>) {
                let mut cursor = ColumnCursor::new([$(stringify!($column)),+].len());
                // SAFETY: the caller's promise, and the columns come in their order.
                unsafe { $(cursor.column_write(block, $column);)+ }
            }

            unsafe fn block_read<'rows>(block: Option<NonNull<u8>>) -> Self::Slices<'rows> {
                let Some(block) = block else { return ($(&[] as &[$column],)+) };
                let mut cursor = ColumnCursor::new([$(stringify!($column)),+].len());
                // SAFETY: the caller's promise, and the columns come in their order.
                unsafe { ($(cursor.column_read::<$column>(block),)+) }
            }
        }

        impl<$($column),+> PartialEq for Rows<($($column,)+)> where $($column: ColumnRow + PartialEq,)+ {
            fn eq(&self, other: &Self) -> bool {
                if self.block == other.block {
                    return true;
                }
                let (Some(own), Some(other)) = (self.block, other.block) else { return false };
                let [mut own_cursor, mut other_cursor] =
                    [(); 2].map(|()| ColumnCursor::new([$(stringify!($column)),+].len()));
                // SAFETY: never written again: both blocks have these column types, and the two handles keep them.
                unsafe {
                    true $(&& own_cursor.column_read::<$column>(own.cast())
                        == other_cursor.column_read::<$column>(other.cast()))+
                }
            }
        }

        impl<$($column),+> Eq for Rows<($($column,)+)> where $($column: ColumnRow + Eq,)+ {}

        #[allow(non_snake_case, reason = "a type's name also names its slice")]
        impl<$($column),+> Hash for Rows<($($column,)+)> where $($column: ColumnRow + Hash,)+ {
            fn hash<State>(&self, state: &mut State)
            where
                State: Hasher,
            {
                let ($($column,)+) = self.columns();
                $($column.hash(state);)+
            }
        }
    };
}

column_types!(A B C D E F G H I J K L M N O P Q R S T U V W X);

#[cfg(test)]
mod tests {
    //! Miri runs all of these but the largest sizes and what starts a process, with fewer seeds, by `cargo miri test
    //! --package nya_native`.

    use super::*;
    #[cfg(feature = "llvm")]
    use crate::llvm_arena::GlibcAllocator as Backing;
    use harness::jobs::{Executor, ThreadExecutor};
    use harness::sim::{Platform, ProcessCommand, Random, Seed};
    #[cfg(not(feature = "llvm"))]
    use std::alloc::System as Backing;
    use std::alloc::{GlobalAlloc, Layout};
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::sync::atomic::AtomicUsize;

    const SEEDS: u64 = if cfg!(miri) { 3 } else { 300 };
    const THREADS: usize = 4;

    /// The system's allocator, which counts the calls of each thread: glibc's under its internal names where the
    /// arena of LLVM is built in, which answers `malloc` for the part of a thread that has one open.
    struct CountingAllocator;

    thread_local! {
        static ALLOCATOR_CALLS: Cell<u64> = const { Cell::new(0) };
    }

    fn allocator_call_count() {
        ALLOCATOR_CALLS.set(ALLOCATOR_CALLS.get() + 1);
    }

    // SAFETY: each call is the system allocator's own; the count is a thread's, without a destructor.
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            allocator_call_count();
            // SAFETY: the caller's promise.
            unsafe { Backing.alloc(layout) }
        }

        unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
            allocator_call_count();
            // SAFETY: the caller's promise.
            unsafe { Backing.dealloc(block, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    fn allocator_calls<Answer, Work>(work: Work) -> u64
    where
        Work: FnOnce() -> Answer,
    {
        let before = ALLOCATOR_CALLS.get();
        let answer = work();
        let calls = ALLOCATOR_CALLS.get() - before;
        drop(answer);
        calls
    }

    /// Refuses each mapping above `mapping_bytes_max` and the take or mapping numbered `refused`, from 0.
    struct TestBudget {
        mapping_bytes_max: usize,
        refused: usize,
        asked: Arc<AtomicUsize>,
    }

    impl Budget for TestBudget {
        fn mapping_allowed(&self, bytes: usize) -> bool {
            bytes <= self.mapping_bytes_max && self.asked.fetch_add(1, Ordering::Relaxed) != self.refused
        }

        fn units_allowed(&self, _wanted: u32, _taken: u32) -> bool {
            self.asked.fetch_add(1, Ordering::Relaxed) != self.refused
        }

        fn units_patterned(&self) -> bool {
            true
        }
    }

    const NOTHING_REFUSED: usize = usize::MAX;

    /// A memory of reservations of 64 MiB that refuses once, and how often its budget was asked.
    fn memory_refusing(refused: usize) -> (Memory, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let budget = TestBudget { mapping_bytes_max: RESERVATION_BYTES_MIN, refused, asked: asked.clone() };
        (Memory::new(Box::new(budget)), asked)
    }

    fn memory_small() -> Memory {
        let (memory, _) = memory_refusing(NOTHING_REFUSED);
        memory
    }

    /// Runs `work` with `memory` as the thread's, whose scratch then keeps nothing of it.
    fn scratch_over<Answer, Work>(memory: &Memory, work: Work) -> Answer
    where
        Work: FnOnce() -> Answer,
    {
        let answer = {
            let _entered = current_replace(Some(memory));
            work()
        };
        let _entered = current_replace(Some(&memory_small()));
        scratch_with(|_| ());
        answer
    }

    fn refusal_of(payload: &(dyn std::any::Any + Send)) -> Option<OutOfMemory> {
        payload.downcast_ref::<OutOfMemory>().copied()
    }

    fn below(random: &mut Random, bound: usize) -> usize {
        random.below(bound as u64) as usize
    }

    /// Runs `work(index)` once on each thread of a pool.
    fn on_threads<Work>(work: Work)
    where
        Work: Fn(usize) + Send + Sync + 'static,
    {
        let work = Arc::new(work);
        ThreadExecutor::new(THREADS).run(Box::new(move |spawner| {
            for index in 0..THREADS {
                let work = work.clone();
                spawner.spawn(Box::new(move |_| work(index)));
            }
        }));
    }

    // ------------------------------------------------------------------------------------------------ units and spans

    /// A span with the value its bytes hold.
    struct HeldSpan {
        span: Span,
        value: u8,
    }

    const _: () = assert!(size_of::<HeldSpan>() == 32);

    impl HeldSpan {
        fn fill(span: Span, value: u8) -> Self {
            // SAFETY: the span owns its bytes.
            unsafe { span.start.as_ptr().write_bytes(value, span.bytes()) };
            Self { span, value }
        }

        fn check(&self) {
            // SAFETY: the span owns its bytes, all written by `fill`.
            let bytes = unsafe { slice::from_raw_parts(self.span.start.as_ptr(), self.span.bytes()) };
            assert!(
                bytes.iter().step_by(4099).chain(bytes.last()).all(|byte| *byte == self.value),
                "a span is its owner's"
            );
        }
    }

    /// Where a run of `units` goes in `taken`, a flag for each unit of one reservation.
    fn model_run_find(taken: &[bool], units: usize) -> Option<usize> {
        (1..=taken.len().checked_sub(units)?).find(|&start| !taken[start..start + units].contains(&true))
    }

    #[test]
    fn units_are_the_lowest_free_run_and_one_owners() {
        for seed in 0..SEEDS {
            let mut random = Random::from_seed(Seed(seed));
            let memory = memory_small();
            let mut model = vec![false; RESERVATION_BYTES_MIN / UNIT_BYTES];
            model[0] = true;
            let base = memory.take(1).start().addr().get() - UNIT_BYTES;
            let mut held: Vec<HeldSpan> = Vec::new();
            for _ in 0..60 {
                match random.below(8) {
                    0..4 => {
                        let units =
                            if random.below(8) == 0 { 1 + below(&mut random, 120) } else { 1 + below(&mut random, 4) };
                        let Some(expected) = model_run_find(&model, units) else { continue };
                        let span = memory.take(unit_count(units));
                        assert_eq!(span.start().addr().get(), base + expected * UNIT_BYTES, "seed {seed}");
                        assert_eq!(span.bytes(), units * UNIT_BYTES);
                        // SAFETY: a patterned memory filled the first line of each unit.
                        let line = unsafe { slice::from_raw_parts(span.start().as_ptr(), LINE_BYTES) };
                        assert_eq!(line, [PATTERN; LINE_BYTES]);
                        model[expected..expected + units].fill(true);
                        held.push(HeldSpan::fill(span, u8::random(&mut random)));
                    }
                    4..7 if !held.is_empty() => {
                        let freed = held.swap_remove(below(&mut random, held.len()));
                        freed.check();
                        let start = (freed.span.start().addr().get() - base) / UNIT_BYTES;
                        model[start..start + freed.span.bytes() / UNIT_BYTES].fill(false);
                    }
                    _ => memory.free_pages_return(below(&mut random, 8) * UNIT_BYTES),
                }
                held.iter().for_each(HeldSpan::check);
                let taken = model.iter().filter(|taken| **taken).count() - 1;
                assert_eq!(memory.counts().units_taken as usize, taken);
                assert_eq!(memory.counts().reservations, 1);
            }
            drop(held);
            assert_eq!(memory.counts().units_taken, 0);
        }
    }

    #[test]
    fn the_peak_of_units_stays_when_they_are_given_back_and_fewer_are_taken() {
        let memory = memory_small();
        drop((memory.take(4), memory.take(3)));
        let _fewer = memory.take(2);
        assert_eq!((memory.counts().units_taken, memory.counts().units_peak), (2, 7));
    }

    /// An account of the flags of a memory whose spans are at units 1, 3 and 4, sound and with one fault each.
    #[test]
    fn an_account_shows_a_flag_that_was_lost_and_a_free_unit_that_no_take_finds() {
        let memory = memory_small();
        let spans = [memory.take(1), memory.take(1), memory.take(2)];
        let [first, second, third] = spans;
        drop(second);
        let account = |change: fn(&mut Reservation)| {
            change(&mut lock(&memory.shared.state).mapped()[0]);
            let MemoryAccount { units_taken, units_flagged, units_unfound, .. } = memory.account();
            [units_taken, units_flagged, units_unfound]
        };
        assert_eq!(account(|_| {}), [3, 3, 0]);
        assert_eq!(account(|reservation| reservation.taken_flags()[4] = false), [3, 2, 0]);
        assert_eq!(account(|reservation| reservation.taken_flags()[4] = true), [3, 3, 0]);
        assert_eq!(account(|reservation| reservation.first_free = 5), [3, 3, 1]);
        drop((first, third));
        assert_eq!(account(|_| {}), [0, 0, 0]);
    }

    #[test]
    fn returned_pages_read_as_zeros_but_for_the_kept_ones() {
        let memory = memory_small();
        drop(HeldSpan::fill(memory.take(8), 7));
        memory.free_pages_return(3 * UNIT_BYTES);
        let span = memory.take(8);
        for unit in 0..8 {
            // SAFETY: the pages were written before they were given back, and a page given back reads as zeros.
            let byte = unsafe { span.start().as_ptr().add(unit * UNIT_BYTES + LINE_BYTES).read() };
            assert_eq!(byte, if unit < 3 { PATTERN } else { 0 }, "unit {unit}");
        }
    }

    #[test]
    fn a_full_reservation_is_followed_by_another_and_one_beside_all_ends_with_its_span() {
        let memory = memory_small();
        let units = unit_count(RESERVATION_BYTES_MIN / UNIT_BYTES) - 1;
        let first = memory.take(units);
        assert_eq!(memory.counts().reservations, 1);
        let second = memory.take(units);
        assert_eq!(memory.counts().reservations, 2, "the first is full to its last unit");
        let refusal = memory.try_take(units + 1).err().expect("no reservation of 64 MiB holds it");
        assert_eq!(
            refusal,
            OutOfMemory { wanted_bytes: RESERVATION_BYTES_MIN, taken_bytes: 2 * units as usize * UNIT_BYTES }
        );
        let apart = memory.take_apart(3 * UNIT_BYTES + 1);
        assert_eq!((apart.bytes(), memory.counts().reservations), (4 * UNIT_BYTES, 2));
        assert_eq!(apart.start().addr().get() % UNIT_BYTES, 0);
        assert_eq!(memory.counts().units_taken, 2 * units + 4);
        drop((first, HeldSpan::fill(apart, 1)));
        assert_eq!(memory.counts().units_taken, units);
        assert_eq!(memory.counts().units_peak, 2 * units + 4);
        drop(memory);
        HeldSpan::fill(second, 9).check();
    }

    #[test]
    #[cfg_attr(miri, ignore = "the sizes are the test")]
    fn the_largest_sizes_are_shared_up_to_256_mib_then_apart_then_refused() {
        let memory = Memory::new(Box::new(Unlimited));
        let shared_units = unit_count(SHARED_TAKE_BYTES_MAX / UNIT_BYTES);
        let runs = [(); 3].map(|()| memory.take(shared_units));
        assert_eq!(memory.counts().reservations, 1, "1 GB holds three beside its first unit");
        let fourth = memory.take(shared_units);
        assert_eq!(memory.counts().reservations, 2);
        let apart = memory.take(shared_units + 1);
        assert_eq!(memory.counts().reservations, 2, "one unit more has a mapping of its own");
        for refused in [
            memory.try_take(u32::MAX),
            catch_unwind(AssertUnwindSafe(|| memory.take_apart(usize::MAX)))
                .map_err(|payload| refusal_of(payload.as_ref()).expect("a refusal is the payload")),
        ] {
            let refusal = refused.err().expect("no machine has it");
            assert_eq!(refusal.wanted_bytes, u32::MAX as usize * UNIT_BYTES);
        }
        assert_eq!(memory.counts().units_taken, 5 * shared_units + 1, "a refusal takes nothing");
        drop((runs, fourth, apart));
        assert_eq!(memory.counts().units_taken, 0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "the size is the test")]
    fn a_mapping_of_its_own_ends_with_its_span() {
        let memory = Memory::new(Box::new(Unlimited));
        // Five of 32 TB are more than the 128 TB of a process.
        (0..5).for_each(|_| drop(memory.take_apart(32 << 40)));
        assert_eq!(memory.counts().units_taken, 0);
    }

    /// As the platforms of a simulation's tests, each with a memory of its own.
    #[test]
    fn two_thousand_memories_stand_side_by_side() {
        // Miri's mappings are real memory, so it has a few small ones.
        let (count, reservation_bytes) =
            if cfg!(miri) { (4, RESERVATION_BYTES_MIN) } else { (2_000, RESERVATION_BYTES) };
        let memory_new = |_| if cfg!(miri) { memory_small() } else { Memory::new(Box::new(Unlimited)) };
        let memories: Vec<Memory> = (0..count).map(memory_new).collect();
        let spans: Vec<Span> = memories.iter().map(|memory| memory.take(1)).collect();
        let mut starts: Vec<usize> = spans.iter().map(|span| span.start().addr().get()).collect();
        starts.sort_unstable();
        assert!(starts.windows(2).all(|pair| pair[1] - pair[0] >= reservation_bytes), "no two share a reservation");
    }

    #[test]
    fn a_refused_reservation_is_halved_down_to_64_mib() {
        struct Recorder {
            asked: Arc<Mutex<Vec<usize>>>,
        }
        impl Budget for Recorder {
            fn mapping_allowed(&self, bytes: usize) -> bool {
                lock(&self.asked).push(bytes >> 20);
                false
            }
        }
        let asked = Arc::new(Mutex::new(Vec::new()));
        let memory = Memory::new(Box::new(Recorder { asked: asked.clone() }));
        assert_eq!(memory.try_take(1).err(), Some(OutOfMemory { wanted_bytes: UNIT_BYTES, taken_bytes: 0 }));
        assert_eq!(std::mem::take(&mut *lock(&asked)), [1024, 512, 256, 128, 64]);
        assert!(memory.try_take(unit_count((128 << 20) / UNIT_BYTES)).is_err());
        assert_eq!(std::mem::take(&mut *lock(&asked)), [1024, 512, 256], "a smaller one would not hold the run");
        assert!(catch_unwind(AssertUnwindSafe(|| memory.take_apart(5 << 20))).is_err());
        assert_eq!(*lock(&asked), [5]);
        assert_eq!(memory.counts(), MemoryCounts::default());
    }

    #[test]
    fn units_are_taken_and_given_back_on_many_threads() {
        let memory = memory_small();
        let shared = memory.clone();
        on_threads(move |index| {
            let mut random = Random::from_seed(Seed(index as u64));
            let mut held: Vec<HeldSpan> = Vec::new();
            let value = u8::try_from(index).expect("there are few threads");
            for _ in 0..if cfg!(miri) { 12 } else { 2_000 } {
                if held.len() > 4 || (random.below(3) == 0 && !held.is_empty()) {
                    held.swap_remove(below(&mut random, held.len())).check();
                } else {
                    held.push(HeldSpan::fill(shared.take(unit_count(1 + below(&mut random, 3))), value));
                }
            }
            held.iter().for_each(HeldSpan::check);
        });
        assert_eq!(memory.counts().units_taken, 0);
        assert_eq!(memory.counts().reservations, 1);
    }

    #[test]
    fn a_thread_works_for_the_memory_it_entered() {
        let [first, second] = [memory_small(), memory_small()];
        let taken = |memory: &Memory| memory.counts().units_taken;
        let entered = current_replace(Some(&first));
        scratch_with(|scratch| assert_eq!(scratch.column::<u8>(1).len(), 0));
        assert_eq!((taken(&first), taken(&second)), (SCRATCH_UNITS_FIRST, 0));
        {
            let _entered = current_replace(Some(&second));
            scratch_with(|scratch| {
                scratch.column::<u8>(1).push(0);
                assert_eq!((taken(&first), taken(&second)), (0, SCRATCH_UNITS_FIRST));
            });
            scratch_with(|_| ());
            assert_eq!(taken(&second), SCRATCH_UNITS_FIRST, "a scope after another keeps the span");
        }
        assert!(Arc::ptr_eq(&current().shared, &first.shared));
        drop(entered);
        assert!(Arc::ptr_eq(&current().shared, &process_memory().shared));
    }

    #[test]
    fn a_memory_left_before_the_one_entered_after_it_is_refused() {
        let [first, second] = [memory_small(), memory_small()];
        let first_entered = current_replace(Some(&first));
        let second_entered = current_replace(Some(&second));
        let third_entered = current_replace(Some(&first));
        let refused = catch_unwind(AssertUnwindSafe(|| drop(first_entered)));
        assert!(refused.is_err(), "though the thread works for the memory that the guard entered");
        assert!(current_if_entered().is_none(), "it is put back all the same");
        let entered = current_replace(Some(&second));
        drop((third_entered, second_entered));
        assert!(Arc::ptr_eq(&current().shared, &second.shared), "the later ones restore nothing");
        drop(entered);
        assert!(current_if_entered().is_none());
    }

    // -------------------------------------------------------------------------------------------------------- scratch

    trait RandomRow: Copy + PartialEq + fmt::Debug {
        fn random(random: &mut Random) -> Self;
    }

    impl RandomRow for u8 {
        fn random(random: &mut Random) -> Self {
            random.next_u64().to_le_bytes()[0]
        }
    }

    impl RandomRow for [u32; 3] {
        fn random(random: &mut Random) -> Self {
            [u32::from_le_bytes([(); 4].map(|()| u8::random(random))), 1, 2]
        }
    }

    impl RandomRow for (u8, u128) {
        fn random(random: &mut Random) -> Self {
            (u8::random(random), u128::from(random.next_u64()) << 60)
        }
    }

    /// One random operation on a growing column and on the `Vec` it is held to.
    macro_rules! growing_step {
        ($column:expr, $model:expr, $random:expr, $rows_max:expr) => {{
            let (column, model, random) = (&mut $column, &mut $model, $random);
            match random.below(12) {
                0..4 => {
                    let value = RandomRow::random(random);
                    column.push(value);
                    model.push(value);
                }
                4 => assert_eq!(column.pop(), model.pop()),
                5 => {
                    let length = below(random, 2 * model.len() + 1);
                    column.truncate(length);
                    model.truncate(length);
                }
                6 | 7 => {
                    let values: Vec<_> = (0..random.below($rows_max)).map(|_| RandomRow::random(random)).collect();
                    column.extend_from_slice(&values);
                    model.extend_from_slice(&values);
                }
                8 => {
                    let length = random.below($rows_max) as usize;
                    let value = RandomRow::random(random);
                    column.resize(length, value);
                    model.resize(length, value);
                }
                9 => {
                    let index = below(random, model.len() + 1);
                    let value = RandomRow::random(random);
                    column.insert(index, value);
                    model.insert(index, value);
                }
                10 if !model.is_empty() => {
                    let index = below(random, model.len());
                    let from = below(random, model.len());
                    column.copy_within(from.., from.min(index));
                    model.copy_within(from.., from.min(index));
                    column[index] = RandomRow::random(random);
                    model[index] = column[index];
                }
                10 => {}
                _ => {
                    if random.below(4) == 0 {
                        column.clear();
                        model.clear();
                    }
                }
            }
            assert!(column.capacity() >= column.len());
        }};
    }

    /// What a scope holds, for the scopes inside it to write to and read.
    trait Tracked {
        fn change_randomly(&mut self, random: &mut Random);
        fn check(&self);
    }

    struct TrackedColumn<'scratch, Row>
    where
        Row: Copy,
    {
        column: Column<'scratch, Row>,
        model: Vec<Row>,
    }

    impl<Row> Tracked for TrackedColumn<'_, Row>
    where
        Row: RandomRow,
    {
        fn change_randomly(&mut self, random: &mut Random) {
            let rows_max = if random.below(16) == 0 { 40_000 } else { 60 };
            growing_step!(self.column, self.model, random, rows_max);
        }

        fn check(&self) {
            assert_eq!(self.column.as_ptr().addr() % align_of::<Row>(), 0);
            assert!(*self.column == *self.model, "a column holds what a `Vec` does");
        }
    }

    struct TrackedSlice<'scratch, Row> {
        rows: &'scratch [Row],
        model: Vec<Row>,
    }

    impl<Row> Tracked for TrackedSlice<'_, Row>
    where
        Row: RandomRow,
    {
        fn change_randomly(&mut self, _random: &mut Random) {}

        fn check(&self) {
            assert!(*self.rows == *self.model, "a frozen column stays");
        }
    }

    trait Level {
        fn add(&mut self, random: &mut Random);
        fn change_randomly(&mut self, random: &mut Random);
        fn check(&self);
    }

    /// One open scope: its handle, which scopes inside it use too, and its columns.
    struct OpenScope<'scratch> {
        scratch: Scratch<'scratch>,
        tracked: Vec<Box<dyn Tracked + 'scratch>>,
    }

    impl<'scratch> OpenScope<'scratch> {
        fn column_add<Row>(&mut self, random: &mut Random)
        where
            Row: RandomRow + 'scratch,
        {
            let mut added = TrackedColumn { column: self.scratch.column(below(random, 40)), model: Vec::new() };
            if random.below(4) == 0 {
                let value = Row::random(random);
                let count = below(random, 100);
                added = TrackedColumn { column: self.scratch.filled(count, value), model: vec![value; count] };
            }
            if random.below(4) > 0 {
                return self.tracked.push(Box::new(added));
            }
            (0..5).for_each(|_| added.change_randomly(random));
            self.tracked.push(Box::new(TrackedSlice { rows: added.column.freeze(), model: added.model }));
        }
    }

    impl Level for OpenScope<'_> {
        fn add(&mut self, random: &mut Random) {
            match random.below(3) {
                0 => self.column_add::<u8>(random),
                1 => self.column_add::<[u32; 3]>(random),
                _ => self.column_add::<(u8, u128)>(random),
            }
        }

        fn change_randomly(&mut self, random: &mut Random) {
            if !self.tracked.is_empty() {
                let index = below(random, self.tracked.len());
                self.tracked[index].change_randomly(random);
            }
        }

        fn check(&self) {
            self.tracked.iter().for_each(|tracked| tracked.check());
        }
    }

    /// The unwinding a scope plans, beside a refusal's.
    struct Planned;

    const DEPTH_MAX: usize = 6;

    /// Random operations in a scope: on its columns and on those of the scopes around it, new columns of any of them,
    /// and scopes inside it, some of which unwind. After each, every column of every scope is as its model.
    fn scope_play(random: &mut Random, scratch: Scratch<'_>, outer: &mut [&mut dyn Level]) {
        let mut own = OpenScope { scratch, tracked: Vec::new() };
        let mut levels: Vec<&mut dyn Level> = Vec::with_capacity(outer.len() + 1);
        levels.extend(outer.iter_mut().map(|level| &mut **level as &mut dyn Level));
        levels.push(&mut own);
        for _ in 0..8 + random.below(12) {
            // Half of all operations are the innermost scope's.
            let innermost = levels.len() - 1;
            let index = if random.below(2) == 0 { innermost } else { below(random, levels.len()) };
            match random.below(10) {
                0..3 => levels[index].add(random),
                3..8 => levels[index].change_randomly(random),
                8 if levels.len() < DEPTH_MAX => {
                    let ended = catch_unwind(AssertUnwindSafe(|| {
                        if random.below(2) == 0 {
                            scratch.scope(|inner| scope_play(random, inner, &mut levels));
                        } else {
                            scratch_with(|inner| scope_play(random, inner, &mut levels));
                        }
                    }));
                    if let Err(payload) = ended
                        && !payload.is::<Planned>()
                        && refusal_of(payload.as_ref()).is_none()
                    {
                        resume_unwind(payload);
                    }
                }
                9 if levels.len() > 1 && random.below(4) == 0 => resume_unwind(Box::new(Planned)),
                _ => {}
            }
            levels.iter().for_each(|level| level.check());
        }
    }

    #[test]
    fn columns_hold_what_vectors_do_over_nested_and_unwound_scopes() {
        for seed in 0..SEEDS {
            let memory = memory_small();
            scratch_over(&memory, || {
                let mut random = Random::from_seed(Seed(seed));
                for _ in 0..3 {
                    scratch_with(|scratch| scope_play(&mut random, scratch, &mut []));
                    assert_eq!(
                        memory.counts().units_taken,
                        SCRATCH_UNITS_FIRST,
                        "seed {seed} keeps the first span alone"
                    );
                }
            });
            assert_eq!(memory.counts().units_taken, 0, "seed {seed}");
        }
    }

    #[test]
    fn a_refusal_at_every_take_leaves_the_scopes_around_it_whole() {
        for seed in 0..SEEDS / 3 {
            let mut refused = 0;
            loop {
                let (memory, asked) = memory_refusing(refused);
                scratch_over(&memory, || {
                    let mut random = Random::from_seed(Seed(seed));
                    let ended = catch_unwind(AssertUnwindSafe(|| {
                        scratch_with(|scratch| scope_play(&mut random, scratch, &mut []));
                    }));
                    if let Err(payload) = ended {
                        refusal_of(payload.as_ref()).expect("the outermost scope ends by a refusal alone");
                    }
                    scratch_with(|scratch| assert_eq!(*scratch.filled(3, 7u32), [7; 3], "the thread goes on"));
                });
                assert_eq!(memory.counts().units_taken, 0, "seed {seed}, refusal {refused}");
                if asked.load(Ordering::Relaxed) <= refused {
                    break;
                }
                refused += 1;
            }
            assert!(refused >= 2, "a mapping and a take are refused");
        }
    }

    #[test]
    fn an_outer_scope_written_to_from_inner_ones_keeps_its_rows() {
        let memory = memory_small();
        scratch_over(&memory, || {
            scratch_with(|first| {
                let mut grown = first.column::<u32>(1);
                grown.push(1);
                let (made, second_made) = first.scope(|second| {
                    let _hole = second.filled(10, 9u8);
                    let mut second_made = second.column::<u32>(1);
                    let made = second.scope(|third| {
                        third.scope(|_| {
                            grown.extend_from_slice(&[2; 50]);
                            second_made.extend_from_slice(&[4; 9]);
                            let mut made = first.column::<u32>(2);
                            made.extend_from_slice(&[3; 2]);
                            made
                        })
                    });
                    let _over_the_freed = second.filled(5_000, 0xffu8);
                    (made, second_made.len())
                });
                let _over_the_freed = first.filled(5_000, 0xffu8);
                assert_eq!((grown[0], &grown[1..], &made[..], second_made), (1, &[2; 50][..], &[3; 2][..], 9));
            });
        });
    }

    #[test]
    fn a_full_span_is_followed_by_larger_ones_that_the_thread_gives_back_at_its_end() {
        let memory = memory_small();
        let first_bytes = SCRATCH_UNITS_FIRST as usize * UNIT_BYTES;
        let taken = || memory.counts().units_taken / SCRATCH_UNITS_FIRST;
        scratch_over(&memory, || {
            scratch_with(|outer| {
                let mut kept = outer.filled(100, 5u8);
                outer.scope(|inner| {
                    let _next = inner.column::<u8>(first_bytes);
                    assert_eq!(taken(), 1 + 2, "twice the last");
                    kept.resize(first_bytes, 6);
                    let _asked = inner.column::<u8>(5 * first_bytes);
                    assert_eq!(taken(), 1 + 2 + 5, "what is asked");
                });
                outer.scope(|inner| {
                    let _again = inner.column::<u8>(4 * first_bytes);
                    assert_eq!(taken(), 1 + 2 + 5, "a span left from a scope that ended");
                });
                assert_eq!((kept[99], kept[100], kept.len()), (5, 6, first_bytes));
            });
            assert_eq!(taken(), 1);
            // A scope that comes back to the first span before the thread's last one ends.
            scratch_with(|outer| outer.scope(|inner| assert!(inner.column::<u8>(first_bytes + 1).is_empty())));
            assert_eq!(taken(), 1);
        });
    }

    #[test]
    fn a_column_fills_its_span_to_the_last_byte_and_grows_in_place_while_it_is_the_last() {
        scratch_over(&memory_small(), || {
            scratch_with(|scratch| {
                let mut last = scratch.column::<u64>(1);
                let start = last.as_ptr();
                last.resize(SCRATCH_UNITS_FIRST as usize * UNIT_BYTES / 8, 1);
                assert_eq!(last.as_ptr(), start);
                let further = scratch.filled(1, 2u8);
                last.push(3);
                assert_ne!(last.as_ptr(), start, "another column stands behind it");
                assert_eq!((further[0], last[0]), (2, 1));
                let empty = scratch.column::<u128>(0);
                assert_eq!((empty.len(), empty.freeze()), (0, &[][..]));
            });
        });
    }

    #[test]
    fn the_growths_of_every_threads_scratch_are_counted_in_its_memory() {
        let memory = memory_small();
        let shared = memory.clone();
        let first_bytes = SCRATCH_UNITS_FIRST as usize * UNIT_BYTES;
        // Rows of 16 bytes, so that Miri writes few.
        let rows = first_bytes / 16;
        on_threads(move |index| {
            scratch_over(&shared, || {
                scratch_with(|scratch| assert_eq!(scratch.filled(rows, 0u128).len(), rows));
                scratch_with(|scratch| {
                    let mut unsized_column = scratch.column::<u128>(0);
                    unsized_column.push(1);
                    let _further = scratch.column::<u128>(rows);
                    unsized_column.resize(2 + index, 1);
                });
            });
        });
        let threads = THREADS as u64;
        let ScratchCounts { peak_bytes, further_spans, growths, growths_max } = memory.counts().scratch;
        assert_eq!((further_spans, growths, growths_max), (threads, 2 * threads, 2));
        assert!((2 * first_bytes..3 * first_bytes).contains(&peak_bytes), "one thread's, not {peak_bytes}");
        let mut owned = OwnedColumn::over(memory.take(1));
        owned.resize(UNIT_BYTES / 16, 1u128);
        assert_eq!(memory.counts().owned_growths, 0);
        scratch_over(&memory, || OwnedColumn::default().push(1u8));
        owned.push(1);
        let MemoryCounts { owned_growths, owned_growths_max, .. } = memory.counts();
        assert_eq!((owned_growths, owned_growths_max), (2, 1), "one without units grows too");
    }

    #[test]
    fn a_scope_adds_its_own_growths_alone_and_a_memory_has_its_own_peak() {
        let [first, second] = [memory_small(), memory_small()];
        let rows_pushed = |rows: usize| {
            scratch_with(|scratch| {
                let mut column = scratch.column::<u64>(0);
                column.extend_from_slice(&vec![1; rows]);
            });
        };
        scratch_over(&first, || [5_000, 10].into_iter().for_each(rows_pushed));
        assert_eq!(first.counts().scratch.growths, 2);
        assert_eq!(first.counts().scratch.peak_bytes, 40_000);
        scratch_over(&second, || rows_pushed(10));
        assert_eq!(second.counts().scratch.peak_bytes, 80, "though the thread had more in use before");
    }

    #[test]
    fn a_refused_growth_is_counted_for_both_kinds_of_column() {
        const REFUSED: usize = 100;
        let (memory, asked) = memory_refusing(REFUSED);
        scratch_over(&memory, || {
            scratch_with(|_| ());
            asked.store(REFUSED, Ordering::Relaxed);
            let rows = SCRATCH_UNITS_FIRST as usize * UNIT_BYTES + 1;
            assert!(catch_unwind(|| scratch_with(|scratch| scratch.column::<u8>(0).resize(rows, 1))).is_err());
            assert_eq!(memory.counts().scratch.growths, 1);
            asked.store(REFUSED, Ordering::Relaxed);
            let mut column = OwnedColumn::default();
            assert!(catch_unwind(AssertUnwindSafe(|| column.push(1u8))).is_err());
            assert_eq!(memory.counts().owned_growths, 1);
            column.push(1);
            let MemoryCounts { owned_growths, owned_growths_max, .. } = memory.counts();
            assert_eq!((column[0], owned_growths, owned_growths_max), (1, 2, 2), "the column stays whole");
        });
    }

    #[test]
    fn a_column_of_more_rows_than_u32_counts_is_refused_before_it_is_written() {
        let rows = u32::MAX as usize + 1;
        // One that would give what a cut count asks for.
        let memory = Memory::new(Box::new(Unlimited));
        let refused = [
            catch_unwind(|| scratch_with(|scratch| scratch.column::<u8>(rows).capacity())),
            catch_unwind(|| scratch_with(|scratch| scratch.column::<u8>(usize::MAX).capacity())),
            catch_unwind(AssertUnwindSafe(|| OwnedColumn::<u8>::new(&memory, rows).capacity())),
            catch_unwind(|| {
                let mut column = OwnedColumn::<u8>::default();
                column.grow(rows);
                column.capacity()
            }),
        ];
        for refused in refused {
            let payload = refused.expect_err("the rows are refused");
            assert!(refusal_of(payload.as_ref()).is_none(), "whatever memory the machine has");
        }
    }

    /// A row so large that a few of them have more bytes than a `usize` counts.
    #[test]
    fn a_column_of_more_bytes_than_usize_counts_is_refused_before_it_is_written() {
        type Row = [u8; 1 << 33];
        let rows = 1 << 31;
        assert_eq!(rows_bytes_wrapped::<Row>(rows), 0);
        scratch_over(&memory_small(), || {
            let refused = [
                catch_unwind(|| scratch_with(|scratch| scratch.column::<Row>(rows).capacity())),
                catch_unwind(|| {
                    scratch_with(|scratch| {
                        let mut column = scratch.column::<Row>(0);
                        column.grow(rows);
                        column.capacity()
                    })
                }),
            ];
            for refused in refused {
                let payload = refused.expect_err("the rows are refused");
                assert!(refusal_of(payload.as_ref()).is_some(), "refused as memory the machine does not have");
            }
        });
    }

    fn rows_bytes_wrapped<Row>(rows: usize) -> usize {
        rows.wrapping_mul(size_of::<Row>())
    }

    /// A batch's column that grew inside one item holds the memory of no later item.
    #[test]
    fn an_outer_scope_written_to_once_does_not_keep_what_later_scopes_free() {
        const ITEMS: u32 = if cfg!(miri) { 200 } else { 20_000 };
        const ROWS: usize = 100;
        scratch_over(&memory_small(), || {
            let position = || SCRATCH.with(ScratchCell::position);
            scratch_with(|batch| {
                let mut kept = batch.column::<u32>(0);
                let mut position_after_first = 0;
                for item in 0..ITEMS {
                    batch.scope(|own| {
                        let mut list = own.column::<u32>(1);
                        list.push(item);
                        own.scope(|nested| {
                            let _hole = nested.filled(1, 0u8);
                            if item == 0 {
                                kept.push(item);
                            }
                            list.resize(ROWS, item);
                        });
                        assert_eq!((list[0], list[ROWS - 1]), (item, item));
                    });
                    if item == 0 {
                        position_after_first = position();
                    }
                }
                assert_eq!((position(), &kept[..]), (position_after_first, &[0][..]));
            });
        });
    }

    /// The designer's rule for arenas, 2026-12-25: a first reservation sized from the input holds a project of normal
    /// size without a growth, and one of 50,000 lines grows at most twice, even where each line has three times the
    /// rows.
    #[test]
    fn a_reservation_sized_from_the_input_grows_never_at_a_normal_size_and_twice_at_50_000_lines() {
        const ROWS_PER_LINE: usize = if cfg!(miri) { 1 } else { 8 };
        let rows_filled = |column: &mut dyn FnMut(u64), lines: usize, density: usize| {
            (0..(lines * ROWS_PER_LINE * density) as u64).for_each(column);
        };
        for (lines, density, growths_max) in [(5_000, 1, 0), (50_000, 1, 0), (50_000, 3, 2)] {
            let memory = memory_small();
            scratch_over(&memory, || {
                scratch_with(|scratch| {
                    let mut column = scratch.column::<u64>(lines * ROWS_PER_LINE);
                    rows_filled(&mut |row| column.push(row), lines, density);
                });
            });
            assert_eq!(memory.counts().scratch.growths, growths_max, "scratch, {lines} lines");
            let mut column = OwnedColumn::<u64>::new(&memory, lines * ROWS_PER_LINE);
            rows_filled(&mut |row| column.push(row), lines, density);
            assert!(memory.counts().owned_growths <= growths_max, "an owned column, {lines} lines");
        }
    }

    // --------------------------------------------------------------------------------------------------- owned columns

    #[test]
    fn owned_columns_hold_what_vectors_do_and_survive_a_refusal() {
        for seed in 0..SEEDS / 3 {
            let (memory, _) = memory_refusing(4);
            let _entered = current_replace(Some(&memory));
            let mut random = Random::from_seed(Seed(seed));
            let mut column = OwnedColumn::default();
            let mut model: Vec<(u8, u128)> = Vec::new();
            for _ in 0..40 {
                let before = model.clone();
                let ended = catch_unwind(AssertUnwindSafe(|| growing_step!(column, model, &mut random, 9_000)));
                if ended.is_err() {
                    model = before;
                }
                assert!(*column == *model, "seed {seed}");
            }
            assert!(memory.counts().owned_growths <= 8);
            assert_eq!(column.as_ptr().addr() % 16, 0);
            drop(column);
            assert_eq!(memory.counts().units_taken, 0);
        }
    }

    #[test]
    fn an_owned_column_reserves_what_it_is_told_and_keeps_its_units_when_cleared() {
        let memory = memory_small();
        let mut column = OwnedColumn::<u32>::new(&memory, UNIT_BYTES / 4 + 1);
        assert_eq!((column.capacity(), column.len()), (2 * UNIT_BYTES / 4, 0));
        column.resize(column.capacity(), 8);
        assert_eq!(memory.counts().owned_growths, 0);
        column.push(9);
        assert_eq!((memory.counts().owned_growths, memory.counts().units_taken), (1, 4));
        column.clear();
        assert_eq!(memory.counts().units_taken, 4);
        let mut apart = OwnedColumn::over(memory.take_apart(UNIT_BYTES));
        apart.push(1u8);
        assert_eq!((apart.capacity(), memory.counts().units_taken), (UNIT_BYTES, 5));
    }

    // ---------------------------------------------------------------------------------------------------- kept answers

    fn hash_of<Value>(value: &Value) -> u64
    where
        Value: Hash,
    {
        BuildHasherDefault::<DefaultHasher>::default().hash_one(value)
    }

    /// Appends the columns of the types given, then those without the first, down to one: each reads back, equals a
    /// copy of it and no other, and ends at the size its columns need.
    macro_rules! every_tuple_check {
        ($store:ident) => {};
        ($store:ident $first:ident $($rest:ident)*) => {
            let count = 1 $(+ { let _ = stringify!($rest); 1 })*;
            for rows in [1usize, 3] {
                let columns = || (
                    vec![count as $first; rows],
                    $({ let value = stringify!($rest).len(); vec![value as $rest; value % rows + rows - 1] },)*
                );
                #[allow(non_snake_case, reason = "a type's name also names its slice")]
                let kept = || {
                    let columns = columns();
                    every_tuple_check!(@append $store columns $first $($rest)*)
                };
                let (one, same) = (kept(), kept());
                assert!(one == same && hash_of(&one) == hash_of(&same) && one.block != same.block);
                assert!(one != Rows::default() && one == one.clone());
                assert_eq!(one.columns().0, vec![count as $first; rows], "{count} columns");
                assert_eq!(one.columns().0.as_ptr().addr() % align_of::<$first>(), 0);
            }
            every_tuple_check!($store $($rest)*);
        };
        (@append $store:ident $columns:ident $($types:ident)+) => {
            every_tuple_check!(@slices $store $columns [$($types)+] [$($types)+]
                [0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23] [])
        };
        (@slices $store:ident $columns:ident $types:tt
            [$next:ident $($left:ident)*] [$index:tt $($indices:tt)*] [$($taken:tt)*]) => {
            every_tuple_check!(@slices $store $columns $types [$($left)*] [$($indices)*] [$($taken)* $index])
        };
        (@slices $store:ident $columns:ident [$($types:ident)+] [] [$($indices:tt)*] [$($taken:tt)*]) => {
            $store.append::<($($types,)+)>(Life::File, ($(&$columns.$taken[..],)*))
        };
    }

    #[test]
    fn every_tuple_of_1_to_24_columns_reads_back() {
        let memory = memory_small();
        let store = KeptStore::new(memory.clone(), 0);
        every_tuple_check!(store u8 u128 u16 u64 u8 u8 u32 u128 i64 u8 i32 u16
            i128 u8 u32 u8 u64 u128 u8 u16 i8 u8 u128 u32);
        assert_eq!(store.counts(Life::File).live_bytes, 0);
        drop(store);
        assert_eq!(memory.counts().units_taken, 0);
    }

    #[test]
    fn empty_columns_take_nothing_and_a_block_only_what_it_needs() {
        let store = KeptStore::new(memory_small(), 0);
        let empty: Rows<(u8, u64)> = store.append(Life::File, (&[][..], &[][..]));
        assert!(empty == Rows::default());
        assert_eq!(empty.columns(), (&[][..], &[][..]));
        assert_eq!(hash_of(&empty), hash_of(&empty.clone()));
        assert_eq!(store.counts(Life::File), KeptCounts::default());
        let half: Rows<(u8, u64)> = store.append(Life::Session, (&[][..], &[7][..]));
        assert_eq!(half.columns(), (&[][..], &[7][..]));
        assert!(half != empty);
        assert!(empty != half);
        let counts = KeptCounts { live_bytes: 32, held_bytes: UNIT_BYTES as u64 };
        assert_eq!((store.counts(Life::Session), store.counts(Life::File)), (counts, KeptCounts::default()));
    }

    #[test]
    fn each_worker_fills_a_unit_of_its_own_and_an_unknown_one_the_shared() {
        let memory = memory_small();
        let store = KeptStore::new(memory.clone(), 2);
        let mut kept = Vec::new();
        for (worker, units_taken) in [(0, 1), (1, 2), (2, 3), (3, 3), (1, 3)] {
            worker_index_set(worker);
            kept.push(store.append::<(u8,)>(Life::File, (&[1],)));
            assert_eq!(memory.counts().units_taken, units_taken, "worker {worker}");
        }
        worker_index_set(0);
    }

    type Answer = Rows<(u8, u64, [u32; 3])>;
    type SharedAnswer = (Answer, Arc<AnswerModel>);

    struct AnswerModel {
        bytes: Vec<u8>,
        words: Vec<u64>,
        triples: Vec<[u32; 3]>,
    }

    impl AnswerModel {
        fn columns(&self) -> (&[u8], &[u64], &[[u32; 3]]) {
            (&self.bytes, &self.words, &self.triples)
        }
    }

    fn answer_random(random: &mut Random) -> AnswerModel {
        let scale = if random.below(24) == 0 { 9_000 } else { [4, 40, 700][below(random, 3)] };
        let column = |random: &mut Random| 0..random.below(scale);
        let bytes = column(random).map(|_| u8::random(random)).collect();
        let words = column(random).map(|_| random.next_u64()).collect();
        let triples = column(random).map(|_| RandomRow::random(random)).collect();
        AnswerModel { bytes, words, triples }
    }

    fn answer_append(store: &KeptStore, life: Life, model: &AnswerModel) -> Answer {
        store.append(life, model.columns())
    }

    fn answer_check(answer: &Answer, model: &AnswerModel) {
        assert!(answer.columns() == model.columns(), "an answer is what was appended");
    }

    /// The size a block has by the layout's rules, counted apart from `ColumnCursor`.
    fn answer_bytes(AnswerModel { bytes, words, triples }: &AnswerModel) -> u64 {
        if bytes.is_empty() && words.is_empty() && triples.is_empty() {
            return 0;
        }
        let columns_start = (8 + 3 * 4usize).next_multiple_of(16);
        let words_start = (columns_start + bytes.len()).next_multiple_of(8);
        let end = words_start + 8 * words.len() + 12 * triples.len();
        end.next_multiple_of(16) as u64
    }

    #[test]
    fn answers_hold_what_vectors_do_and_their_bytes_are_counted() {
        const LIVES_ALL: [Life; LIVES] = [Life::File, Life::Declaration, Life::Session];
        for seed in 0..SEEDS {
            let memory = memory_small();
            let mut random = Random::from_seed(Seed(seed));
            let store = KeptStore::new(memory.clone(), 0);
            let mut live: Vec<(Life, Answer, Arc<AnswerModel>)> = Vec::new();
            for _ in 0..80 {
                match random.below(6) {
                    0..3 => {
                        let model = answer_random(&mut random);
                        let life = LIVES_ALL[below(&mut random, LIVES)];
                        live.push((life, answer_append(&store, life, &model), Arc::new(model)));
                    }
                    3 if !live.is_empty() => {
                        let (life, answer, model) = live[below(&mut random, live.len())].clone();
                        assert!(answer == answer_append(&store, Life::Session, &model), "equal in another unit");
                        live.push((life, answer, model));
                    }
                    _ if !live.is_empty() => drop(live.swap_remove(below(&mut random, live.len()))),
                    _ => {}
                }
                live.iter().for_each(|(_, answer, model)| answer_check(answer, model));
                let mut held_bytes = 0;
                for life in LIVES_ALL {
                    let mut blocks: Vec<_> = live.iter().filter(|(kept_life, ..)| *kept_life == life).collect();
                    blocks.sort_by_key(|(_, answer, _)| answer.block);
                    blocks.dedup_by_key(|(_, answer, _)| answer.block);
                    let expected: u64 = blocks.iter().map(|(_, _, model)| answer_bytes(model)).sum();
                    assert_eq!(store.counts(life).live_bytes, expected, "seed {seed}, {life:?}");
                    held_bytes += store.counts(life).held_bytes;
                }
                assert_eq!(held_bytes, u64::from(memory.counts().units_taken) * UNIT_BYTES as u64);
            }
            drop(store);
            live.iter().for_each(|(_, answer, model)| answer_check(answer, model));
            drop(live);
            assert_eq!(memory.counts().units_taken, 0, "an answer outlives its store, its unit no answer");
        }
    }

    #[test]
    fn a_block_of_several_units_and_one_at_the_end_of_a_unit_are_whole() {
        let memory = memory_small();
        let store = KeptStore::new(memory.clone(), 0);
        let whole_unit = UNIT_BYTES - size_of::<UnitHeader>() - 16;
        for bytes in [LANE_BLOCK_BYTES_MAX - 16, LANE_BLOCK_BYTES_MAX, whole_unit, whole_unit + 1, 5 * UNIT_BYTES] {
            let small: Rows<(u8,)> = store.append(Life::File, (&[1; 40][..],));
            let models = [3u8, 4].map(|value| vec![value; bytes]);
            let answers = models.each_ref().map(|model| store.append::<(u8,)>(Life::File, (&model[..],)));
            for (answer, model) in answers.iter().zip(&models) {
                assert!(answer.columns() == (&model[..],), "{bytes} bytes");
            }
            assert_eq!(small.columns().0, &[1; 40][..]);
        }
        assert_eq!(memory.counts().units_taken, 1, "the unit the lane has open");
    }

    #[test]
    fn a_refusal_at_every_take_leaves_the_store_as_it_was() {
        const APPENDS: usize = if cfg!(miri) { 40 } else { 200 };
        let mut refused = 0;
        loop {
            let (memory, asked) = memory_refusing(refused);
            let mut random = Random::from_seed(Seed(1));
            let store = KeptStore::new(memory.clone(), 0);
            let mut live = Vec::new();
            for _ in 0..APPENDS {
                let model = answer_random(&mut random);
                let before = store.counts(Life::File);
                match catch_unwind(AssertUnwindSafe(|| answer_append(&store, Life::File, &model))) {
                    Ok(answer) => live.push((answer, model)),
                    Err(payload) => {
                        assert!(refusal_of(payload.as_ref()).is_some());
                        assert_eq!(store.counts(Life::File), before);
                    }
                }
                live.iter().for_each(|(answer, model)| answer_check(answer, model));
            }
            assert!(live.len() >= APPENDS - 1, "one append is refused");
            drop((live, store));
            assert_eq!(memory.counts().units_taken, 0);
            if asked.load(Ordering::Relaxed) <= refused {
                break;
            }
            refused += 1;
        }
        assert!(refused > 2, "the mapping and some units are refused");
    }

    /// The clone past the limit ends the process, so the test runs itself in one of its own.
    #[test]
    #[cfg_attr(miri, ignore = "it starts a process")]
    fn a_handle_past_the_limit_ends_the_process() {
        const HANDLES_VARIABLE: &str = "NYA_TEST_HANDLES";
        let platform = Platform::real();
        if let Some(handles) = platform.environment.variable(HANDLES_VARIABLE) {
            let answer = KeptStore::new(memory_small(), 0).append::<(u8,)>(Life::File, (&[1],));
            let block = answer.block.expect("the answer has a row");
            // SAFETY: the handle keeps its block.
            unsafe { block.as_ref() }.handles.store(handles.parse().expect("a count"), Ordering::Relaxed);
            // A count that is not the handles' own frees nothing.
            std::mem::forget((answer.clone(), answer));
            return;
        }
        let code_with = |handles: u32| {
            let name = "memory::tests::a_handle_past_the_limit_ends_the_process";
            let command = ProcessCommand {
                program: platform.environment.executable_path().expect("the test has a path"),
                arguments: ["--exact", name].map(str::to_owned).into(),
                directory: None,
                environment: vec![(HANDLES_VARIABLE.to_owned(), handles.to_string())],
            };
            platform.processes.run(&crate::process::core_limited(&command)).expect("the test runs itself").code
        };
        assert_eq!(code_with(HANDLES_MAX), Some(0));
        assert_eq!(code_with(HANDLES_MAX + 1), None, "a signal ended it");
    }

    #[test]
    fn answers_are_cloned_compared_and_dropped_on_many_threads() {
        let memory = memory_small();
        let store = Arc::new(KeptStore::new(memory.clone(), THREADS - 1));
        // Every thread takes answers of every other from here, reads them and drops them, the last handles among them.
        let shared: Arc<Mutex<Vec<SharedAnswer>>> = Arc::default();
        let (thread_store, thread_shared) = (store.clone(), shared.clone());
        on_threads(move |index| {
            // The last thread is a worker the store has no lane for, and shares the first one's.
            worker_index_set(u32::try_from(index + 1).expect("there are few threads"));
            let mut random = Random::from_seed(Seed(index as u64));
            for _ in 0..if cfg!(miri) { 25 } else { 5_000 } {
                let model = Arc::new(answer_random(&mut random));
                let answer = answer_append(&thread_store, Life::Declaration, &model);
                let clones = [(); 3].map(|()| (answer.clone(), model.clone()));
                lock(&thread_shared).extend(clones);
                drop(answer);
                for _ in 0..3 {
                    let mut others = lock(&thread_shared);
                    let index = below(&mut random, others.len() + 1);
                    let taken = if index < others.len() { Some(others.swap_remove(index)) } else { None };
                    drop(others);
                    if let Some((answer, model)) = taken {
                        assert!(answer.clone() == answer);
                        answer_check(&answer, &model);
                    }
                }
            }
            worker_index_set(0);
        });
        let left = std::mem::take(&mut *lock(&shared));
        left.iter().for_each(|(answer, model)| answer_check(answer, model));
        // The store ends before its last answers, which end on other threads.
        assert_eq!(Arc::strong_count(&store), 1);
        drop((store, shared));
        let left = Mutex::new(left);
        on_threads(move |_| {
            loop {
                let Some((answer, model)) = lock(&left).pop() else { break };
                answer_check(&answer, &model);
            }
        });
        assert_eq!(memory.counts().units_taken, 0);
    }

    // -------------------------------------------------------------------------------------------- the allocator, types

    /// Opens `depth` scopes inside one another, as a chain of queries does.
    fn scope_chain(depth: u32) -> u32 {
        scratch_with(|scratch| {
            let mut column = scratch.column(1);
            column.push(depth);
            let below = if depth == 0 { 0 } else { scope_chain(depth - 1) };
            column.push(below);
            column[0]
        })
    }

    #[test]
    fn taking_giving_back_and_appending_never_call_the_allocator() {
        on_threads(|_| {
            let memory = memory_small();
            let store = KeptStore::new(memory.clone(), 0);
            let _entered = current_replace(Some(&memory));
            let rows = vec![7u64; 5_000];
            assert_eq!(allocator_calls(|| std::hint::black_box(Box::new(1))), 1, "the count counts");
            let units = || {
                let spans = [1, 9, 1_100].map(|units| memory.try_take(units));
                let mut owned = OwnedColumn::default();
                (0..200).for_each(|_| owned.extend_from_slice(&rows));
                memory.free_pages_return(0);
                (spans, owned)
            };
            // Miri runs no `mmap`, so there the reservation is a block of the allocator.
            let mapping_calls = u64::from(cfg!(miri));
            assert_eq!(allocator_calls(units), mapping_calls, "units, a mapping and a refusal");
            // The first scope of a thread registers the destructor of its scratch, for which std may allocate.
            scratch_with(|_| ());
            assert_eq!(allocator_calls(|| scope_chain(if cfg!(miri) { 100 } else { 3_000 })), 0, "a chain of scopes");
            let scopes = || {
                scratch_with(|scratch| {
                    let mut grown = scratch.column::<u64>(0);
                    for _ in 0..300 {
                        grown.push(1);
                        grown.extend_from_slice(&rows);
                        scratch.filled(3, 0u8).push(1);
                    }
                });
            };
            assert_eq!(allocator_calls(scopes), 0, "a thread's scratch, its further spans too");
            let answers = || {
                let kept = [0, 3, 40, 5_000].map(|count| store.append::<(u64,)>(Life::File, (&rows[..count],)));
                assert!(kept.clone() == kept);
                (0..2_000).for_each(|_| drop(store.append::<(u64,)>(Life::File, (&rows[..40],))));
            };
            assert_eq!(allocator_calls(answers), 0, "answers and their units");
        });
    }

    #[test]
    fn what_crosses_threads_is_send() {
        fn crosses<Value>()
        where
            Value: Send + Sync,
        {
        }
        crosses::<Memory>();
        crosses::<Span>();
        crosses::<KeptStore>();
        crosses::<OwnedColumn<u32>>();
        crosses::<Rows<(u8, &'static str)>>();
    }
}
