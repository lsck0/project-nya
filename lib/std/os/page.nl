//! Address space and the pages behind it, one shape for every target; `std/os/linux/page` and `std/os/windows/page` hold
//! the calls. `std/arena` and `std/heap` are the modules over it.
scope page;

const build := scope "std/build";
const code := scope "std/os/code";
const linux := scope "std/os/linux/page";
const meta := scope "std/meta";
const windows := scope "std/os/windows/page";

/// Whether this target has pages to reserve.
pub const IS_SUPPORTED: b8 = build.target.os != .none and build.target.os != .web;

/// Address space that keeps its place until it is released. Its bytes are touched only where a commit backs them.
pub const Reservation := struct {
    bytes: Slice(*mut u8);
};

pub const Options := struct {
    /// A power of two the first byte's address is a multiple of; a page's size is met without asking.
    alignment: u64 = 1;
    /// Keeps small pages, for a table touched far apart: a huge page would turn 2 MiB resident at each first touch.
    is_sparse: b8 = false;
};

pub const size := fn() -> u64 {
    return switch build.target.os {
        case .linux, .android: { linux.size() };
        case .windows: { windows.size() };
        case .none, .web: { unimplemented("this target has no pages") };
    };
};

/// `count` bytes in whole pages.
pub const reserve := fn(count: u64, options: Options = .{}) -> Result(Reservation, code.Refused)
requires count > 0 and options.alignment > 0 and (options.alignment & (options.alignment - 1)) == 0
{
    let kept := round_up(count, size());
    let bytes := switch build.target.os {
        case .linux, .android: { linux.reserve(kept, options.alignment, options.is_sparse)! };
        case .windows: { windows.reserve(kept, options.alignment)! };
        case .none, .web: { unimplemented("this target has no pages") };
    };
    return .{ bytes };
};

/// Makes the pages that hold any of `range` readable and writable. They read as zero and cost nothing before a write.
pub const Reservation.commit := fn(reservation: *Reservation, range: Range(u64)) -> Result(void, code.Refused) {
    let page_bytes := size();
    let first := range.start / page_bytes * page_bytes;
    let pages := reservation.bytes[first .. round_up(range.end, page_bytes)];
    if pages.count == 0 {
        return;
    }
    return switch build.target.os {
        case .linux, .android: { linux.commit(pages) };
        case .windows: { windows.commit(pages) };
        case .none, .web: { unimplemented("this target has no pages") };
    };
};

/// Hands back the pages that lie whole inside `range`, unreadable until the next commit. Memory the system keeps is
/// still correct and only resident, so there is nothing to report.
pub const Reservation.decommit := fn(reservation: *Reservation, range: Range(u64)) {
    let page_bytes := size();
    let first := round_up(range.start, page_bytes);
    let end := range.end / page_bytes * page_bytes;
    if first >= end {
        return;
    }
    let pages := reservation.bytes[first .. end];
    switch build.target.os {
        case .linux, .android: { linux.decommit(pages); };
        case .windows: { windows.decommit(pages); };
        case .none, .web: { unimplemented("this target has no pages"); };
    }
};

#resource.Release
pub const Reservation.release := fn(reservation: *mut Reservation) {
    if reservation.bytes.count == 0 {
        return;
    }
    switch build.target.os {
        case .linux, .android: { linux.release(reservation.bytes); };
        case .windows: { windows.release(reservation.bytes); };
        case .none, .web: { unimplemented("this target has no pages"); };
    }
    reservation.bytes.count = 0;
};

/// The bytes of `bytes` in physical memory now, in whole pages. It asks for each page, so it is for reports only.
pub const resident_bytes := fn(bytes: Slice(*u8)) -> Result(u64, code.Refused) {
    if bytes.count == 0 {
        return 0;
    }
    let page_bytes := size();
    // An address and no pointer, since the first page may begin before `bytes` does.
    let first := meta.address(bytes.start) / page_bytes * page_bytes;
    let page_count := (round_up(meta.address(bytes.start) + bytes.count, page_bytes) - first) / page_bytes;
    return switch build.target.os {
        case .linux, .android: { linux.resident_bytes(first, page_count) };
        case .windows: { windows.resident_bytes(first, page_count) };
        case .none, .web: { unimplemented("this target has no pages") };
    };
};

/// Drops the whole pages of a range backed by a file and never written, as the program's own code, from physical memory.
/// The next touch reads it again.
pub const evict := fn(bytes: Slice(*u8)) {
    let page_bytes := size();
    let address := meta.address(bytes.start);
    let first := round_up(address, page_bytes);
    let end := (address + bytes.count) / page_bytes * page_bytes;
    if first >= end {
        return;
    }
    let start := meta.element(bytes.start, first - address);
    switch build.target.os {
        case .linux, .android: { linux.evict(start, end - first); };
        case .windows: { windows.evict(start, end - first); };
        case .none, .web: { unimplemented("this target has no pages"); };
    }
};

/// Whether the system may fold this process's pages into huge ones from now on. A program that measures its resident
/// memory forbids it, since a fold counts bytes nobody touched. Windows folds none that a program did not ask for.
pub const huge_pages_set := fn(is_allowed: b8) {
    if build.target.os == .linux or build.target.os == .android {
        linux.huge_pages_set(is_allowed);
    }
};

const round_up := fn(value: u64, multiple: u64) -> u64 {
    return (value + multiple - 1) / multiple * multiple;
};
