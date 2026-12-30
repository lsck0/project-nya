//! What of a file's unflushed writes a power loss leaves, which `std/sim/disk` draws among what real systems leave and
//! never anything else:
//!
//! - Of a file, each sector is written back on its own and at any time, whole, with what it held at that time. So one
//!   sector may be new and the next one old, but no sector holds a later write without the earlier ones to it.
//! - The length of a file and the blocks it has reach the disk together and in order. A block it had not got by then
//!   reads as zeros, so a file may have its new length and nothing in it, as on ext4 after a rename without a flush, and
//!   what was cut off never comes back into one that was shortened.
//! - Names reach the disk in the order they changed, as a journal has it, or, on a disk without one for all, each
//!   directory by itself, `NameOrder`. A rename within one directory is one change.
//! - Names and contents know nothing of each other.
//!
//! A flush that the power cuts short is no other case: it writes the same sectors in the same way, so the power goes
//! before it. Permissions and dates are kept at once. A drive that lies about a flush is the fault `write_dropped`.
scope durability;

const math := scope "std/math";
const storage := scope "std/memory";
const worlds := scope "std/sim/world";

/// What a drive writes whole or not at all.
const SECTOR_BYTES: u64 = 512;

/// How many zeros one append of a gap carries.
const ZEROS_BYTES: u64 = 4096;

/// A write that has not reached the disk.
pub const Pending := struct {
    offset: u64;
    /// Where its bytes stand among those the file holds for its pending writes, and how many.
    start: u64;
    count: u64;
    /// The file ends at `offset`, and there are no bytes.
    is_truncate: b8 = false;
    /// The disk has it already, before what was written earlier elsewhere in the file.
    is_early: b8 = false;
};

/// The bytes of one write, of those `held` that the file keeps for all its pending writes in a list that is emptied
/// when they are gone.
pub const Pending.bytes_in := fn(write: *Pending, held: Slice(*u8)) -> Slice(*u8) {
    return held[write.start .. write.start + write.count];
};

/// How much of what was not flushed a power loss leaves.
pub const Keeps := enum u8 {
    nothing;
    all;
    /// All until some moment.
    until;
    /// Each sector until a moment of its own.
    some;
};

pub const bytes_put := fn(contents: *mut u8[], offset: u64, bytes: Slice(*u8)) {
    zeros_put(contents, math.subtract_saturate(offset, contents.items.count), bytes.count);
    let replaced := math.min(bytes.count, contents.items.count - offset);
    storage.copy(contents.items[offset .. offset + replaced], bytes[..replaced]);
    worlds.kept(contents.append(bytes[replaced..]));
};

/// Appends `gap` zeros, which is what a file reads where it was never written, with room for `after` more bytes behind
/// them made at once, so a write far past the end grows the list once and not once for each byte.
const zeros_put := fn(contents: *mut u8[], gap: u64, after: u64) {
    if gap == 0 {
        return;
    }
    let wanted := contents.items.count + gap + after;
    if wanted > contents.capacity {
        worlds.kept(contents.reserve(math.max(wanted, contents.capacity * 2)));
    }
    let zeros: u8[ZEROS_BYTES] = .{};
    let mut left := gap;
    while left > 0 limit none {
        let step := math.min(left, ZEROS_BYTES);
        worlds.kept(contents.append(zeros[..step]));
        left -= step;
    }
};

pub const Pending.apply := fn(write: *Pending, held: Slice(*u8), contents: *mut u8[]) {
    if write.is_truncate and contents.items.count > write.offset {
        contents.truncate(write.offset);
    }
    bytes_put(contents, write.offset, write.bytes_in(held));
};

const sectors_of := fn(count: u64) -> u64 {
    return math.div_ceil(count, SECTOR_BYTES);
};

/// A sector as a power loss finds it.
const Sector := struct {
    bytes: u8[SECTOR_BYTES] = .{};
    /// The file has a block for it.
    has_block: b8 = false;
    /// How often it was written since it had what was first drawn, and whether it changes no more.
    states: u32 = 0;
    is_settled: b8 = false;
};

const Sector.read := fn(sector: *mut Sector, contents: *u8[], index: u64) {
    let start := math.min(index * SECTOR_BYTES, contents.items.count);
    let end := math.min(start + SECTOR_BYTES, contents.items.count);
    let count := end - start;
    storage.copy(sector.bytes[..count], contents.items[start .. end]);
    // Past the end of the file the sector reads zeros.
    if count < SECTOR_BYTES {
        storage.fill(sector.bytes[count..], 0);
    }
};

