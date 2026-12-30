// LLVM's arena, COMPILER_SPEC, The memory system. The C malloc family of the process, defined here: while a codegen part
// has the arena open on its thread, a call is answered from the thread's slice; every other call goes to glibc under
// its internal names. A part's end resets its slice to the image of the target machine that lives in it, or to nothing.
// State LLVM makes once for the process is made with the arena paused, at three doors: function statics,
// `pthread_once` and thread-local destructors. The file is linked only into a binary that asks for it, `nya_arena_functions`,
// and `nya_arena_enable` is called once by one whose Rust allocator is not the C one: nothing is answered from a slice
// before it.
//
// With `protect` a closed slice is poisoned and unreadable until its next turn, so a pointer that survives its part
// faults, and a free or a realloc of such a block aborts. With `forget` the caller leaves LLVM's teardown undone.

#include <atomic>
#include <cerrno>
#include <climits>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <linux/futex.h>
#include <pthread.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

extern "C" {
void *__libc_malloc(size_t) noexcept;
void *__libc_calloc(size_t, size_t) noexcept;
void *__libc_realloc(void *, size_t) noexcept;
void *__libc_memalign(size_t, size_t) noexcept;
void __libc_free(void *) noexcept;
}

namespace {

constexpr size_t SLICE_BYTES = size_t{256} << 20;
constexpr size_t PAGE_SHIFT = 16;
constexpr size_t PAGE_BYTES = size_t{1} << PAGE_SHIFT;
constexpr uint32_t PAGE_COUNT = SLICE_BYTES / PAGE_BYTES;
constexpr size_t UNIT = 16;
constexpr uint32_t CLASS_COUNT = 36;
constexpr size_t CLASS_BYTES_MAX = 16 << 10;
constexpr uint32_t RUN_CLASS = CLASS_COUNT; // and up: the class of a page where a run of 2^(class - 36) pages starts
constexpr uint32_t RUN_COUNT = 13;
constexpr unsigned char POISON = 0xAA;

// At the front of its slice, so that an image or a reset covers it.
struct Arena {
    uint32_t top_page;
    char *free_block[CLASS_COUNT + RUN_COUNT]; // the first free block or run, which holds the next; null for none
    char *bump[CLASS_COUNT];
    char *bump_end[CLASS_COUNT];
    uint8_t page_class[PAGE_COUNT];
};
static_assert(sizeof(Arena) <= PAGE_BYTES);

struct Extent { // bytes of the slice that hold blocks when its image is saved
    uint32_t offset, bytes;
};

struct Slice { // what is known of a slice outside it
    std::atomic<bool> taken;
    bool is_protected;
    char *image; // the extents' bytes, one after the other
    Extent *extents;
    uint32_t extent_count;
};

// The counters: one list makes the enum, the names the `stats` line prints and the fields of `ArenaCounts`, the struct that
// `llvm_arena.rs` reads whole, so that the C++ side holds one order and adding a counter here moves no other. The
// last counter, `refused`, only Rust sets: here it stays 0. The build defines `NYA_ARENA_COUNTS_BYTES` as the size of
// the Rust struct, `arena_counts.rs`, and the C++ one is held equal to it below.
#define COUNTERS(X)                                                                                                    \
    X(PARTS, parts) X(SLICES, slices) X(NO_SLICE, no_slice) X(SPILLED_CALLS, spilled_calls)                           \
    X(SPILLED_BYTES, spilled_bytes) X(FOREIGN_FREES, foreign_frees) X(FOREIGN_REALLOCS, foreign_reallocs)             \
    X(PEAK_PAGES, peak_pages) X(IMAGES, images) X(IMAGE_BYTES, image_bytes) X(GUARDS, guards)                         \
    X(ONCE_CALLS, once_calls) X(THREAD_EXITS, thread_exits) X(REFUSED, refused)

#define COUNTER_ENUMERATOR(upper, lower) upper,
enum Counter : int { COUNTERS(COUNTER_ENUMERATOR) COUNTER_COUNT };
#define COUNTER_NAME(upper, lower) #lower,
const char *const COUNTER_NAMES[COUNTER_COUNT] = {COUNTERS(COUNTER_NAME)};
#define COUNTER_FIELD(upper, lower) uint64_t lower;
struct ArenaCounts {
    COUNTERS(COUNTER_FIELD)
};
static_assert(sizeof(ArenaCounts) == COUNTER_COUNT * sizeof(uint64_t));
static_assert(sizeof(ArenaCounts) == NYA_ARENA_COUNTS_BYTES, "arena_counts.rs and llvm_arena.cpp count differently");
std::atomic<uint64_t> counters[COUNTER_COUNT];

void count(Counter counter, uint64_t amount = 1) { counters[counter].fetch_add(amount, std::memory_order_relaxed); }

// The range's other globals are written before `range_bytes` is stored with release and read only after a load of it
// with acquire, so `nya_arena_enable` may run on any thread while others call `free`: 0 until the range is mapped, so
// that no pointer lies in it.
char *range_base = nullptr;
std::atomic<size_t> range_bytes{0};
Slice *slices = nullptr;
bool mode_protect, mode_forget;

#define THREAD_STATE static thread_local __attribute__((tls_model("initial-exec")))
THREAD_STATE Arena *open_arena;
THREAD_STATE Arena *paused_arena;
THREAD_STATE uint32_t pause_depth;
// The bytes of the thread's last call that stayed refused, of this family or of Rust's allocator, which writes them
// here too: 0 once the thread went on without the memory. LLVM and clang end the process for most of theirs by an
// `abort`.
THREAD_STATE size_t refused_bytes;

constexpr uint32_t class_units(uint32_t size_class) {
    if (size_class < 8) return size_class + 1;
    uint32_t doubling = (size_class - 8) / 4, quarter = (size_class - 8) % 4;
    return (8u << doubling) + (quarter + 1) * (2u << doubling);
}

constexpr size_t TABLE_BYTES_MAX = 1024;
struct Classes {
    uint32_t bytes[CLASS_COUNT];
    uint8_t of_units[TABLE_BYTES_MAX / UNIT + 1]; // the class of a size in units, rounded up
    constexpr Classes() : bytes(), of_units() {
        for (uint32_t size_class = 0; size_class < CLASS_COUNT; size_class++)
            bytes[size_class] = class_units(size_class) * UNIT;
        uint32_t size_class = 0;
        for (uint32_t units = 0; units <= TABLE_BYTES_MAX / UNIT; units++) {
            if (units * UNIT > bytes[size_class]) size_class++;
            of_units[units] = uint8_t(size_class);
        }
    }
};
constexpr Classes CLASSES;
static_assert(CLASSES.bytes[CLASS_COUNT - 1] == CLASS_BYTES_MAX);

inline uint32_t size_class_find(size_t size) {
    if (__builtin_expect(size <= TABLE_BYTES_MAX, 1)) return CLASSES.of_units[(size + UNIT - 1) / UNIT];
    size_t last = size - 1;
    uint32_t bit = 63 - __builtin_clzll(last);
    return 8 + (bit - 7) * 4 + uint32_t((last >> (bit - 2)) & 3);
}

inline char *slice_base(Arena *arena) { return reinterpret_cast<char *>(arena); }
inline Arena *arena_at(int index) { return reinterpret_cast<Arena *>(range_base + size_t(index) * SLICE_BYTES); }

// ------------------------------------------------------------------------------------------- blocks of one slice

// `pages` as one run, or 0 where the slice is full.
uint32_t pages_take(Arena *arena, uint32_t pages, uint8_t page_class) {
    if (pages > PAGE_COUNT - arena->top_page) return 0;
    uint32_t page = arena->top_page;
    arena->top_page = page + pages;
    arena->page_class[page] = page_class;
    return page;
}

__attribute__((noinline)) void *class_page_begin(Arena *arena, uint32_t size_class) {
    uint32_t page = pages_take(arena, 1, uint8_t(size_class));
    if (page == 0) return nullptr;
    char *block = slice_base(arena) + size_t{page} * PAGE_BYTES;
    arena->bump[size_class] = block + CLASSES.bytes[size_class];
    arena->bump_end[size_class] = block + PAGE_BYTES;
    return block;
}

__attribute__((noinline)) void *run_alloc(Arena *arena, size_t size) {
    if (size > SLICE_BYTES / 2) return nullptr;
    size_t pages = (size + PAGE_BYTES - 1) / PAGE_BYTES;
    uint32_t power = pages == 1 ? 0 : 64 - __builtin_clzll(pages - 1);
    if (char *run = arena->free_block[RUN_CLASS + power]) {
        arena->free_block[RUN_CLASS + power] = *reinterpret_cast<char **>(run);
        return run;
    }
    uint32_t page = pages_take(arena, 1u << power, uint8_t(RUN_CLASS + power));
    return page == 0 ? nullptr : slice_base(arena) + size_t{page} * PAGE_BYTES;
}

// Null where the slice has no room for it.
inline void *block_alloc(Arena *arena, size_t size) {
    if (__builtin_expect(size > CLASS_BYTES_MAX, 0)) return run_alloc(arena, size);
    uint32_t size_class = size_class_find(size);
    if (char *block = arena->free_block[size_class]) {
        arena->free_block[size_class] = *reinterpret_cast<char **>(block);
        return block;
    }
    char *block = arena->bump[size_class];
    size_t bytes = CLASSES.bytes[size_class];
    if (__builtin_expect(size_t(arena->bump_end[size_class] - block) >= bytes, 1)) {
        arena->bump[size_class] = block + bytes;
        return block;
    }
    return class_page_begin(arena, size_class);
}

__attribute__((cold, noinline)) void *refused(size_t size) {
    refused_bytes = size;
    return nullptr;
}

// What a full slice cannot give comes from glibc, with the alignment the caller asked for.
__attribute__((noinline)) void *spill(size_t alignment, size_t size) {
    count(SPILLED_CALLS);
    count(SPILLED_BYTES, size);
    void *block = alignment <= UNIT ? __libc_malloc(size) : __libc_memalign(alignment, size);
    return block ? block : refused(size);
}

inline bool in_range(const void *pointer) {
    size_t bytes = range_bytes.load(std::memory_order_acquire);
    return bytes != 0 && size_t(static_cast<const char *>(pointer) - range_base) < bytes;
}

inline Arena *arena_of(const void *pointer) {
    size_t offset = size_t(static_cast<const char *>(pointer) - range_base);
    return reinterpret_cast<Arena *>(range_base + (offset & ~(SLICE_BYTES - 1)));
}

inline uint32_t page_class_of(Arena *arena, const void *block) {
    return arena->page_class[size_t(static_cast<const char *>(block) - slice_base(arena)) >> PAGE_SHIFT];
}

inline size_t block_bytes(Arena *arena, const void *block) {
    uint32_t page_class = page_class_of(arena, block);
    return page_class < RUN_CLASS ? CLASSES.bytes[page_class] : PAGE_BYTES << (page_class - RUN_CLASS);
}

inline void block_free(Arena *arena, void *block) {
    char **list = &arena->free_block[page_class_of(arena, block)];
    *static_cast<char **>(block) = *list;
    *list = static_cast<char *>(block);
}

// Whether a block of the slice lies past what the part has taken, so that it is one of an earlier part of the slice: a
// pointer that survived its reset and is freed in the next part of the same slice. A cheap part of that, which `protect`
// completes by making the slice unreadable between parts.
inline bool is_stale(Arena *arena, const void *block) {
    return (static_cast<const char *>(block) - slice_base(arena)) >> PAGE_SHIFT >= arena->top_page;
}

// Whether the slice is the calling thread's, its part still running, though a door may have it paused.
inline bool is_own(Arena *arena) { return arena == open_arena || arena == paused_arena; }

// Kept back on glibc's heap from the start: glibc registers a thread-local destructor with a `calloc` whose refusal it
// takes for fatal, so the first refused call gives this back and asks once more.
constexpr size_t SPARE_BYTES = 64 << 10;
std::atomic<void *> spare;

__attribute__((constructor)) void spare_take() { spare.store(__libc_malloc(SPARE_BYTES)); }

bool spare_give(size_t wanted) {
    if (wanted >= SPARE_BYTES) return false;
    void *kept = spare.exchange(nullptr);
    __libc_free(kept);
    return kept != nullptr;
}

[[noreturn]] void escape_abort(const char *message) {
    (void)!write(STDERR_FILENO, message, strlen(message));
    refused_bytes = 0; // of a call the thread outlived, which this abort is not for
    abort();
}

// A block of a part that is over was freed or grown: counted, and an abort under `protect`.
__attribute__((noinline)) void foreign_block(Counter counter, const char *message) {
    count(counter);
    if (mode_protect) escape_abort(message);
}

// ----------------------------------------------------------------------------------------------- pausing at a door

struct Pause {
    explicit Pause(Counter door) {
        if (open_arena) count(door);
        begin();
    }
    ~Pause() { end(); }
    static void begin() {
        if (pause_depth++ == 0) {
            paused_arena = open_arena;
            open_arena = nullptr;
        }
    }
    static void end() {
        if (--pause_depth == 0) {
            open_arena = paused_arena;
            paused_arena = nullptr;
        }
    }
};

template <typename Function> Function *next_find(const char *name, std::atomic<Function *> &kept) {
    Function *found = kept.load(std::memory_order_acquire);
    if (!found) {
        found = reinterpret_cast<Function *>(dlsym(RTLD_NEXT, name));
        if (!found) abort();
        kept.store(found, std::memory_order_release);
    }
    return found;
}

// ------------------------------------------------------------------------------------------------ slices and images

void counters_print() {
    fprintf(stderr, "llvm arena:");
    for (int counter = 0; counter < COUNTER_COUNT; counter++)
        fprintf(stderr, " %s %llu", COUNTER_NAMES[counter], (unsigned long long)counters[counter].load());
    fprintf(stderr, "\n");
}

void arena_empty(Arena *arena) {
    memset(arena, 0, offsetof(Arena, page_class));
    arena->top_page = 1;
}

// Room for a part of an image on glibc's heap; a machine without its image cannot go on.
void *image_alloc(size_t size) {
    void *block = __libc_malloc(size);
    if (block) return block;
    refused(size);
    abort();
}

void image_drop(Slice &slice) {
    __libc_free(slice.image);
    __libc_free(slice.extents);
    slice.image = nullptr;
    slice.extents = nullptr;
    slice.extent_count = 0;
}

// What a page that begins a run or holds blocks has used: all of it, but for the page its class still fills.
size_t page_used_bytes(Arena *arena, uint32_t page) {
    uint32_t page_class = arena->page_class[page];
    if (page_class >= RUN_CLASS) return PAGE_BYTES << (page_class - RUN_CLASS);
    char *begin = slice_base(arena) + size_t{page} * PAGE_BYTES;
    return arena->bump_end[page_class] == begin + PAGE_BYTES ? size_t(arena->bump[page_class] - begin) : PAGE_BYTES;
}

// `bytes` at a multiple of a slice, only where twice as much could be mapped, so that a limit leaves the rest of the
// build as much as the arena takes.
char *range_map(size_t bytes) {
    size_t mapped_bytes = 2 * bytes + SLICE_BYTES;
    void *mapped =
        mmap(nullptr, mapped_bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
    if (mapped == MAP_FAILED) return nullptr;
    char *start = static_cast<char *>(mapped);
    size_t before = -reinterpret_cast<uintptr_t>(mapped) & (SLICE_BYTES - 1);
    if (before) munmap(start, before);
    munmap(start + before + bytes, mapped_bytes - before - bytes);
    return start + before;
}

int futex(std::atomic<int> *word, int operation, int value) {
    return int(syscall(SYS_futex, word, operation | FUTEX_PRIVATE_FLAG, value, nullptr, nullptr, 0));
}

constexpr int GUARD_DONE = 1, GUARD_PENDING = 1 << 8, GUARD_WAITING = 1 << 16;

void guard_end(uint64_t *guard, int value) {
    auto *word = reinterpret_cast<std::atomic<int> *>(guard);
    if (word->exchange(value, std::memory_order_acq_rel) & GUARD_WAITING) futex(word, FUTEX_WAKE, INT_MAX);
    Pause::end();
}

} // namespace

// ----------------------------------------------------------------------------------------- the facade's interface

extern "C" {

// Whether the arena stands, set once before any thread runs a part; 0 where the range cannot be mapped.
int nya_arena_enable(uint32_t slices_wanted, int protect, int forget, int stats) {
    if (range_bytes.load(std::memory_order_acquire) != 0 || slices_wanted == 0) return range_bytes.load() != 0;
    size_t bytes = size_t{slices_wanted} * SLICE_BYTES;
    void *table = __libc_calloc(slices_wanted, sizeof(Slice));
    char *base = table ? range_map(bytes) : nullptr;
    if (!base) {
        __libc_free(table);
        return 0;
    }
    slices = static_cast<Slice *>(table);
    range_base = base;
    mode_protect = protect;
    mode_forget = forget;
    if (stats) atexit(counters_print);
    range_bytes.store(bytes, std::memory_order_release);
    return 1;
}

int nya_arena_slices_per_thread() { return range_bytes.load(std::memory_order_acquire) == 0 ? 0 : mode_protect ? 2 : 1; }
int nya_arena_forgets() { return mode_forget; }
size_t *nya_arena_refused_bytes() { return &refused_bytes; }

// What every counter gained since the last call, into `out`, a `uint64_t` for each field of `ArenaCounts` in its order.
void nya_arena_counts_take(ArenaCounts *out) {
    static std::atomic<uint64_t> taken[COUNTER_COUNT];
    auto *fields = reinterpret_cast<uint64_t *>(out);
    for (int counter = 0; counter < COUNTER_COUNT; counter++) {
        uint64_t now = counters[counter].load(std::memory_order_relaxed);
        fields[counter] = now - taken[counter].exchange(now, std::memory_order_relaxed);
    }
}

// Where the counter called `name` lies in `ArenaCounts`, which `llvm_arena.rs`'s tests hold to its own struct, or -1.
long nya_arena_counter_offset(const char *name) {
#define COUNTER_OFFSET(upper, lower) if (!strcmp(name, #lower)) return offsetof(ArenaCounts, lower);
    COUNTERS(COUNTER_OFFSET)
    return -1;
}

// A slice for the calling thread, or -1.
int nya_arena_slice_take() {
    for (uint32_t index = 0; index < range_bytes.load(std::memory_order_relaxed) / SLICE_BYTES; index++) {
        bool free = false;
        if (slices[index].taken.compare_exchange_strong(free, true)) {
            arena_empty(arena_at(int(index)));
            count(SLICES);
            return int(index);
        }
    }
    count(NO_SLICE);
    return -1;
}

void nya_arena_slice_give(int index) {
    Slice &slice = slices[index];
    char *base = slice_base(arena_at(index));
    if (slice.is_protected) mprotect(base, SLICE_BYTES, PROT_READ | PROT_WRITE);
    madvise(base, SLICE_BYTES, MADV_DONTNEED);
    image_drop(slice);
    slice.is_protected = false;
    slice.taken.store(false);
}

void nya_arena_open(int index) {
    Slice &slice = slices[index];
    if (open_arena || pause_depth) escape_abort("llvm arena: a part opened inside a part\n");
    if (slice.is_protected) {
        mprotect(arena_at(index), SLICE_BYTES, PROT_READ | PROT_WRITE);
        slice.is_protected = false;
    }
    count(PARTS);
    open_arena = arena_at(index);
}

// Forgets the slice's image and its machine with it.
void nya_arena_empty(int index) {
    image_drop(slices[index]);
    arena_empty(arena_at(index));
}

// Keeps the slice as it stands for the closings to come.
void nya_arena_image_save(int index) {
    Slice &slice = slices[index];
    Arena *arena = arena_at(index);
    slice.extents = static_cast<Extent *>(image_alloc(size_t{arena->top_page} * sizeof(Extent)));
    // The arena itself, with the classes of the pages the image holds.
    slice.extents[0] = {0, uint32_t(offsetof(Arena, page_class) + arena->top_page)};
    slice.extent_count = 1;
    size_t bytes = slice.extents[0].bytes;
    for (uint32_t page = 1; page < arena->top_page;) {
        size_t used = page_used_bytes(arena, page);
        slice.extents[slice.extent_count++] = {uint32_t(page * PAGE_BYTES), uint32_t(used)};
        bytes += used;
        uint32_t page_class = arena->page_class[page];
        page += page_class >= RUN_CLASS ? 1u << (page_class - RUN_CLASS) : 1;
    }
    slice.image = static_cast<char *>(image_alloc(bytes));
    char *copy = slice.image;
    for (uint32_t extent = 0; extent < slice.extent_count; extent++) {
        memcpy(copy, slice_base(arena) + slice.extents[extent].offset, slice.extents[extent].bytes);
        copy += slice.extents[extent].bytes;
    }
    count(IMAGES);
    count(IMAGE_BYTES, bytes);
}

// Ends the part: the slice goes back to its image or to nothing, unreadable until its next turn under `protect`.
void nya_arena_close(int index) {
    Slice &slice = slices[index];
    Arena *arena = arena_at(index);
    char *base = slice_base(arena);
    open_arena = nullptr;
    uint32_t pages = arena->top_page;
    uint64_t peak = counters[PEAK_PAGES].load(std::memory_order_relaxed);
    while (peak < pages && !counters[PEAK_PAGES].compare_exchange_weak(peak, pages)) {}
    if (mode_protect) memset(base, POISON, size_t{pages} * PAGE_BYTES);
    if (slice.image) {
        const char *copy = slice.image;
        for (uint32_t extent = 0; extent < slice.extent_count; extent++) {
            memcpy(base + slice.extents[extent].offset, copy, slice.extents[extent].bytes);
            copy += slice.extents[extent].bytes;
        }
    } else {
        arena_empty(arena);
    }
    if (mode_protect) {
        mprotect(base, SLICE_BYTES, PROT_NONE);
        slice.is_protected = true;
    }
}

// ------------------------------------------------------------------------------------------- the C malloc family

__attribute__((visibility("default"))) void *malloc(size_t size) noexcept {
    Arena *arena = open_arena;
    if (__builtin_expect(arena != nullptr, 1)) {
        void *block = block_alloc(arena, size);
        return __builtin_expect(block != nullptr, 1) ? block : spill(UNIT, size);
    }
    void *block = __libc_malloc(size);
    if (__builtin_expect(block != nullptr, 1)) return block;
    if (spare_give(size)) block = __libc_malloc(size);
    return block ? block : refused(size);
}

__attribute__((visibility("default"))) void free(void *block) noexcept {
    if (!in_range(block)) return __libc_free(block);
    Arena *arena = arena_of(block);
    if (__builtin_expect(!is_own(arena) || is_stale(arena, block), 0))
        return foreign_block(FOREIGN_FREES, "llvm arena: a free of a block of a part that is over\n");
    block_free(arena, block);
}

__attribute__((visibility("default"))) void *calloc(size_t number, size_t size) noexcept {
    size_t bytes;
    if (__builtin_mul_overflow(number, size, &bytes)) {
        errno = ENOMEM;
        return refused(SIZE_MAX);
    }
    if (!open_arena) {
        void *block = __libc_calloc(number, size);
        if (__builtin_expect(block != nullptr, 1)) return block;
        if (spare_give(bytes)) block = __libc_calloc(number, size);
        return block ? block : refused(bytes);
    }
    void *block = malloc(bytes);
    return block ? memset(block, 0, bytes) : nullptr;
}

__attribute__((visibility("default"))) void *realloc(void *block, size_t size) noexcept {
    if (!block) return malloc(size);
    // A block of glibc's stays there, whoever asks: it may be state that outlives the part.
    if (!in_range(block)) {
        void *moved = __libc_realloc(block, size);
        return moved || size == 0 ? moved : refused(size);
    }
    if (size == 0) {
        free(block); // counted there, once, if the block is of a part that is over
        return nullptr;
    }
    Arena *arena = arena_of(block);
    bool own = is_own(arena) && !is_stale(arena, block);
    if (!own) foreign_block(FOREIGN_REALLOCS, "llvm arena: a realloc of a block of a part that is over\n");
    size_t before = block_bytes(arena, block);
    if (own && size <= before && size > before / 2) return block;
    void *moved = malloc(size);
    if (!moved) return nullptr;
    memcpy(moved, block, size < before ? size : before);
    if (own) block_free(arena, block);
    return moved;
}

__attribute__((visibility("default"))) void *memalign(size_t alignment, size_t size) noexcept {
    if (!open_arena || alignment > PAGE_BYTES) {
        void *block = __libc_memalign(alignment, size);
        return block ? block : refused(size);
    }
    if (alignment <= UNIT) return malloc(size);
    // The block is a power of two in size and so in alignment, at least `alignment` rounded up to one, as glibc gives.
    size_t larger = size > alignment ? size : alignment;
    if (larger <= CLASS_BYTES_MAX) larger = size_t{1} << (64 - __builtin_clzll(larger - 1));
    void *block = block_alloc(open_arena, larger);
    return block ? block : spill(alignment, size);
}

__attribute__((visibility("default"), alias("memalign"))) void *aligned_alloc(size_t alignment, size_t size) noexcept;

__attribute__((visibility("default"))) int posix_memalign(void **block, size_t alignment, size_t size) noexcept {
    if (alignment < sizeof(void *) || (alignment & (alignment - 1))) return EINVAL;
    void *found = memalign(alignment, size);
    if (found) *block = found;
    return found ? 0 : ENOMEM;
}

__attribute__((visibility("default"))) size_t malloc_usable_size(void *block) noexcept {
    if (!block) return 0;
    if (in_range(block)) return block_bytes(arena_of(block), block);
    static std::atomic<size_t (*)(void *)> next;
    return next_find("malloc_usable_size", next)(block);
}

// ------------------------------------------------------------------------------- the doors of state LLVM keeps

// The Itanium C++ ABI's guards of function statics, in libstdc++'s own layout, since a guard may meet either.
__attribute__((visibility("default"))) int __cxa_guard_acquire(uint64_t *guard) {
    auto *word = reinterpret_cast<std::atomic<int> *>(guard);
    for (;;) {
        int seen = 0;
        if (word->compare_exchange_strong(seen, GUARD_PENDING, std::memory_order_acq_rel)) {
            if (open_arena) count(GUARDS);
            Pause::begin();
            return 1;
        }
        if (seen == GUARD_DONE) return 0;
        if (seen == GUARD_PENDING &&
            !word->compare_exchange_strong(seen, GUARD_PENDING | GUARD_WAITING, std::memory_order_acq_rel)) {
            if (seen == GUARD_DONE) return 0;
            if (seen == 0) continue;
        }
        futex(word, FUTEX_WAIT, GUARD_PENDING | GUARD_WAITING);
    }
}

__attribute__((visibility("default"))) void __cxa_guard_release(uint64_t *guard) noexcept { guard_end(guard, GUARD_DONE); }
__attribute__((visibility("default"))) void __cxa_guard_abort(uint64_t *guard) noexcept { guard_end(guard, 0); }

__attribute__((visibility("default"))) int pthread_once(pthread_once_t *control, void (*routine)()) {
    static std::atomic<int (*)(pthread_once_t *, void (*)())> next;
    constexpr int ONCE_DONE = 2; // glibc's __PTHREAD_ONCE_DONE
    if (__atomic_load_n(control, __ATOMIC_ACQUIRE) & ONCE_DONE) return 0;
    Pause pause(ONCE_CALLS);
    return next_find("pthread_once", next)(control, routine);
}

__attribute__((visibility("default"))) int __cxa_thread_atexit_impl(void (*destroy)(void *), void *object,
                                                                   void *library) {
    static std::atomic<int (*)(void (*)(void *), void *, void *)> next;
    Pause pause(THREAD_EXITS);
    return next_find("__cxa_thread_atexit_impl", next)(destroy, object, library);
}

} // extern "C"

// ------------------------------------------------------------------------------------------ handing the calls over

// What `llvm_arena.rs` calls, by its `ArenaFunctions`, found by the name of `nya_arena_functions` among the dynamic
// symbols of the binary: it names no symbol of this file, so that a binary that does not link it, which only a `-u` of
// that symbol does, never has this `malloc`.
struct ArenaFunctions {
    int (*enable)(uint32_t, int, int, int);
    int (*slices_per_thread)();
    int (*forgets)();
    size_t *(*refused_bytes)();
    void (*counts)(ArenaCounts *);
    long (*counter_offset)(const char *);
    int (*slice_take)();
    void (*slice_give)(int);
    void (*open)(int);
    void (*empty)(int);
    void (*image_save)(int);
    void (*close)(int);
};

extern "C" __attribute__((visibility("default"), used)) const ArenaFunctions nya_arena_functions = {
    nya_arena_enable,         nya_arena_slices_per_thread, nya_arena_forgets,    nya_arena_refused_bytes,
    nya_arena_counts_take,    nya_arena_counter_offset,    nya_arena_slice_take, nya_arena_slice_give,
    nya_arena_open,           nya_arena_empty,             nya_arena_image_save, nya_arena_close};
