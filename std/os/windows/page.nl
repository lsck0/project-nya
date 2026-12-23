//! Address space and the pages behind it. `std/os/page` is the module over it, and `std/process` reads the map of the
//! program here.
scope page;

const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";

const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const DECOMMIT: u32 = 0x4000;
const RELEASE: u32 = 0x8000;

const NO_ACCESS: u32 = 1;
const READ_WRITE: u32 = 4;

/// Pages one residence call inspects, so its answer fits the frame.
const RESIDENCE_BATCH: u64 = 256;
/// The bit that says the page is in the working set.
const RESIDENT: u64 = 1;

/// How often an aligned reservation is tried again when another thread took its address in between.
const ALIGNED_ATTEMPTS_MAX: u32 = 16;

@c_layout
const SystemInformation := struct {
    architecture: u32 = 0;
    page_bytes: u32 = 0;
    address_first: u64 = 0;
    address_last: u64 = 0;
    processor_mask: u64 = 0;
    processor_count: u32 = 0;
    processor_kind: u32 = 0;
    /// What the address of a reservation is a multiple of, 64 KiB.
    granularity: u32 = 0;
    processor_model: u32 = 0;
};

@c_layout
const Residence := struct {
    address: u64 = 0;
    flags: u64 = 0;
};

/// A run of pages of one kind and one access.
@c_layout
pub const Region := struct {
    start: u64 = 0;
    allocation: u64 = 0;
    allocation_access: u32 = 0;
    partition: u16 = 0;
    padding: u16 = 0;
    bytes: u64 = 0;
    state: u32 = 0;
    access: u32 = 0;
    kind: u32 = 0;
    padding_end: u32 = 0;
};

pub const REGION_COMMITTED: u32 = 0x1000;
pub const REGION_FREE: u32 = 0x10000;
pub const REGION_PRIVATE: u32 = 0x20000;
/// A file, or memory that programs share, and not a program's or a library's own file.
pub const REGION_MAPPED: u32 = 0x40000;

pub const ACCESS_READ: u32 = 0xEE;
pub const ACCESS_WRITE: u32 = 0xCC;
pub const ACCESS_EXECUTE: u32 = 0xF0;
/// The first touch fails, as at the end of a stack.
pub const ACCESS_GUARD: u32 = 0x100;

@c_import(.{ library = "kernel32", symbol = "GetSystemInfo" })
const system_information: fn(out: *mut SystemInformation);

@c_import(.{ library = "kernel32", symbol = "VirtualAlloc" })
const virtual_allocate: fn(address: u64, count: u64, kind: u32, access: u32) -> ?*mut u8;

@c_import(.{ library = "kernel32", symbol = "VirtualFree" })
const virtual_free: fn(address: u64, count: u64, kind: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "VirtualUnlock" })
const virtual_unlock: fn(address: *u8, count: u64) -> s32;

@c_import(.{ library = "kernel32", symbol = "VirtualQuery" })
const virtual_query: fn(address: u64, region: *mut Region, bytes: u64) -> u64;

@c_import(.{ library = "kernel32", symbol = "GetCurrentProcess" })
const current_process: fn() -> u64;

@c_import(.{ library = "kernel32", symbol = "K32QueryWorkingSetEx" })
const working_set_query: fn(process: u64, pages: *mut Residence, bytes: u32) -> s32;

const information := fn() -> SystemInformation {
    let mut found: SystemInformation = .{};
    system_information(&mut found);
    return found;
};

pub const size := fn() -> u64 {
    return information().page_bytes;
};

/// `count` bytes, whole pages, from an address that is a multiple of `alignment`. Windows keeps small pages unless a
/// program asks for large ones, so every reservation is a sparse one.
pub const reserve := fn(count: u64, alignment: u64) -> Result(Slice(*mut u8), code.Refused) {
    if alignment <= information().granularity {
        return reserve_at(0, count);
    }
    // Only a whole reservation can be given back, so the slack cannot be cut off as elsewhere: a larger one finds an
    // aligned address, goes, and the right one is made there. Another thread may take the address in between.
    for _ in 0 .. ALIGNED_ATTEMPTS_MAX {
        let probe := reserve_at(0, count + alignment)!;
        let aligned := math.div_ceil(meta.address(probe.start), alignment) * alignment;
        release(probe);
        if let .value(bytes) := reserve_at(aligned, count) {
            return bytes;
        }
    }
    return .error(.refused(code.last()));
};

const reserve_at := fn(address: u64, count: u64) -> Result(Slice(*mut u8), code.Refused) {
    let .some(start) := virtual_allocate(address, count, RESERVE, NO_ACCESS) else {
        return .error(.refused(code.last()));
    };
    return .value(.{ start, count });
};

/// It fails when the page file is used up, since Windows counts a page from here on and not from its first touch.
pub const commit := fn(pages: Slice(*mut u8)) -> Result(void, code.Refused) {
    if virtual_allocate(meta.address(pages.start), pages.count, COMMIT, READ_WRITE) is .none {
        return .error(.refused(code.last()));
    }
};

pub const decommit := fn(pages: Slice(*mut u8)) {
    virtual_free(meta.address(pages.start), pages.count, DECOMMIT);
};

/// A refusal means the range is no reservation of this program's, a mistake of its own.
pub const release := fn(bytes: Slice(*mut u8)) {
    // It goes whole, and the system asks for zero in place of its size.
    let answer := virtual_free(meta.address(bytes.start), 0, RELEASE);
    assert answer != 0;
};

/// Of `page_count` pages from the address `first` on.
pub const resident_bytes := fn(first: u64, page_count: u64) -> Result(u64, code.Refused) {
    let page_bytes := size();
    let process := current_process();
    let mut pages: Residence[RESIDENCE_BATCH] = .{};
    let mut total: u64 = 0;
    let mut asked: u64 = 0;
    while asked < page_count limit none {
        let batch := math.min(page_count - asked, RESIDENCE_BATCH);
        for index in 0 .. batch {
            pages[index] = .{ address = first + (asked + index) * page_bytes };
        }
        let room := convert.exact(u32, batch * meta.size_of(Residence));
        code.done(working_set_query(process, &mut pages[0], room))!;
        for index in 0 .. batch {
            total += (pages[index].flags & RESIDENT) * page_bytes;
        }
        asked += batch;
    }
    return total;
};

pub const evict := fn(start: *u8, count: u64) {
    // Unlocking pages nobody locked takes them out of the working set, and the call says that it failed.
    virtual_unlock(start, count);
};

/// The region that holds `address`, `.none` past the last one a program may have.
pub const Region.of := fn(address: u64) -> ?Region {
    let mut region: Region = .{};
    if virtual_query(address, &mut region, meta.size_of(Region)) == 0 {
        return .none;
    }
    return .some(region);
};
