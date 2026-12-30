//! The Rust half of LLVM's arena, `llvm_arena.cpp`, COMPILER_SPEC, The memory system: the arena's settings, one part's
//! use of its thread's slices, and the counters a run reads.
//!
//! The C++ half is linked into a binary that asks for it alone, since its `malloc` answers every call of the process:
//! a binary that does not link it never has the arena, and pays nothing for it. Its calls are one table of its own,
//! `nya_arena_functions`, which a binary that links it exports and this crate looks up by name, so that no symbol of it
//! is named here and no binary is made to link it by this crate.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};

#[path = "../arena_counts.rs"]
mod arena_counts;

pub use arena_counts::ArenaCounts;

use crate::reserve::unanswered_take;

/// Two under `protect`, used in turn, so that the last part's slice is unreadable during this one.
pub const SLICES_PER_THREAD: usize = 2;

/// The calls of `llvm_arena.cpp`, in the order of its `ArenaFunctions`. `slices_per_thread` is 0 while the arena is off,
/// else the slices a thread uses: two under `protect`, in turn.
#[repr(C)]
struct ArenaFunctions {
    enable: extern "C" fn(slices: u32, protect: c_int, forget: c_int, stats: c_int) -> c_int,
    slices_per_thread: extern "C" fn() -> c_int,
    forgets: extern "C" fn() -> c_int,
    refused_bytes: extern "C" fn() -> *const Cell<usize>,
    counts: extern "C" fn(out: *mut ArenaCounts),
    counter_offset: extern "C" fn(name: *const c_char) -> isize,
    slice_take: extern "C" fn() -> c_int,
    slice_give: unsafe extern "C" fn(index: c_int),
    open: unsafe extern "C" fn(index: c_int),
    empty: unsafe extern "C" fn(index: c_int),
    image_save: unsafe extern "C" fn(index: c_int),
    close: unsafe extern "C" fn(index: c_int),
}

// SAFETY: glibc's own, with this signature; a null handle looks through the whole process.
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// The calls, where the binary links the C++ half and exports its table.
fn functions() -> Option<&'static ArenaFunctions> {
    static FOUND: OnceLock<Option<&'static ArenaFunctions>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        // SAFETY: the name is a C string, and a table found under it is the C++ half's constant, which outlives the
        // process.
        unsafe { dlsym(null_mut(), c"nya_arena_functions".as_ptr()).cast::<ArenaFunctions>().as_ref() }
    })
}

/// What a binary asks of the arena when it turns it on, `arena_enable`. `slices` is the count to reserve, 256 MiB of
/// address space each and none of it used until a part takes it; `protect` poisons a closed slice and makes it
/// unreadable until its next turn, and a block that outlived its part aborts; `forget` leaves LLVM's teardown of a part
/// undone, and the slice's reset frees what it held; `stats` prints the counters to standard error when the process
/// ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaSettings {
    pub slices: u32,
    pub protect: bool,
    pub forget: bool,
    pub stats: bool,
}

/// Turns the arena on for the process, once and before any thread generates code, and says whether it stands: not in a
/// binary that does not link the C++ half. Only a binary whose Rust allocator is not the C one may call it: a Rust block
/// made during a part would lie in its slice.
pub fn arena_enable(settings: ArenaSettings) -> bool {
    let stands = functions().is_some_and(|functions| {
        (functions.enable)(settings.slices, settings.protect.into(), settings.forget.into(), settings.stats.into()) != 0
    });
    REFUSED.store(!stands, Ordering::Relaxed);
    stands
}

/// Keeps `settings` for `arena_prepared_enable`, so that a command that generates no code reserves nothing.
pub fn arena_prepare(settings: ArenaSettings) {
    let _kept_before = PREPARED.set(settings);
}

/// `SLICES_PER_THREAD`, the least that `protect` works with.
const SLICES_PROTECTED_MIN: u32 = 2;
const _: () = assert!(SLICES_PROTECTED_MIN as usize == SLICES_PER_THREAD);

static PREPARED: OnceLock<ArenaSettings> = OnceLock::new();

/// Turns the arena on with the settings `arena_prepare` kept, once: before the parts go to the workers, since the
/// mapping is tried at twice its size and would leave another part too little for that moment. Where the machine
/// refuses the slices, half as many are asked for, down to those of one thread, and a thread that then finds none runs
/// its parts on the system's allocator.
pub fn arena_prepared_enable() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(mut settings) = PREPARED.get().copied() else { return };
        let slices_min = if settings.protect { SLICES_PROTECTED_MIN } else { 1 };
        while !arena_enable(settings) && settings.slices > slices_min {
            settings.slices = (settings.slices / 2).max(slices_min);
        }
    });
}

