//! What the compiler lives on once the machine refuses it memory, COMPILER_SPEC, When the machine refuses memory. A
//! call of the allocator goes through these steps:
//!
//! 1. `ReservedAllocator` asks the allocator of the binary, which answers all but a refused call.
//! 2. A refused call of the compiler's work is answered from the work's reserve, and the thread keeps what was refused.
//!    `refusal_take` tells the thread's next probe, which unwinds: an allocator itself must not. What is too large for
//!    it comes from the server's reserve, which `server_reserve_make` maps. Without one the call stays refused, and its
//!    caller aborts the thread or goes on without the memory.
//! 3. A refused call of a crash report is answered from the report's reserve, then from the server's. The report asks
//!    `report_has_room` before it begins and takes what grows with the run inside `report_part`, where a call stays
//!    refused. For any other call `report_give_up` writes one fixed line and ends the process.
//! 4. A refused call that a thread makes inside `without`, for what it can do without, stays refused.
//!
//! The other two reserves lie in the executable's zeroed data, so they cost address space until they are used, and no
//! call that could be refused makes them. A binary with another allocator never uses any.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

#[cfg(feature = "llvm")]
use crate::llvm_arena::thread_refused_bytes;
use crate::memory::{OutOfMemory, pages};

/// Room for what a thread allocates between a refusal and its next probe, and for what the unwinding allocates.
const WORK_BYTES: usize = 8 << 20;
/// Room for a report of 4096 events with 1 MiB of texts, whose bytes double while they are written.
const REPORT_BYTES: usize = 24 << 20;
/// What a report takes beside its bytes: the events, their texts and every thread's open probes.
const REPORT_BYTES_MIN: usize = 8 << 20;
/// Room for the largest single request of a check, a message or a table that doubles, over sources of some 100 MB.
const SERVER_BYTES_MAX: usize = 256 << 20;
const SERVER_BYTES_MIN: usize = 16 << 20;

const GIVE_UP_LINE: &[u8] = b"nya: internal error: the machine refuses memory, for the crash report too\n";
/// `cli::EXIT_INTERNAL`.
const GIVE_UP_EXIT_CODE: c_int = 4;

// SAFETY: the C library's, with these signatures.
unsafe extern "C" {
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn read(file: c_int, bytes: *mut c_void, count: usize) -> isize;
    fn write(file: c_int, bytes: *const c_void, count: usize) -> isize;
    fn close(file: c_int) -> c_int;
    safe fn getpagesize() -> c_int;
    safe fn _exit(code: c_int) -> !;
}

// ------------------------------------------------------------------------------------------------------- one reserve

/// Free bytes of a reserve, written at their own start, with the offset of the next ones by address, or `NONE`. Offsets
/// and sizes are multiples of `UNIT_BYTES`.
#[derive(Clone, Copy)]
#[repr(C)]
struct FreeRange {
    bytes: usize,
    next: usize,
}

const UNIT_BYTES: usize = size_of::<FreeRange>();
const NONE: usize = usize::MAX;

const _: () = assert!(UNIT_BYTES == 16);

/// The zeroed bytes of a reserve that lies in the executable.
#[repr(C, align(16))]
struct Room<const BYTES: usize>(UnsafeCell<[u8; BYTES]>);

// SAFETY: its reserve alone reads and writes it.
unsafe impl<const BYTES: usize> Sync for Room<BYTES> {}

/// Bytes handed out from their first free range that is large enough. All zeros before its first use, which writes
/// `first_free`.
struct Reserve {
    start: AtomicPtr<u8>,
    bytes: AtomicUsize,
    is_locked: AtomicBool,
    has_begun: Cell<bool>,
    first_free: Cell<usize>,
}

// SAFETY: the cells are read and written under the lock alone, and a block handed out is its owner's.
unsafe impl Sync for Reserve {}

/// Unlocks its reserve when dropped.
struct ReserveLock<'reserve> {
    is_locked: &'reserve AtomicBool,
}

impl Drop for ReserveLock<'_> {
    fn drop(&mut self) {
        self.is_locked.store(false, Ordering::Release);
    }
}

fn units_bytes(bytes: usize) -> Option<usize> {
    bytes.max(1).checked_next_multiple_of(UNIT_BYTES)
}

