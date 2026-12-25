//! What `std/arena` and `std/heap` share below their types: address space taken and backed in steps, AddressSanitizer's
//! marks on it, and bytes read as a type. The system's side is `std/os/page`.
scope raw;

const build := scope "std/build";
const math := scope "std/math";
const meta := scope "std/meta";
const page := scope "std/os/page";

/// The smallest page of any target. A reservation starts on one, whatever the system's own page size is.
pub const PAGE_BYTES: u64 = 4096;

/// Past any address space, so that no sum over a reservation overflows.
const RESERVED_BYTES_MAX: u64 = 72057594037927936;

/// How much `commit` backs at once at least, so a run of small pushes is one system call.
const COMMIT_BYTES: u64 = 1048576;

/// Whether the build carries AddressSanitizer, whose marks `poison` and `unpoison` set, R-188.
pub const IS_SANITIZED: b8 = build.target.os == .linux
    and (build.mode == .debug or build.mode == .test or build.mode == .fuzz);

/// How many freed bytes stay poisoned before their addresses are handed out again, in a sanitized build.
pub const QUARANTINE_BYTES: u64 = 1073741824;

/// Address space for `capacity_bytes`, and in a sanitized build for the quarantine and a page beside them. `.none` when
/// the system refuses, and on a target without pages. None of it is poisoned, since no page of it can be touched before
/// `commit_poisoned`, and marking it whole would write an eighth of its size.
pub const reserve := fn(capacity_bytes: u64) -> ?page.Reservation {
    if not page.IS_SUPPORTED or capacity_bytes > RESERVED_BYTES_MAX {
        return .none;
    }
    let spare_bytes := if IS_SANITIZED { QUARANTINE_BYTES + PAGE_BYTES } else { 0 };
    // A capacity of nothing still reserves a page, so every arena has a place.
    return page.reserve(math.max(capacity_bytes + spare_bytes, 1))?;
};

/// Releases a reservation of which `commit_poisoned` backed the first `committed_bytes`.
pub const release := fn(reservation: *mut page.Reservation, committed_bytes: u64) {
    // The system may hand the addresses to code that is not instrumented.
    unpoison(reservation.bytes.start, committed_bytes);
    reservation.release();
};

/// Backs the first `needed_bytes` of a reservation where the first `committed_bytes` are, and returns how many are now,
/// in whole pages, or `.none` when the system has no memory left or the reservation is shorter.
pub const commit := fn(reservation: *page.Reservation, committed_bytes: u64, needed_bytes: u64) -> ?u64 {
    if needed_bytes <= committed_bytes {
        return committed_bytes;
    }
    if needed_bytes > reservation.bytes.count {
        return .none;
    }
    let wanted_bytes := math.max(needed_bytes, committed_bytes + COMMIT_BYTES);
    let end := math.min(up_to(wanted_bytes, page.size()), reservation.bytes.count);
    reservation.commit(committed_bytes .. end)?;
    return end;
};

/// `commit`, which also poisons the bytes it backs.
pub const commit_poisoned := fn(reservation: *page.Reservation, committed_bytes: u64, needed_bytes: u64) -> ?u64 {
    let end := commit(reservation, committed_bytes, needed_bytes)?;
    poison(meta.element(reservation.bytes.start, committed_bytes), end - committed_bytes);
    return end;
};

/// Hands back what `commit_poisoned` backed past the page of `kept_bytes`, and returns how many bytes stay backed.
pub const uncommit := fn(reservation: *page.Reservation, committed_bytes: u64, kept_bytes: u64) -> u64 {
    let kept := math.min(up_to(kept_bytes, page.size()), committed_bytes);
    reservation.decommit(kept .. committed_bytes);
    unpoison(meta.element(reservation.bytes.start, kept), committed_bytes - kept);
    return kept;
};

/// The bytes of a reservation in physical memory now, `.none` where the system does not tell.
pub const resident_bytes := fn(reservation: *page.Reservation) -> ?u64 {
    if let .value(bytes) := page.resident_bytes(reservation.bytes) {
        return .some(bytes);
    }
    return .none;
};

/// Marks bytes no code may touch until `unpoison`. Without AddressSanitizer both do nothing.
pub const poison := fn(start: *mut u8, size_bytes: u64) {
    if IS_SANITIZED and size_bytes > 0 {
        __asan_poison_memory_region(start, size_bytes);
    }
};