/// Where the C++ half keeps the bytes of the calling thread's last call that stayed refused; `None` without it.
pub(crate) fn thread_refused_bytes() -> Option<&'static Cell<usize>> {
    // SAFETY: a word of the calling thread, zeroed at its start, that no other reads. The reference cannot leave the
    // thread, and both halves only load and store through it.
    functions().map(|functions| unsafe { &*(functions.refused_bytes)() })
}

/// Whether the last `arena_enable` found no arena to turn on.
pub fn arena_is_refused() -> bool {
    REFUSED.load(Ordering::Relaxed)
}

static REFUSED: AtomicBool = AtomicBool::new(false);
/// Whether `arena_counters_take` has reported it.
static REFUSED_IS_COUNTED: AtomicBool = AtomicBool::new(false);

/// What every counter gained since the last call, and `refused` as 1 once where `arena_enable` was refused: the build puts
/// them in the trace as counters, so a run's arena is read from its trace and not from the line that `stats` prints. All
/// 0 in a binary without the arena.
pub fn arena_counters_take() -> ArenaCounts {
    let mut gained = ArenaCounts::default();
    if let Some(functions) = functions() {
        (functions.counts)(&raw mut gained);
    }
    let refused = arena_is_refused() && !REFUSED_IS_COUNTED.swap(true, Ordering::Relaxed);
    ArenaCounts { refused: u64::from(refused), ..gained }
}

/// The slices of a thread, given back when it ends; what machines they hold is memory of theirs alone.
struct ThreadSlices {
    taken: Vec<TakenSlice>,
    turn: usize,
}

struct TakenSlice {
    index: c_int,
    image_stands: bool,
}

const _: () = assert!(size_of::<TakenSlice>() == 8);

impl Drop for ThreadSlices {
    fn drop(&mut self) {
        if let Some(functions) = functions() {
            for slice in &self.taken {
                // SAFETY: the slice is this thread's and closed, since the thread ends outside every part.
                unsafe { (functions.slice_give)(slice.index) };
            }
        }
    }
}

thread_local! {
    static SLICES: RefCell<ThreadSlices> = const { RefCell::new(ThreadSlices { taken: Vec::new(), turn: 0 }) };
}

/// The calling thread's arena while one part has it open. Dropped, it closes the arena and resets the slice: to its image
/// where the part kept it, else to nothing. `turn` says which of the thread's slices the part has, the one the machine
/// kept for it lies in; `image_stands`, whether the slice holds the image of a machine made by an earlier part; and
/// `forgets`, whether the part leaves LLVM's teardown undone.
pub struct ArenaPart {
    functions: &'static ArenaFunctions,
    index: c_int,
    pub turn: usize,
    pub image_stands: bool,
    pub forgets: bool,
    image_keeps: bool,
    _thread: PhantomData<*const ()>,
}

impl ArenaPart {
    /// `None` where the process runs without the arena, or no slice is left.
    pub fn open() -> Option<Self> {
        let _outlived = unanswered_take();
        let functions = functions()?;
        let count = usize::try_from((functions.slices_per_thread)())
            .ok()
            .filter(|count| (1..=SLICES_PER_THREAD).contains(count))?;
        SLICES.with_borrow_mut(|slices| {
            while slices.taken.len() < count {
                match (functions.slice_take)() {
                    -1 => return None,
                    index => slices.taken.push(TakenSlice { index, image_stands: false }),
                }
            }
            let turn = slices.turn % count;
            slices.turn += 1;
            let slice = &slices.taken[turn];
            // SAFETY: the slice is this thread's, and the C++ half refuses to open one while another is open.
            unsafe { (functions.open)(slice.index) };
            Some(Self {
                functions,
                index: slice.index,
                turn,
                image_stands: slice.image_stands,
                forgets: (functions.forgets)() != 0,
                image_keeps: false,
                _thread: PhantomData,
            })
        })
    }

    /// Forgets the image and the machine that lay in it; its caller forgot the machine.
    pub fn empty(&self) {
        // SAFETY: the slice is open here, and its caller forgot the machine that lay in it.
        unsafe { (self.functions.empty)(self.index) };
    }

    /// Keeps the slice as it stands, the machine alone in it, for the parts to come.
    pub fn image_save(&self) {
        // SAFETY: the slice is open here and holds the machine alone.
        unsafe { (self.functions.image_save)(self.index) };
    }

    /// The part succeeded: closing puts the image back.
    pub fn image_keep(&mut self) {
        self.image_keeps = true;
    }
}

impl Drop for ArenaPart {
    fn drop(&mut self) {
        if !self.image_keeps {
            // SAFETY: the slice is open here, and the part that failed dropped or forgot its machine.
            unsafe { (self.functions.empty)(self.index) };
        }
        SLICES.with_borrow_mut(|slices| slices.taken[self.turn].image_stands = self.image_keeps);
        // SAFETY: the slice is open here, and nothing of the part is left that anyone reads.
        unsafe { (self.functions.close)(self.index) };
    }
}