impl Reserve {
    /// A reserve of no bytes until `room_set`.
    const fn new() -> Self {
        Self::over(null_mut(), 0)
    }

    const fn of_room<const BYTES: usize>(room: &'static Room<BYTES>) -> Self {
        assert!(BYTES.is_multiple_of(UNIT_BYTES));
        Self::over(room.0.get().cast(), BYTES)
    }

    const fn over(start: *mut u8, bytes: usize) -> Self {
        Self {
            start: AtomicPtr::new(start),
            bytes: AtomicUsize::new(bytes),
            is_locked: AtomicBool::new(false),
            has_begun: Cell::new(false),
            first_free: Cell::new(0),
        }
    }

    /// Gives a reserve of no bytes its room, once.
    fn room_set(&self, start: *mut u8, bytes: usize) {
        let _lock = self.lock();
        assert!(self.bytes() == 0, "a reserve has one room");
        self.start.store(start, Ordering::Relaxed);
        self.bytes.store(bytes, Ordering::Relaxed);
    }

    fn start(&self) -> *mut u8 {
        self.start.load(Ordering::Relaxed)
    }

    fn bytes(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }

    fn contains(&self, block: *const u8) -> bool {
        block.addr().wrapping_sub(self.start().addr()) < self.bytes()
    }

    /// Spins, since a mutex of the standard library may allocate and the lock is held for a walk over a short list.
    fn lock(&self) -> ReserveLock<'_> {
        while self.is_locked.swap(true, Ordering::Acquire) {
            std::thread::yield_now();
        }
        if self.bytes() == 0 {
            self.first_free.set(NONE);
        } else if !self.has_begun.replace(true) {
            self.range_write(0, FreeRange { bytes: self.bytes(), next: NONE });
            self.first_free.set(0);
        }
        ReserveLock { is_locked: &self.is_locked }
    }

    /// The free range at `offset`, which its caller found in the list, under the lock.
    fn range_read(&self, offset: usize) -> FreeRange {
        debug_assert!(offset + UNIT_BYTES <= self.bytes());
        // SAFETY: the offset lies inside the reserve and is a multiple of the range's alignment.
        unsafe { self.start().add(offset).cast::<FreeRange>().read() }
    }

    fn range_write(&self, offset: usize, range: FreeRange) {
        debug_assert!(offset + UNIT_BYTES <= self.bytes());
        // SAFETY: as in `range_read`; the bytes are free, so nobody else has them.
        unsafe { self.start().add(offset).cast::<FreeRange>().write(range) }
    }

    /// Makes `next` follow the free range at `previous`, or lead the list where `previous` is `NONE`.
    fn next_set(&self, previous: usize, next: usize) {
        if previous == NONE {
            self.first_free.set(next);
            return;
        }
        let range = self.range_read(previous);
        self.range_write(previous, FreeRange { next, ..range });
    }

    /// A block for `layout`, null where no free range holds one.
    fn take(&self, layout: Layout) -> *mut u8 {
        let Some(bytes) = units_bytes(layout.size()) else { return null_mut() };
        let align = layout.align().max(UNIT_BYTES);
        let _lock = self.lock();
        let mut previous = NONE;
        let mut offset = self.first_free.get();
        while offset != NONE {
            let range = self.range_read(offset);
            let range_end = offset + range.bytes;
            let address = self.start().addr() + offset;
            let block = offset + (address.next_multiple_of(align) - address);
            let Some(block_end) = block.checked_add(bytes).filter(|end| *end <= range_end) else {
                previous = offset;
                offset = range.next;
                continue;
            };
            let mut next = range.next;
            if block_end < range_end {
                self.range_write(block_end, FreeRange { bytes: range_end - block_end, next });
                next = block_end;
            }
            if block > offset {
                self.range_write(offset, FreeRange { bytes: block - offset, next });
                next = offset;
            }
            self.next_set(previous, next);
            // SAFETY: the block lies inside the reserve.
            return unsafe { self.start().add(block) };
        }
        null_mut()
    }

    /// Takes a block of `take` back and joins it with the free ranges beside it.
    fn give_back(&self, block: *mut u8, layout: Layout) {
        let offset = block.addr() - self.start().addr();
        let mut bytes = units_bytes(layout.size()).expect("the block was taken with this size");
        let _lock = self.lock();
        let mut previous = NONE;
        let mut next = self.first_free.get();
        while next < offset {
            previous = next;
            next = self.range_read(next).next;
        }
        if next == offset + bytes {
            let range = self.range_read(next);
            bytes += range.bytes;
            next = range.next;
        }
        if previous != NONE {
            let range = self.range_read(previous);
            if previous + range.bytes == offset {
                self.range_write(previous, FreeRange { bytes: range.bytes + bytes, next });
                return;
            }
        }
        self.range_write(offset, FreeRange { bytes, next });
        self.next_set(previous, offset);
    }
}

