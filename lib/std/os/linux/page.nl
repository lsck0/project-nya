//! Address space and the pages behind it. `std/os/page` is the module over it.
scope page;

const code := scope "std/os/linux/code";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";

const PROTECTION_NONE: s32 = 0;
const PROTECTION_READ_WRITE: s32 = 3;

/// Private, anonymous, and without a swap reservation, so nothing is charged before a commit.
const MAP_FLAGS: s32 = 0x4022;

const ADVICE_RANDOM: s32 = 1;
const ADVICE_DROP: s32 = 4;
const ADVICE_SMALL_PAGES: s32 = 15;

const HUGE_PAGES_DISABLE: s32 = 41;

/// Pages one residence call inspects, so its answer fits the frame.
const RESIDENCE_BATCH: u64 = 1024;

@c_import(.{ library = "c" })
const mmap: fn(address: ?*mut u8, count: u64, protection: s32, flags: s32, file: s32, offset: s64) -> *mut u8;

@c_import(.{ library = "c" })
const munmap: fn(address: *mut u8, count: u64) -> s32;

@c_import(.{ library = "c" })
const mprotect: fn(address: *mut u8, count: u64, protection: s32) -> s32;

@c_import(.{ library = "c" })
const madvise: fn(address: *u8, count: u64, advice: s32) -> s32;

@c_import(.{ library = "c" })
const munlock: fn(address: *u8, count: u64) -> s32;

@c_import(.{ library = "c" })
const mincore: fn(address: u64, count: u64, resident: *mut u8) -> s32;

@c_import(.{ library = "c" })
const getpagesize: fn() -> s32;

// C declares it with `...`. An integer passes there as a fixed argument does on every Linux target.
@c_import(.{ library = "c" })
const prctl: fn(option: s32, first: u64, second: u64, third: u64, fourth: u64) -> s32;

pub const size := fn() -> u64 {
    return convert.exact(u64, getpagesize());
};

/// `count` bytes, whole pages, from an address that is a multiple of `alignment`.
pub const reserve := fn(count: u64, alignment: u64, is_sparse: b8) -> Result(Slice(*mut u8), code.Refused) {
    let page_bytes := size();
    let slack := if alignment > page_bytes { alignment - page_bytes } else { 0 };
    let start := mmap(.none, count + slack, PROTECTION_NONE, MAP_FLAGS, -1, 0);
    // The one failure is the address of all ones, never the null address.
    if meta.address(start) == u64.maximum {
        return .error(.refused(code.last()));
    }

    // Unmapping splits a mapping, so what stays between the two ends is one reservation of its own.
    let head := math.div_ceil(meta.address(start), alignment) * alignment - meta.address(start);
    let foot := slack - head;
    let aligned := meta.element(start, head);
    unmap(start, head);
    unmap(meta.element(aligned, count), foot);
    if is_sparse {
        // Advice: a kernel without huge pages refuses it, and has none to avoid.
        madvise(aligned, count, ADVICE_SMALL_PAGES);
    }
    return .value(.{ start = aligned, count });
};

/// A refusal means the range is no mapping of this program's, a mistake of its own.
const unmap := fn(start: *mut u8, count: u64) {
    if count > 0 {
        let answer := munmap(start, count);
        assert answer == 0;
    }
};

pub const commit := fn(pages: Slice(*mut u8)) -> Result(void, code.Refused) {
    return code.done(mprotect(pages.start, pages.count, PROTECTION_READ_WRITE));
};

pub const decommit := fn(pages: Slice(*mut u8)) {
    // The access goes before the pages do, so a write between the two cannot leave one behind for the next commit.
    mprotect(pages.start, pages.count, PROTECTION_NONE);
    if madvise(pages.start, pages.count, ADVICE_DROP) != 0 {
        // Locked pages are not dropped, and would come back with what they held.
        munlock(pages.start, pages.count);
        let answer := madvise(pages.start, pages.count, ADVICE_DROP);
        assert answer == 0;
    }
};

pub const release := fn(bytes: Slice(*mut u8)) {
    unmap(bytes.start, bytes.count);
};

/// Of `page_count` pages from the address `first` on.
pub const resident_bytes := fn(first: u64, page_count: u64) -> Result(u64, code.Refused) {
    let page_bytes := size();
    let mut resident: u8[RESIDENCE_BATCH] = .{};
    let mut total: u64 = 0;
    let mut asked: u64 = 0;
    while asked < page_count limit none {
        let batch := math.min(page_count - asked, RESIDENCE_BATCH);
        code.done(mincore(first + asked * page_bytes, batch * page_bytes, &mut resident[0]))!;
        for index in 0 .. batch {
            total += (resident[index] & 1) * page_bytes;
        }
        asked += batch;
    }
    return total;
};

pub const evict := fn(start: *u8, count: u64) {
    // Without the first advice a touch of one page would map the 64 KiB around it back in.
    madvise(start, count, ADVICE_RANDOM);
    madvise(start, count, ADVICE_DROP);
};

pub const huge_pages_set := fn(is_allowed: b8) {
    // A kernel without huge pages refuses it, and has none to fold.
    prctl(HUGE_PAGES_DISABLE, if is_allowed { 0 } else { 1 }, 0, 0, 0);
};