/// How many bytes from `start` on stand before the first poisoned one, `size_bytes` at most.
pub const unpoisoned_bytes := fn(start: *mut u8, size_bytes: u64) -> u64 {
    if IS_SANITIZED and size_bytes > 0 {
        if let .some(poisoned) := __asan_region_is_poisoned(start, size_bytes) {
            return meta.address(poisoned) - meta.address(start);
        }
    }
    return size_bytes;
};

pub const unpoison := fn(start: *mut u8, size_bytes: u64) {
    if IS_SANITIZED and size_bytes > 0 {
        __asan_unpoison_memory_region(start, size_bytes);
    }
};

/// `pointer` as the pointer to the `T` that stands at its address. The C library's `memset` returns its first argument
/// and writes nothing for a count of zero, and this declares that result as a `*mut T`. Like `memset` and `memcpy`
/// themselves it is pure but for what it is given to write, R-391.
pub const typed := fn(T: type, pointer: *mut $P) -> *mut T {
    @c_import(.{ library = "c", symbol = "memset" })
    #pure(.{ trusted = true })
    const same_address: fn(start: *mut P, value: s32, count: u64) -> *mut T;
    return same_address(pointer, 0, 0);
};

/// `pointer` as the pointer to the `T` that stands at its address, for reading only: `typed` for a `*P`.
pub const typed_read := fn(T: type, pointer: *$P) -> *T {
    @c_import(.{ library = "c", symbol = "memset" })
    #pure(.{ trusted = true })
    const same_address: fn(start: *P, value: s32, count: u64) -> *T;
    return same_address(pointer, 0, 0);
};

/// The pointer to an address that was kept as a number, by the same declaration of `memset`.
pub const at := fn(address: u64) -> *mut u8 {
    @c_import(.{ library = "c", symbol = "memset" })
    const same_address: fn(address: u64, value: s32, count: u64) -> *mut u8;
    return same_address(address, 0, 0);
};

/// Writes `path:line:column function` for a code address into `into`, a text for each function inlined there, each
/// ended by a zero byte, and an empty one after the last. In a sanitized build only; every other writes nothing.
pub const frame_describe := fn(address: u64, into: Slice(*mut u8)) {
    fill(into.start, 0, into.count);
    if IS_SANITIZED {
        __sanitizer_symbolize_pc(address, "%s:%l:%c %f\0".bytes().start, into.start, into.count);
    }
};

/// Copies bytes that do not overlap.
pub const copy := fn(target: *mut u8, source: *u8, size_bytes: u64) {
    _ = memcpy(target, source, size_bytes);
};

/// Copies `size_bytes` bytes that may overlap, between two different addresses: the alias check of R-087 refuses one
/// pointer twice, and a run moved onto itself has nothing to write.
pub const move := fn(target: *mut $P, source: *P, size_bytes: u64) {
    @c_import(.{ library = "c", symbol = "memmove" })
    #pure(.{ trusted = true })
    const move_bytes: fn(target: *mut P, source: *P, count: u64);
    move_bytes(target, source, size_bytes);
};

pub const fill := fn(start: *mut u8, value: u8, size_bytes: u64) {
    _ = memset(start, value, size_bytes);
};

/// `offset` rounded up to a multiple of `alignment`, a power of two.
pub const up_to := fn(offset: u64, alignment: u64) -> u64 {
    return (offset + (alignment - 1)) & ~(alignment - 1);
};

@c_import(.{ library = "c" })
#pure(.{ trusted = true })
const memset: fn(start: *mut u8, value: s32, count: u64) -> *mut u8;

@c_import(.{ library = "c" })
#pure(.{ trusted = true })
const memcpy: fn(target: *mut u8, source: *u8, count: u64) -> *mut u8;

@c_import(.{ library = "clang_rt.asan" })
const __asan_poison_memory_region: fn(start: *mut u8, size_bytes: u64);

@c_import(.{ library = "clang_rt.asan" })
const __asan_unpoison_memory_region: fn(start: *mut u8, size_bytes: u64);

@c_import(.{ library = "clang_rt.asan" })
const __asan_region_is_poisoned: fn(start: *mut u8, size_bytes: u64) -> ?*mut u8;

@c_import(.{ library = "clang_rt.asan" })
const __sanitizer_symbolize_pc: fn(address: u64, format: *u8, into: *mut u8, count: u64);