// ----------------------------------------------------------------------------------------------- a thread's refusals

static WORK_ROOM: Room<WORK_BYTES> = Room(UnsafeCell::new([0; WORK_BYTES]));
static REPORT_ROOM: Room<REPORT_BYTES> = Room(UnsafeCell::new([0; REPORT_BYTES]));

static WORK: Reserve = Reserve::of_room(&WORK_ROOM);
static REPORT: Reserve = Reserve::of_room(&REPORT_ROOM);
static SERVER: Reserve = Reserve::new();

/// Whether any reserve gave a block, so that a free asks which one it is of only from then on.
static HAS_ANSWERED: AtomicBool = AtomicBool::new(false);

/// Which reserve answers a thread's refused calls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ReserveUse {
    Work,
    Report,
    ReportPart,
    None,
}

thread_local! {
    static USE: Cell<ReserveUse> = const { Cell::new(ReserveUse::Work) };
    /// The bytes of the first call that the work's reserve answered since `refusal_take`; 0 for none.
    static REFUSED_BYTES: Cell<usize> = const { Cell::new(0) };
    /// `unanswered_take`'s bytes in a binary without LLVM's arena, whose C++ half keeps them for both allocators.
    static UNANSWERED_BYTES: Cell<usize> = const { Cell::new(0) };
}

/// Restores, when dropped, which reserve the thread used before.
pub struct ReserveGuard {
    previous: ReserveUse,
}

impl Drop for ReserveGuard {
    fn drop(&mut self) {
        USE.set(self.previous);
    }
}

/// Runs `take`, whose refused calls stay refused and count as no refusal of the thread, for memory it can do without.
pub fn without<Taken, Take>(take: Take) -> Taken
where
    Take: FnOnce() -> Taken,
{
    let _guard = ReserveGuard { previous: USE.replace(ReserveUse::None) };
    take()
}

/// Makes the thread's refused calls draw on the report's reserve until the guard drops, and end the process where that
/// is full.
pub fn report_begin() -> ReserveGuard {
    ReserveGuard { previous: USE.replace(ReserveUse::Report) }
}

/// Whether the reserves have room for a report's fixed parts, asked under `report_begin`. Without it the report is left
/// out and the process goes on.
pub fn report_has_room() -> bool {
    let layout = Layout::new::<[u8; REPORT_BYTES_MIN]>();
    let Some((reserve, block)) = report_answer(layout) else { return false };
    reserve.give_back(block, layout);
    true
}

/// Runs `take` for a part of a report that grows with the run: a call that the report's reserves cannot answer stays
/// refused.
pub fn report_part<Taken, Take>(take: Take) -> Taken
where
    Take: FnOnce() -> Taken,
{
    let _guard = ReserveGuard { previous: USE.replace(ReserveUse::ReportPart) };
    take()
}

/// Maps the reserve that lets a server outlive one request that the work's reserve cannot hold. It takes address space
/// only where the machine gives twice as much, so that the checks keep the most of it, and it is halved until then. The
/// server calls it once, after its threads have started.
pub fn server_reserve_make() {
    let mut bytes = SERVER_BYTES_MAX;
    while bytes >= SERVER_BYTES_MIN {
        if let Some(mapped) = pages::map(2 * bytes) {
            // SAFETY: the second half of the mapping just made, which nothing uses.
            unsafe { pages::unmap(mapped.as_ptr().add(bytes), bytes) };
            SERVER.room_set(mapped.as_ptr(), bytes);
            return;
        }
        bytes /= 2;
    }
}