/// glibc's allocator under its internal names, which the arena does not answer: the Rust allocator of the tests that run
/// a part, so that no block of Rust's lies in a slice, as mimalloc keeps it in `nya`.
#[cfg(test)]
pub(crate) struct GlibcAllocator;

/// Turns the arena on in this test binary, with `protect`, so that every part the tests run is on a slice, and each block
/// that outlives its part aborts. The binary links the arena, `build.rs`, under the `arena` feature.
#[cfg(test)]
pub(crate) fn arena_test_enable() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // A test thread keeps its slices until it ends, and libtest runs as many at once as `--test-threads`,
        // `RUST_TEST_THREADS` or the host's cores say; a test may start a thread of its own that opens a part, so twice
        // that many threads hold two slices each, whatever the host's core count, and a part never finds none.
        let platform = harness::sim::Platform::real();
        let arguments = platform.environment.arguments().unwrap_or_default();
        let flagged = arguments.iter().find_map(|argument| argument.strip_prefix("--test-threads="));
        let following = arguments.iter().skip_while(|argument| *argument != "--test-threads").nth(1);
        let named = platform.environment.variable("RUST_TEST_THREADS");
        let threads = flagged.or(following.map(String::as_str)).map(str::to_owned).or(named);
        let threads: usize =
            threads.and_then(|count| count.parse().ok()).unwrap_or_else(|| platform.environment.thread_count());
        let slices = u32::try_from((threads * 2 + 2) * SLICES_PER_THREAD).unwrap_or(u32::MAX);
        let settings = ArenaSettings { slices, protect: true, forget: false, stats: false };
        // Not in a binary that does not link the arena, where the parts that run are on the system's allocator.
        arena_enable(settings);
    });
}

#[cfg(test)]
mod glibc {
    use std::alloc::{GlobalAlloc, Layout};
    use std::ffi::c_void;

    use super::GlibcAllocator;

    // SAFETY: glibc's own, with these signatures.
    unsafe extern "C" {
        fn __libc_calloc(count: usize, size: usize) -> *mut c_void;
        fn __libc_memalign(alignment: usize, size: usize) -> *mut c_void;
        fn __libc_realloc(block: *mut c_void, size: usize) -> *mut c_void;
        fn __libc_free(block: *mut c_void);
    }

    // SAFETY: each call is glibc's own, which keeps the layout's alignment and the block's identity.
    unsafe impl GlobalAlloc for GlibcAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: glibc takes any size and a power of two.
            unsafe { __libc_memalign(layout.align().max(16), layout.size()).cast() }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if layout.align() <= 16 {
                // SAFETY: glibc takes any size, and aligns to 16.
                return unsafe { __libc_calloc(1, layout.size()).cast() };
            }
            // SAFETY: the block is `size` bytes long where there is one.
            unsafe {
                let block = self.alloc(layout);
                if !block.is_null() {
                    block.write_bytes(0, layout.size());
                }
                block
            }
        }

        unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            if layout.align() <= 16 {
                // SAFETY: the block is glibc's.
                return unsafe { __libc_realloc(block.cast(), size).cast() };
            }
            // SAFETY: the new layout keeps a valid alignment, and the copy stays inside both blocks.
            unsafe {
                let moved = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
                if !moved.is_null() {
                    moved.copy_from_nonoverlapping(block, layout.size().min(size));
                    self.dealloc(block, layout);
                }
                moved
            }
        }

        unsafe fn dealloc(&self, block: *mut u8, _layout: Layout) {
            // SAFETY: the block is glibc's.
            unsafe { __libc_free(block.cast()) }
        }
    }
}

#[cfg(all(test, feature = "arena"))]
mod tests {
    //! In process: blocks of every size keep their bytes, a pointer that survives its part's reset is unreadable, and a
    //! function static is made once by one of a hundred threads. The allocator of Rust in this binary is glibc's under
    //! its internal names, `memory.rs`'s counting allocator over `GlibcAllocator`, which the arena does not answer.

    use std::alloc::{GlobalAlloc, Layout};
    use std::ffi::{c_int, c_void};
    use std::hint::black_box;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use harness::jobs::{Executor, ThreadExecutor};

    use super::{
        ArenaCounts, ArenaPart, ArenaSettings, arena_counters_take, arena_enable, arena_test_enable, functions,
        unanswered_take,
    };