/// Leaves in `flushed` of the `pending` writes of a file what `keeps` says, among what the notes at the top allow, and
/// forgets the rest.
///
/// The moments of a file are numbered by its pending writes, 0 being before all of them. The length and the blocks are
/// those of one moment, and each sector what it held at a moment when its block was the same one.
pub const settle := fn(
    world: *mut worlds.World,
    flushed: *mut u8[],
    pending: *mut Pending[],
    held: *mut u8[],
    keeps: Keeps,
) {
    let count := pending.items.count;
    if count == 0 {
        return;
    }
    let mut moment: u64 = switch keeps {
        case .nothing: { 0 };
        case .all: { count };
        case .until, .some: { world.jitter.below(count + 1) };
    };
    for (write, index) in pending.items {
        if write.is_early {
            moment = math.max(moment, index + 1);
        }
    }

    // What the program saw at each moment lives in the world's memory only until `flushed` has the result, so the
    // room for that is made first, and the rest is given back at the end.
    let largest := size_bound(flushed.items.count, pending.items);
    if largest > flushed.capacity {
        worlds.kept(flushed.reserve(largest));
    }
    let mark := world.memory.scope_begin();
    defer world.memory.scope_end(mark);

    // What the program saw at each moment, one after the other, and what of it the disk has.
    let mut seen: u8[] = .create(&mut world.memory);
    worlds.kept(seen.append(flushed.items));
    let mut sectors: Sector[] = .create(&mut world.memory);
    for index in 0 .. sectors_of(seen.items.count) {
        let mut sector: Sector = .{ has_block = true };
        sector.read(&seen, index);
        worlds.kept(sectors.push(sector));
    }
    let mut size := if moment == 0 { seen.items.count } else { 0 };
    for index in 0 .. count {
        let write := &pending[index];
        if index == moment {
            blocks_settle(&mut sectors);
        }
        let size_before := seen.items.count;
        write.apply(held.items, &mut seen);
        if index + 1 == moment {
            size = seen.items.count;
        }
        while sectors.items.count < sectors_of(seen.items.count) limit none {
            worlds.kept(sectors.push(.{ is_settled = index >= moment }));
        }
        if write.is_truncate {
            // Blocks past the end are given back, and one that comes later is another.
            for place in sectors_of(write.offset) .. sectors.items.count {
                if index >= moment {
                    sectors[place].is_settled = true;
                } else {
                    sectors[place] = .{};
                }
            }
        }
        // The sector a cut or a longer file ends in changed too.
        let first := math.min(write.offset, size_before) / SECTOR_BYTES;
        let (from, to) := if write.is_truncate {
            (first, math.min(first + 1, sectors_of(math.min(write.offset, size_before))))
        } else {
            (write.offset / SECTOR_BYTES, sectors_of(write.offset + write.count))
        };
        for place in from .. to {
            let sector := &mut sectors[place];
            // Cutting a file where it has no block gives it none.
            if sector.is_settled or (write.is_truncate and not sector.has_block) {
                continue;
            }
            sector.has_block = true;
            sector.states += 1;
            let is_taken := switch keeps {
                case .nothing: { false };
                case .all: { true };
                case .until: { index < moment };
                case .some: { world.jitter.below(sector.states + 1) == 0 };
            };
            if is_taken or write.is_early {
                sector.read(&seen, place);
            }
        }
    }

    flushed.clear();
    // A block the file has not got reads as zeros.
    let empty: u8[SECTOR_BYTES] = .{};
    for place in 0 .. sectors_of(size) {
        let room := math.min(size - place * SECTOR_BYTES, SECTOR_BYTES);
        let sector := &sectors[place];
        worlds.kept(flushed.append(if sector.has_block { sector.bytes[..room] } else { empty[..room] }));
    }
    pending.clear();
    held.clear();
};

/// The most a file can hold after its `pending` writes.
const size_bound := fn(flushed_count: u64, pending: Slice(*Pending)) -> u64 {
    let mut bound := flushed_count;
    for write in pending {
        bound = math.max(bound, write.offset + write.count);
    }
    return bound;
};

/// The blocks a file has are those of this moment: a sector without one stays empty.
const blocks_settle := fn(sectors: *mut Sector[]) {
    for index in 0 .. sectors.items.count {
        if not sectors[index].has_block {
            sectors[index].is_settled = true;
        }
    }
};