/// Whether the calling thread's work was refused memory since `refusal_take`.
#[inline]
pub fn is_refused() -> bool {
    REFUSED_BYTES.get() != 0
}

/// What the calling thread was refused first, once. The thread goes on after it, so no abort is named after what it was
/// refused before.
pub fn refusal_take() -> Option<OutOfMemory> {
    let _outlived = unanswered_take();
    refusal_of(REFUSED_BYTES.take())
}

/// The refusal of `wanted_bytes` at this moment; `None` for 0.
pub fn refusal_of(wanted_bytes: usize) -> Option<OutOfMemory> {
    (wanted_bytes != 0).then(|| OutOfMemory { wanted_bytes, taken_bytes: address_space_bytes() })
}

/// Why a thread stopped: the name of the signal, and what `unanswered_take` gave the thread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThreadStop {
    pub signal: &'static str,
    pub refused_bytes: usize,
}

impl ThreadStop {
    /// The refusal the thread aborted for; `None` where another signal stopped it.
    pub fn refusal(self) -> Option<OutOfMemory> {
        if self.signal == "SIGABRT" { refusal_of(self.refused_bytes) } else { None }
    }
}

/// The bytes of the calling thread's last call that stayed refused, of Rust's allocator or of the C one, once; 0 for
/// none. An `abort` that follows is for it, unless the thread outlived it: so it is taken where a part or a call of
/// clang begins and where the work that was refused ends. The signal handler calls this too.
pub extern "C" fn unanswered_take() -> usize {
    unanswered_replace(0)
}

fn unanswered_replace(bytes: usize) -> usize {
    match thread_refused_bytes() {
        Some(kept) => kept.replace(bytes),
        None => UNANSWERED_BYTES.replace(bytes),
    }
}

/// A build without LLVM has no `malloc` of its own that would keep them.
#[cfg(not(feature = "llvm"))]
fn thread_refused_bytes() -> Option<&'static Cell<usize>> {
    None
}

/// The address space the process holds, what a limit on it and the system's own accounting count; 0 where the system
/// does not say.
pub(crate) fn address_space_bytes() -> usize {
    const READ_ONLY_CLOSE_ON_EXEC: c_int = 0o2_000_000;
    let mut text = [0_u8; 64];
    // SAFETY: the path ends in NUL, and the read writes at most the buffer's bytes.
    let count = unsafe {
        let file = open(c"/proc/self/statm".as_ptr(), READ_ONLY_CLOSE_ON_EXEC);
        if file < 0 {
            return 0;
        }
        let count = read(file, text.as_mut_ptr().cast(), text.len());
        close(file);
        count
    };
    let read = &text[..usize::try_from(count).unwrap_or(0)];
    let digits = read.iter().take_while(|byte| byte.is_ascii_digit());
    let pages = digits.fold(0_usize, |pages, digit| pages * 10 + usize::from(digit - b'0'));
    pages * usize::try_from(getpagesize()).unwrap_or(0)
}

/// Ends the process where not even the report has memory.
fn report_give_up() -> ! {
    // SAFETY: the line's own bytes. A write that fails leaves nothing else to say.
    let _written = unsafe { write(2, GIVE_UP_LINE.as_ptr().cast(), GIVE_UP_LINE.len()) };
    _exit(GIVE_UP_EXIT_CODE)
}

/// The block a reserve has for a call the allocator refused, null where the call stays refused.
#[cold]
fn refused_answer(layout: Layout) -> *mut u8 {
    HAS_ANSWERED.store(true, Ordering::Relaxed);
    match USE.get() {
        ReserveUse::None => null_mut(),
        ReserveUse::Report => match report_answer(layout) {
            Some((_, block)) => block,
            None => report_give_up(),
        },
        ReserveUse::ReportPart => report_answer(layout).map_or(null_mut(), |(_, block)| block),
        ReserveUse::Work => refused_answer_work(layout),
    }
}

fn report_answer(layout: Layout) -> Option<(&'static Reserve, *mut u8)> {
    [&REPORT, &SERVER].into_iter().map(|reserve| (reserve, reserve.take(layout))).find(|(_, block)| !block.is_null())
}