    // SAFETY: the C library's and the C++ runtime's, which `llvm_arena.cpp` defines with these signatures.
    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn calloc(count: usize, size: usize) -> *mut c_void;
        fn realloc(block: *mut c_void, size: usize) -> *mut c_void;
        fn aligned_alloc(alignment: usize, size: usize) -> *mut c_void;
        fn posix_memalign(block: *mut *mut c_void, alignment: usize, size: usize) -> c_int;
        fn free(block: *mut c_void);
        fn __cxa_guard_acquire(guard: *mut u64) -> c_int;
        fn __cxa_guard_release(guard: *mut u64);
        fn pipe(descriptors: *mut c_int) -> c_int;
        fn write(descriptor: c_int, bytes: *const c_void, count: usize) -> isize;
        fn close(descriptor: c_int) -> c_int;
    }

    struct Block {
        bytes: *mut u8,
        size: usize,
        fill: u8,
    }

    const _: () = assert!(size_of::<Block>() == 24);

    impl Block {
        fn fill(bytes: *mut c_void, size: usize, fill: u8) -> Self {
            assert!(!bytes.is_null());
            // SAFETY: the allocator gave `size` bytes.
            unsafe { bytes.cast::<u8>().write_bytes(fill, size) };
            Self { bytes: bytes.cast(), size, fill }
        }

        fn holds(&self, size: usize) -> bool {
            // SAFETY: the block lives, and `size` is at most its own.
            unsafe { std::slice::from_raw_parts(self.bytes, size) }.iter().all(|byte| *byte == self.fill)
        }
    }

    /// Whether the kernel reads the byte at `address`: a write to a pipe from unreadable memory answers `EFAULT`
    /// where a load would fault.
    fn is_readable(address: *const u8) -> bool {
        let mut descriptors = [0 as c_int; 2];
        // SAFETY: `descriptors` holds the two the call writes; the write reads one byte.
        unsafe {
            assert_eq!(pipe(descriptors.as_mut_ptr()), 0);
            let written = write(descriptors[1], address.cast(), 1);
            close(descriptors[0]);
            close(descriptors[1]);
            written == 1
        }
    }

    /// Each counter lies in the C++ struct where the Rust one has it: the order of the fields has one source, the offsets
    /// that `llvm_arena.cpp` reports under their names, so a swap fails here even among counters that stay 0.
    #[test]
    fn the_counters_lie_where_the_rust_struct_has_them() {
        macro_rules! offsets {
            ($($field:ident),*) => {
                [$((stringify!($field), core::mem::offset_of!(ArenaCounts, $field))),*]
            };
        }
        let offsets = offsets![
            parts,
            slices,
            no_slice,
            spilled_calls,
            spilled_bytes,
            foreign_frees,
            foreign_reallocs,
            peak_pages,
            images,
            image_bytes,
            guards,
            once_calls,
            thread_exits,
            refused
        ];
        assert_eq!(offsets.len() * size_of::<u64>(), size_of::<ArenaCounts>(), "a field of the struct is not listed");
        let offset_of = functions().expect("the arena is linked").counter_offset;
        for (name, offset) in offsets {
            let name = std::ffi::CString::new(name).expect("a field name holds no NUL");
            assert_eq!(offset_of(name.as_ptr()), isize::try_from(offset).expect("an offset fits"), "{name:?}");
        }
        assert_eq!(offset_of(c"no_such_counter".as_ptr()), -1);
    }

    /// `posix_memalign` leaves `*block` as it was where it fails, as glibc and POSIX do: with `ENOMEM` for a size nothing
    /// holds and with `EINVAL` for an alignment that is no power of two, or is under a pointer's size.
    #[test]
    fn posix_memalign_leaves_its_result_alone_where_it_fails() {
        const ENOMEM: c_int = 12;
        const EINVAL: c_int = 22;
        let mut marker = 0_u8;
        let kept: *mut c_void = (&raw mut marker).cast();
        for (alignment, size, error) in
            [(64, usize::MAX, ENOMEM), (0, 16, EINVAL), (3, 16, EINVAL), (size_of::<*mut c_void>() / 2, 16, EINVAL)]
        {
            let mut block = kept;
            // SAFETY: `block` is a pointer's place that the call writes to only on success.
            let code = unsafe { posix_memalign(&raw mut block, alignment, size) };
            assert_eq!((code, block), (error, kept), "alignment {alignment}, size {size}");
        }
    }

    /// Runs `body` in a child process of this test binary, the one test `name` alone, where the arena is not on yet, and
    /// returns at once in the parent after the child's success; the way `memory.rs` runs its handle-limit test.
    fn in_child<Body>(name: &str, body: Body)
    where
        Body: FnOnce(),
    {
        const CHILD: &str = "NYA_ARENA_TEST_CHILD";
        let platform = harness::sim::Platform::real();
        if platform.environment.variable(CHILD).is_some() {
            return body();
        }
        let command = harness::sim::ProcessCommand {
            program: platform.environment.executable_path().expect("the test has a path"),
            arguments: ["--exact", &format!("llvm_arena::tests::{name}"), "--test-threads=1"].map(str::to_owned).into(),
            directory: None,
            environment: vec![(CHILD.to_owned(), "1".to_owned())],
        };
        let output = platform.processes.run(&crate::process::core_limited(&command)).expect("the test runs itself");
        assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stdout));
    }

    /// A refused `nya_arena_enable` keeps nothing it obtained: asking for more address space than there is makes the mapping
    /// fail, and the table of slices that was made first must be given back, so the bytes glibc holds in blocks of its own
    /// are as they were and a later, smaller call still turns the arena on. glibc's `mallinfo2` is the witness.
    #[test]
    fn a_refused_enable_gives_back_what_it_obtained() {
        /// glibc's `struct mallinfo2`, whose `hblkhd` is the bytes of the blocks it mapped for large requests.
        #[repr(C)]
        struct MallInfo {
            arena: usize,
            ordblks: usize,
            smblks: usize,
            hblks: usize,
            hblkhd: usize,
            rest: [usize; 5],
        }
        unsafe extern "C" {
            safe fn mallinfo2() -> MallInfo;
        }
        in_child("a_refused_enable_gives_back_what_it_obtained", || {
            // 2^20 slices of 256 MiB are 256 TiB: no mapping, but a table of 32 MiB that glibc maps for itself.
            let before = mallinfo2().hblkhd;
            let refused = ArenaSettings { slices: 1 << 20, protect: false, forget: false, stats: false };
            assert!(!arena_enable(refused));
            assert!(mallinfo2().hblkhd.abs_diff(before) < 1 << 20, "the refused enable kept a table of slices");
            assert!(arena_enable(ArenaSettings { slices: 4, ..refused }), "the arena does not turn on after a refusal");
        });
    }

    /// Sets the soft limit on the process's address space; the hard one stays.
    fn address_space_limit(bytes: u64) {
        const RLIMIT_AS: c_int = 9;
        unsafe extern "C" {
            fn setrlimit(resource: c_int, limits: *const [u64; 2]) -> c_int;
        }
        // SAFETY: the limits are the soft and the hard one.
        assert_eq!(unsafe { setrlimit(RLIMIT_AS, &[bytes, u64::MAX]) }, 0);
    }

    /// Under a limit the arena takes its slices alone, and only where it leaves as much to the rest of the build.
    #[test]
    fn a_limit_leaves_a_build_as_much_as_the_arena_takes() {
        in_child("a_limit_leaves_a_build_as_much_as_the_arena_takes", || {
            const SLICE_BYTES: usize = 256 << 20;
            let held = crate::reserve::address_space_bytes;
            let before = held();
            let one_slice = ArenaSettings { slices: 1, protect: false, forget: false, stats: false };
            address_space_limit((before + (520 << 20)) as u64);
            assert!(!arena_enable(one_slice), "one slice took {} bytes", held() - before);
            assert!(held() - before < 1 << 20, "the refused arena kept {} bytes", held() - before);
            address_space_limit((before + 3 * SLICE_BYTES + (1 << 20)) as u64);
            assert!(arena_enable(one_slice));
            assert!(held() - before < SLICE_BYTES + (1 << 20), "one slice took {} bytes", held() - before);
            drop(ArenaPart::open().expect("the slice is left"));
        });
    }

    /// The first small call that glibc refuses is answered from the spare, as glibc itself needs it.
    #[test]
    fn a_small_call_that_glibc_refuses_is_answered_from_the_spare() {
        unsafe extern "C" {
            fn __libc_malloc(bytes: usize) -> *mut c_void;
        }
        in_child("a_small_call_that_glibc_refuses_is_answered_from_the_spare", || {
            let held = crate::reserve::address_space_bytes() as u64;
            address_space_limit(held);
            // SAFETY: the blocks are kept until the process ends.
            unsafe {
                while !__libc_malloc(1_000).is_null() {}
                while !__libc_malloc(16).is_null() {}
                let answered = [malloc(1_000), malloc(1_000)];
                address_space_limit(u64::MAX);
                assert!(answered.iter().all(|block| !block.is_null()), "{answered:?}");
            }
        });
    }

    /// A block has its alignment once the slice is full too, when the system's allocator gives it.
    #[test]
    fn a_full_slice_keeps_the_alignment_it_is_asked_for() {
        in_child("a_full_slice_keeps_the_alignment_it_is_asked_for", || {
            arena_enable(ArenaSettings { slices: 1, protect: false, forget: false, stats: false });
            let part = ArenaPart::open().expect("a slice is left");
            // SAFETY: the arena is open, and no block is read, written or freed before the process ends.
            unsafe {
                // A block of half a slice has room once beside the arena itself, and those of a page fill what is left.
                for bytes in [64 << 20, 1 << 20, 64 << 10, 4 << 10] {
                    for _ in 0..(256 << 20) / bytes {
                        black_box(malloc(bytes));
                    }
                }
                for alignment in (5..=16).map(|power| 1_usize << power) {
                    for size in [1, 48, 100, 5_000, 40_000, 200_000] {
                        // A block of glibc's own before each, so that none is aligned by chance.
                        black_box(malloc(24));
                        let block = aligned_alloc(alignment, size);
                        assert!(!block.is_null());
                        assert_eq!(block as usize % alignment, 0, "alignment {alignment}, size {size}");
                    }
                }
            }
            drop(part);
            assert!(arena_counters_take().spilled_calls > 0, "the slice was never full");
        });
    }

    /// Whatever LLVM or clang asked for last and was refused, inside a part and outside one, is there for the report of
    /// the abort that follows.
    #[test]
    fn a_refused_call_of_the_c_family_is_kept_for_the_report() {
        // More than the address space of a process, and another size for each call.
        const WANTED_BYTES: usize = 1 << 47;
        unsafe extern "C" {
            fn calloc(count: usize, bytes: usize) -> *mut c_void;
            fn realloc(block: *mut c_void, bytes: usize) -> *mut c_void;
        }
        in_child("a_refused_call_of_the_c_family_is_kept_for_the_report", || {
            let refused_each = || {
                // SAFETY: each call is refused, so it gives no block and leaves the small one as it is.
                unsafe {
                    assert!(black_box(malloc(WANTED_BYTES + 1)).is_null());
                    assert_eq!(unanswered_take(), WANTED_BYTES + 1);
                    assert!(black_box(calloc(2, WANTED_BYTES + 2)).is_null());
                    assert_eq!(unanswered_take(), 2 * (WANTED_BYTES + 2));
                    assert!(black_box(aligned_alloc(64, WANTED_BYTES + 64)).is_null());
                    assert_eq!(unanswered_take(), WANTED_BYTES + 64);
                    let small = black_box(malloc(24));
                    assert!(black_box(realloc(small, WANTED_BYTES + 3)).is_null());
                    assert_eq!(unanswered_take(), WANTED_BYTES + 3);
                    free(small);
                }
            };
            assert_eq!(unanswered_take(), 0);
            refused_each();
            arena_test_enable();
            let part = ArenaPart::open().expect("a slice is left");
            refused_each();
            drop(part);
        });
    }

    /// What the crash funnel says a thread was refused that ran `work` and then met `abort`, 0 for nothing.
    #[cfg(feature = "signal")]
    fn abort_refused_bytes(work: fn()) -> usize {
        harness::jobs::detached_thread_start("stopped", move || {
            work();
            std::process::abort();
        })
        .expect("a thread starts");
        // On a thread of its own, since the wait blocks the signals of the thread and of those it starts.
        let stop = harness::jobs::deep_stack_run(crate::signal_wait).expect("the thread stops");
        assert_eq!(stop.signal, "SIGABRT");
        let named = stop.refusal().map_or(0, |refusal| refusal.wanted_bytes);
        assert_eq!(named, stop.refused_bytes);
        named
    }

    /// An abort is named after the memory its own thread was refused last, and after none that the thread outlived or
    /// another thread was refused, in Rust's allocator as in the C one.
    #[cfg(feature = "signal")]
    #[test]
    fn an_abort_is_named_after_a_refusal_of_its_own_thread_that_it_did_not_outlive() {
        const WANTED_BYTES: usize = 1 << 47;
        fn c_refused() {
            // SAFETY: the call is refused, so it gives no block.
            assert!(black_box(unsafe { malloc(WANTED_BYTES) }).is_null());
        }
        fn rust_refused() {
            let allocator = crate::reserve::ReservedAllocator(super::GlibcAllocator);
            let layout = Layout::from_size_align(WANTED_BYTES + 1, 8).expect("a layout of a test");
            // SAFETY: the call is refused, so it gives no block.
            assert!(black_box(unsafe { allocator.alloc(layout) }).is_null());
        }
        fn part_run() {
            drop(ArenaPart::open().expect("a slice is left"));
        }
        in_child("an_abort_is_named_after_a_refusal_of_its_own_thread_that_it_did_not_outlive", || {
            arena_test_enable();
            let _watch = crate::SignalWatch::install().expect("the handler is installed");
            let mut wrong = Vec::new();
            let mut check = |name: &str, work: fn(), wanted_bytes: usize| {
                let named = abort_refused_bytes(work);
                if named != wanted_bytes {
                    wrong.push(format!("{name}: {named} bytes, not {wanted_bytes}"));
                }
            };
            check("no refusal", || {}, 0);
            check("a refusal of C", c_refused, WANTED_BYTES);
            check("a refusal of Rust", rust_refused, WANTED_BYTES + 1);
            c_refused();
            check("a refusal of C on another thread", || {}, 0);
            rust_refused();
            check("a refusal of Rust on another thread", || {}, 0);
            let outlived_c = || {
                c_refused();
                part_run();
            };
            check("a refusal of C before a part", outlived_c, 0);
            let outlived_rust = || {
                rust_refused();
                part_run();
            };
            check("a refusal of Rust before a part", outlived_rust, 0);
            let caught = || {
                rust_refused();
                let _ended = crate::reserve::refusal_take();
            };
            check("a refusal whose work ended", caught, 0);
            let escaped = || {
                let _part = ArenaPart::open();
                rust_refused();
                // The arena itself aborts, for the part inside a part.
                part_run();
            };
            check("a refusal before the arena's own abort", escaped, 0);
            assert!(wrong.is_empty(), "{wrong:#?}");
        });
    }

    /// clang is refused the copy it makes of a file: it aborts, and the report names the copy's bytes.
    #[cfg(all(feature = "signal", feature = "clang"))]
    #[test]
    fn a_refused_copy_of_a_header_aborts_with_its_bytes() {
        use crate::clang::{HeaderFile, header_read};
        const HEADER_BYTES: usize = 64 << 20;
        in_child("a_refused_copy_of_a_header_aborts_with_its_bytes", || {
            let _watch = crate::SignalWatch::install().expect("the handler is installed");
            let named = abort_refused_bytes(|| {
                let bytes: Arc<[u8]> = vec![b' '; HEADER_BYTES].into();
                let held = crate::reserve::address_space_bytes();
                address_space_limit((held + HEADER_BYTES / 2) as u64);
                let arguments = ["-triple", "x86_64-unknown-linux-gnu", "-fsyntax-only", "-x", "c", "-I", "/include"];
                header_read("/include/large.h", "/include", &arguments.map(str::to_owned), &|path| match path {
                    "/include" => HeaderFile::Directory,
                    "/include/large.h" => HeaderFile::File(bytes.clone()),
                    _ => HeaderFile::Missing,
                });
            });
            assert!((HEADER_BYTES..HEADER_BYTES + (1 << 20)).contains(&named), "{named} bytes");
        });
    }

    /// Slices that a limit has no room for are halved until they fit, before any part runs.
    #[test]
    fn slices_that_do_not_fit_a_limit_are_halved_until_they_do() {
        const SLICE_BYTES: usize = 256 << 20;
        in_child("slices_that_do_not_fit_a_limit_are_halved_until_they_do", || {
            let held = crate::reserve::address_space_bytes;
            let before = held();
            // Room for the mapping of two slices, twice as much and one more, and not for that of four.
            address_space_limit((before + 5 * SLICE_BYTES + (1 << 20)) as u64);
            super::arena_prepare(ArenaSettings { slices: 9, protect: false, forget: false, stats: false });
            super::arena_prepared_enable();
            assert!(!super::arena_is_refused());
            let taken = held() - before;
            assert!((2 * SLICE_BYTES..2 * SLICE_BYTES + (1 << 20)).contains(&taken), "{taken} bytes");
        });
    }

    /// An alignment that is no power of two is rounded up to one, as glibc's `memalign` does: 48 gives a block of 64. The
    /// block it gets is a power of two in size, so this held before; the test keeps it so.
    #[test]
    fn an_alignment_that_is_no_power_of_two_is_rounded_up() {
        arena_test_enable();
        let part = ArenaPart::open().expect("a slice is left");
        for (alignment, wanted) in [(48, 64), (96, 128), (3 << 10, 4 << 10), (20_000, 32_768)] {
            for size in [1, 100, 5_000, 40_000] {
                // SAFETY: the arena is open, so the block lies in the slice; it is freed once.
                unsafe {
                    let block = aligned_alloc(alignment, size);
                    assert_eq!(block as usize % wanted, 0, "alignment {alignment}, size {size}");
                    free(block);
                }
            }
        }
        drop(part);
    }

    /// `realloc` of a block of a part that is over, to size 0, is one free of it: counted once, as a foreign free, and not
    /// as a foreign realloc as well.
    #[test]
    fn a_foreign_realloc_to_nothing_is_counted_once() {
        in_child("a_foreign_realloc_to_nothing_is_counted_once", || {
            arena_enable(ArenaSettings { slices: 4, protect: false, forget: false, stats: false });
            let part = ArenaPart::open().expect("a slice is left");
            // SAFETY: the arena is open, so the block lies in the slice.
            let block = unsafe { malloc(64) };
            drop(part);
            let part = ArenaPart::open().expect("a slice is left");
            // SAFETY: the part that made the block is over, which the arena meets and counts; nothing reads the block.
            let _ = black_box(unsafe { realloc(block, 0) });
            drop(part);
            let counts = arena_counters_take();
            assert_eq!((counts.foreign_frees, counts.foreign_reallocs), (1, 0));
        });
    }

    /// Blocks of every size and alignment keep what was written into them, whatever is taken, grown and freed beside.
    #[test]
    fn blocks_hold_their_bytes_over_random_calls() {
        arena_test_enable();
        for seed in 1..=40_u64 {
            let mut blocks: Vec<Block> = Vec::new();
            let part = ArenaPart::open().expect("a slice is left");
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut random = |bound: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % bound as u64) as usize
            };
            for step in 0..20_000_usize {
                let size = match random(100) {
                    0 => random(3 << 20),
                    1..=9 => random(40_000),
                    _ => random(700),
                };
                let fill = u8::try_from(step % 251).expect("a remainder of 251 fits a byte") + 1;
                // SAFETY: every block handed on is live, and is freed once.
                unsafe {
                    match random(10) {
                        0..=3 => blocks.push(Block::fill(malloc(size), size, fill)),
                        4 => {
                            let bytes = calloc(size, 1).cast::<u8>();
                            assert!((0..size).all(|index| *bytes.add(index) == 0), "calloc gave used bytes");
                            blocks.push(Block::fill(bytes.cast(), size, fill));
                        }
                        5 => {
                            let alignment = 1 << (4 + random(9));
                            let bytes = aligned_alloc(alignment, size);
                            assert_eq!(bytes as usize % alignment, 0, "{alignment}");
                            blocks.push(Block::fill(bytes, size, fill));
                        }
                        6 if !blocks.is_empty() => {
                            let block = blocks.swap_remove(random(blocks.len()));
                            let size = size.max(1);
                            let moved = realloc(block.bytes.cast(), size);
                            let kept = Block { bytes: moved.cast(), size, fill: block.fill };
                            assert!(kept.holds(size.min(block.size)), "realloc lost bytes");
                            blocks.push(Block::fill(moved, size, block.fill));
                        }
                        _ if !blocks.is_empty() => {
                            let block = blocks.swap_remove(random(blocks.len()));
                            assert!(block.holds(block.size), "a block of {} bytes changed", block.size);
                            free(block.bytes.cast());
                        }
                        _ => {}
                    }
                }
            }
            for block in blocks {
                assert!(block.holds(block.size), "a block of {} bytes changed", block.size);
                // SAFETY: the block is live, and freed once.
                unsafe { free(block.bytes.cast()) };
            }
            drop(part);
        }
        let counts = arena_counters_take();
        assert_eq!((counts.no_slice, counts.spilled_calls), (0, 0));
    }

    /// A pointer that survives its part's reset faults at once: the slice is unreadable until its next turn, and the
    /// next part of the thread, on its other slice, reads the same pointer no more.
    #[test]
    fn a_block_of_a_part_that_is_over_is_unreadable() {
        arena_test_enable();
        let part = ArenaPart::open().expect("a slice is left");
        // SAFETY: the arena is open, so the block lies in the slice; it is not freed or used again.
        let block = unsafe { malloc(64) }.cast::<u8>();
        assert!(is_readable(block), "the block is readable during its part");
        drop(part);
        assert!(!is_readable(block), "the block is unreadable after its part");
        let next = ArenaPart::open().expect("a slice is left");
        assert!(!is_readable(block), "the block stays unreadable in the next part, on the other slice");
        drop(next);
        let again = ArenaPart::open().expect("a slice is left");
        assert!(is_readable(block), "the slice is readable again at its own turn");
        drop(again);
    }

    /// A hundred jobs on sixteen threads at one function static: one makes it, and none goes on before it stands.
    #[test]
    fn one_thread_makes_a_static_and_the_others_wait() {
        for _ in 0..50 {
            let guard = Arc::new(AtomicU64Cell::default());
            let made = Arc::new(AtomicU32::new(0));
            ThreadExecutor::new(16).run(Box::new(move |spawner| {
                for _ in 0..100 {
                    let (guard, made) = (guard.clone(), made.clone());
                    spawner.spawn(Box::new(move |_| {
                        // SAFETY: the guard outlives the job, and the one that acquired it releases it.
                        unsafe {
                            if __cxa_guard_acquire(guard.0.get()) != 0 {
                                std::thread::yield_now();
                                made.fetch_add(1, Ordering::Relaxed);
                                __cxa_guard_release(guard.0.get());
                            }
                        }
                        assert_eq!(made.load(Ordering::Relaxed), 1);
                    }));
                }
            }));
        }
    }

    #[derive(Default)]
    struct AtomicU64Cell(std::cell::UnsafeCell<u64>);
    // SAFETY: only the guard functions touch it, atomically.
    unsafe impl Sync for AtomicU64Cell {}
}