fn refused_answer_work(layout: Layout) -> *mut u8 {
    let mut block = WORK.take(layout);
    if block.is_null() {
        block = SERVER.take(layout);
    }
    if block.is_null() {
        unanswered_replace(layout.size());
    } else if REFUSED_BYTES.get() == 0 {
        REFUSED_BYTES.set(layout.size());
    }
    block
}

/// The reserve that gave `block`.
#[inline]
fn reserve_of(block: *const u8) -> Option<&'static Reserve> {
    if !HAS_ANSWERED.load(Ordering::Relaxed) {
        return None;
    }
    [&WORK, &REPORT, &SERVER].into_iter().find(|reserve| reserve.contains(block))
}

// ----------------------------------------------------------------------------------------------------- the allocator

/// The allocator `Inner` with the reserves behind it, for the binary `nya` alone.
pub struct ReservedAllocator<Inner>(pub Inner);

// SAFETY: a block is `Inner`'s, or one of a reserve, which holds the layout; the reserve's address range tells which.
// No call unwinds.
unsafe impl<Inner> GlobalAlloc for ReservedAllocator<Inner>
where
    Inner: GlobalAlloc,
{
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's promise.
        let block = unsafe { self.0.alloc(layout) };
        if block.is_null() { refused_answer(layout) } else { block }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's promise.
        let block = unsafe { self.0.alloc_zeroed(layout) };
        if !block.is_null() {
            return block;
        }
        let block = refused_answer(layout);
        if !block.is_null() {
            // SAFETY: the reserve gave the layout's bytes.
            unsafe { block.write_bytes(0, layout.size()) };
        }
        block
    }

    #[inline]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        match reserve_of(block) {
            Some(reserve) => reserve.give_back(block, layout),
            // SAFETY: the caller's promise, and the block is `Inner`'s.
            None => unsafe { self.0.dealloc(block, layout) },
        }
    }

    #[inline]
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if reserve_of(block).is_none() {
            // SAFETY: the caller's promise, and the block is `Inner`'s.
            let moved = unsafe { self.0.realloc(block, layout, size) };
            if !moved.is_null() {
                return moved;
            }
        }
        // SAFETY: the caller promises a size that makes a layout with the old alignment. The copy stays inside both
        // blocks, and the old one is freed once, only after the copy.
        unsafe {
            let moved = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !moved.is_null() {
                moved.copy_from_nonoverlapping(block, layout.size().min(size));
                self.dealloc(block, layout);
            }
            moved
        }
    }
}

#[cfg(test)]
mod tests {
    use std::alloc::System;

    use super::*;

    const RESERVE_BYTES: usize = 64 << 10;

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).expect("a layout of a test")
    }

    /// Blocks of random sizes and alignments never overlap, and the reserve is whole once all are back.
    #[test]
    fn a_reserve_hands_out_blocks_that_do_not_overlap_and_is_whole_again() {
        static ROOM: Room<RESERVE_BYTES> = Room(UnsafeCell::new([0; RESERVE_BYTES]));
        let reserve = Reserve::of_room(&ROOM);
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % bound).expect("a small number")
        };
        let mut blocks: Vec<(*mut u8, Layout, u8)> = Vec::new();
        for step in 0..4_000_usize {
            let wanted = layout(random(900), 1 << random(9));
            if random(5) < 3 {
                let block = reserve.take(wanted);
                if !block.is_null() {
                    assert!(block.addr().is_multiple_of(wanted.align()));
                    let fill = u8::try_from(step % 251).expect("a remainder of 251");
                    // SAFETY: the reserve gave the layout's bytes.
                    unsafe { block.write_bytes(fill, wanted.size()) };
                    blocks.push((block, wanted, fill));
                }
            } else if !blocks.is_empty() {
                let (block, taken, fill) = blocks.swap_remove(random(blocks.len() as u64));
                // SAFETY: the block is still the test's.
                let bytes = unsafe { std::slice::from_raw_parts(block, taken.size()) };
                assert!(bytes.iter().all(|byte| *byte == fill), "another block wrote into this one");
                reserve.give_back(block, taken);
            }
        }
        for (block, taken, _) in blocks {
            reserve.give_back(block, taken);
        }
        let whole = reserve.take(layout(RESERVE_BYTES, 16));
        assert_eq!(whole, reserve.start(), "the free ranges did not join again");
        assert!(reserve.take(layout(1, 1)).is_null(), "a full reserve gives nothing");
    }

    /// An allocator that refuses what is larger than its number.
    struct RefusingAbove(usize);

    // SAFETY: the system's allocator, or null, which refuses.
    unsafe impl GlobalAlloc for RefusingAbove {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's promise.
            if layout.size() > self.0 { null_mut() } else { unsafe { System.alloc(layout) } }
        }

        unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
            // SAFETY: the caller's promise.
            unsafe { System.dealloc(block, layout) }
        }
    }

    /// A refused call of the work is answered and kept for the thread's next probe, one inside `without` is not, and a
    /// block that moves in and out of the reserve keeps its bytes.
    #[test]
    fn a_refused_call_is_answered_from_the_reserve_and_told_once() {
        let allocator = ReservedAllocator(RefusingAbove(100));
        // SAFETY: each block is used within its layout and freed once.
        unsafe {
            let small = allocator.alloc(layout(80, 8));
            assert!(!WORK.contains(small));
            assert!(!is_refused());
            small.write_bytes(7, 80);
            let grown = allocator.realloc(small, layout(80, 8), 5_000);
            assert!(WORK.contains(grown));
            assert!(is_refused());
            let shrunk = allocator.realloc(grown, layout(5_000, 8), 60);
            assert!(!WORK.contains(shrunk));
            assert!(std::slice::from_raw_parts(shrunk, 60).iter().all(|byte| *byte == 7));
            allocator.dealloc(shrunk, layout(60, 8));
            let refusal = refusal_take().expect("the thread was refused");
            assert_eq!(refusal.wanted_bytes, 5_000);
            assert!(refusal.taken_bytes > 1 << 20, "{refusal}");
            assert_eq!(refusal_take(), None);
            assert!(without(|| allocator.alloc(layout(5_000, 8))).is_null());
            assert!(!is_refused());
            let report = report_begin();
            let zeroed = allocator.alloc_zeroed(layout(5_000, 64));
            assert!(REPORT.contains(zeroed));
            assert!(!is_refused());
            assert!(std::slice::from_raw_parts(zeroed, 5_000).iter().all(|byte| *byte == 0));
            drop(report);
            allocator.dealloc(zeroed, layout(5_000, 64));
            assert!(allocator.alloc(layout(WORK_BYTES + 1, 8)).is_null());
            assert_eq!(unanswered_take(), WORK_BYTES + 1);
            assert_eq!(unanswered_take(), 0, "it is taken once");
            let stop = ThreadStop { signal: "SIGSEGV", refused_bytes: WORK_BYTES + 1 };
            assert_eq!(stop.refusal(), None, "a bad access is no refusal");
            assert!(allocator.alloc(layout(WORK_BYTES + 1, 8)).is_null());
            assert_eq!(refusal_take(), None);
            assert_eq!(unanswered_take(), 0, "the thread outlived it");
            server_reserve_make();
            let large = allocator.alloc(layout(WORK_BYTES + 1, 8));
            assert!(SERVER.contains(large));
            assert_eq!(refusal_take().map(|refusal| refusal.wanted_bytes), Some(WORK_BYTES + 1));
            allocator.dealloc(large, layout(WORK_BYTES + 1, 8));
            let _report = report_begin();
            let large = allocator.alloc(layout(REPORT_BYTES + 1, 8));
            assert!(SERVER.contains(large), "a report larger than its reserve draws on the server's");
            assert!(report_part(|| allocator.alloc(layout(SERVER_BYTES_MAX + 1, 8))).is_null());
            assert!(report_has_room());
            let kept = [REPORT_BYTES, SERVER.bytes() - REPORT_BYTES - UNIT_BYTES].map(|bytes| {
                let block = allocator.alloc(layout(bytes, 8));
                assert!(!block.is_null());
                (block, layout(bytes, 8))
            });
            assert!(!report_has_room());
            for (block, layout) in kept {
                allocator.dealloc(block, layout);
            }
            allocator.dealloc(large, layout(REPORT_BYTES + 1, 8));
        }
    }
}
