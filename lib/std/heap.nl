//! A freeing allocator, R-318, for values whose lifetimes nest in no order; everything else belongs in an arena. Free
//! blocks merge with their neighbours and stand in lists by size, eight to each doubling, so `allocate` and `free` take
//! the same time however many blocks there are, but for one case: a request that no larger list can serve walks the free
//! blocks of its own list. `trim` gives the memory behind the last block back to the system.
scope heap;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const bits := scope "std/bits";
const convert := scope "std/convert";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const page := scope "std/os/page";
const raw := scope "std/os/raw";
const storage := scope "std/memory";

/// Every block is a multiple of this and stands on one.
const GRANULE_BYTES: u64 = 16;
const HEADER_BYTES: u64 = 16;

/// A free block holds its header and its links.
const BLOCK_BYTES_MIN: u64 = 32;

/// Below this each size has a list of its own.
const SMALL_BYTES_MAX: u64 = 512;
const SMALL_BINS: u64 = 32;
const BINS_MAX: u64 = 512;

const STATE_MASK: u64 = 15;
const STATE_FREE: u64 = 0;
const STATE_LIVE: u64 = 1;
const STATE_QUARANTINED: u64 = 2;

/// Below the size in `Header.before_and_row` stands the row of the block's place in the count of `std/allocation`. The
/// size is a multiple of sixteen below 2^56, so it moves up by eight bits and leaves twelve.
const ROW_SHIFT: u64 = 8;
const ROW_MASK: u64 = 4095;

/// No block, where an offset of one stands.
const NOWHERE: u64 = u64.maximum;

pub const Options := struct {
    /// What `context.live`, the count of `std/allocation` and the report of a leak call the heap.
    name: String = "";
    /// The most bytes the live blocks take, their headers and rounding included.
    capacity_bytes: u64;
};

pub const Heap := struct {
    reservation: page.Reservation;
    capacity_bytes: u64;
    /// What the live blocks take. Those still live when the heap is destroyed are leaks.
    live_bytes: u64;
    live_count: u64;
    /// Where the last block ends, and that block's size.
    end: u64;
    last_bytes: u64;
    committed_bytes: u64;
    /// The first block of each list, and a bit for each list that has one.
    bins: u64[BINS_MAX];
    bins_filled: u64[8];
    /// The freed blocks a sanitized build holds back, oldest first.
    quarantine_first: u64;
    quarantine_last: u64;
    quarantine_bytes: u64;
    /// Its place in `context.live`.
    listing: allocation.Listing;
    /// And in the count.
    record: allocation.Tracked(allocation.Record);
};

/// Stands before each block's bytes. Blocks follow one another without a gap, so the sizes lead both ways.
const Header := struct {
    /// The block's size, its state in the bits below a granule.
    size_and_state: u64;
    /// The size of the block before it, 0 for the first. In a build that counts allocations also a row: of the place that
    /// allocated a live block, or that freed one that is not.
    before_and_row: u64;
};

/// Stands in the bytes of a block that is not live.
const Links := struct {
    next: u64;
    previous: u64;
};

pub const Heap.create := fn(options: Options, site: meta.Location = meta.caller()) -> Result(Heap, arena.OutOfMemory) {
    let is_refused := if allocation.IS_FAULTED {
        allocation.is_refused(.heap, options.name, options.capacity_bytes, site)
    } else {
        false
    };
    let mut created: Result(Heap, arena.OutOfMemory) = .error(.out_of_memory);
    if not is_refused {
        created = create_early(options);
    }
    switch &mut created {
        case .value(heap): {
            let made: allocation.Made = .{
                owner = .heap,
                name = options.name,
                capacity_bytes = options.capacity_bytes,
                reserved = heap.reservation.bytes,
                site,
            };
            heap.listing = allocation.Listing.open(&made);
            if allocation.IS_TRACKED {
                allocation.opened(&mut heap.record, &made, heap.listing);
            }
        };
        case .error(_): {
            if allocation.IS_TRACKED {
                allocation.creation_refused(.heap, options.name, options.capacity_bytes, site);
            }
        };
    }
    return created;
};

const create_early := fn(options: Options) -> Result(Heap, arena.OutOfMemory) {
    let reservation := raw.reserve(options.capacity_bytes).or_error(.out_of_memory)!;
    let mut created := Heap.{
        reservation,
        capacity_bytes = options.capacity_bytes,
        live_bytes = 0,
        live_count = 0,
        end = 0,
        last_bytes = 0,
        committed_bytes = 0,
        bins = .{},
        bins_filled = .{},
        quarantine_first = NOWHERE,
        quarantine_last = NOWHERE,
        quarantine_bytes = 0,
        listing = .{},
        record = meta.default(allocation.Tracked(allocation.Record)),
    };
    for bin in 0 .. BINS_MAX {
        created.bins[bin] = NOWHERE;
    }
    return created;
};

/// Releases every block. The live ones are counted as leaked, each for the place that allocated it. A second destroy
/// traps with kind `memory`, after both places were printed where the build counts allocations.
#resource.Release
pub const Heap.destroy := fn(heap: *mut Heap, site: meta.Location = meta.caller()) {
    if heap.reservation.bytes.count == 0 {
        if allocation.IS_TRACKED {
            allocation.closed_twice(&heap.record, site);
        }
        heap.listing.close(site);
        meta.trap(.memory, "a heap destroyed twice");
    }
    if allocation.IS_TRACKED {
        heap.leaks_count();
        allocation.closed(&mut heap.record, site);
    }
    heap.listing.close(site);
    raw.release(&mut heap.reservation, heap.committed_bytes);
    heap.capacity_bytes = 0;
    heap.committed_bytes = 0;
    heap.end = 0;
    heap.live_bytes = 0;
    heap.live_count = 0;
};

const Heap.leaks_count := fn(heap: *Heap) {
    let mut left_count := heap.live_count;
    let mut offset: u64 = 0;
    while left_count > 0 limit none {
        let header := heap.header(offset);
        if (header.size_and_state & STATE_MASK) == STATE_LIVE {
            if allocation.IS_TRACKED {
                allocation.block_leaked(&heap.record, row_of(header), size_of_block(header));
            }
            left_count -= 1;
        }
        offset += size_of_block(header);
    }
};

/// `count` values of `T`, each holding `meta.default(T)`.
pub const Heap.allocate := fn(
    heap: *mut Heap,
    T: type,
    count: u64,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut T), arena.OutOfMemory) {
    if allocation.IS_FAULTED {
        let asked_bytes := math.multiply_saturate(count, meta.size_of(T));
        if asked_bytes > 0 and allocation.is_refused_in(&heap.record, asked_bytes, site) {
            return .error(heap.refused(asked_bytes, site));
        }
    }
    let values := heap.take(T, count, site)!;
    if allocation.IS_TRACKED {
        let asked_bytes := count * meta.size_of(T);
        if asked_bytes > 0 {
            let address := meta.address(values.start);
            let offset := address - meta.address(heap.reservation.bytes.start) - HEADER_BYTES;
            let block_bytes := size_of_block(heap.header(offset));
            let row := allocation.block_allocated(&heap.record, block_bytes, asked_bytes, address, site);
            heap.row_set(offset, row);
        }
    }
    return values;
};

/// What an allocation that finds no room returns, counted in every build, since it is the way that failed.
const Heap.refused := fn(heap: *Heap, size_bytes: u64, site: meta.Location) -> arena.OutOfMemory {
    heap.listing.refused();
    if allocation.IS_TRACKED {
        allocation.refused(&heap.record, size_bytes, site);
    }
    return .out_of_memory;
};

const Heap.take := fn(
    heap: *mut Heap,
    T: type,
    count: u64,
    site: meta.Location,
) -> Result(Slice(*mut T), arena.OutOfMemory) {
    let .value(size_bytes) := math.multiply_checked(count, meta.size_of(T)) else {
        return .error(heap.refused(u64.maximum, site));
    };
    if size_bytes == 0 {
        return Slice(*mut T).{ start = meta.dangling(*mut T), count };
    }
    if size_bytes > heap.capacity_bytes {
        return .error(heap.refused(size_bytes, site));
    }
    let block_bytes := block_bytes_of(size_bytes);
    let alignment := meta.type_info(T).alignment;
    // A reservation is aligned to a page, so a page is as far as an offset can align.
    assert alignment <= raw.PAGE_BYTES;

    let .value(offset) := heap.block_take(block_bytes, alignment) else {
        return .error(heap.refused(size_bytes, site));
    };
    let taken_bytes := size_of_block(heap.header(offset));
    heap.live_bytes += taken_bytes;
    heap.live_count += 1;

    let bytes := meta.element(heap.reservation.bytes.start, offset + HEADER_BYTES);
    raw.unpoison(bytes, size_bytes);
    let start := raw.typed(T, bytes);
    let taken := Slice(*mut T).{ start, count };
    if arena.default_is_zero(T) {
        raw.fill(bytes, 0, size_bytes);
        return taken;
    }
    storage.fill(taken, meta.default(T));
    return taken;
};

/// Frees a slice `allocate` returned, whole. A second free, a longer slice and an address no live block begins at trap
/// with kind `memory`, a second free after both places were printed where the build counts allocations. One that comes
/// after the bytes were allocated again may be told as an address that is no block's, or name another free as the first,
/// since what was written there since stands where the block's header stood.
pub const Heap.free := fn(heap: *mut Heap, values: Slice(*mut $T), site: meta.Location = meta.caller()) {
    let size_bytes := values.count * meta.size_of(T);
    if size_bytes == 0 {
        return;
    }
    let address := meta.address(values.start);
    let first := meta.address(heap.reservation.bytes.start) + HEADER_BYTES;
    // A block past the end was freed and given back to it, and its header still says so.
    let is_inside := address >= first and address - first < heap.committed_bytes;
    if not is_inside or (address - first) % GRANULE_BYTES != 0 {
        meta.trap(.memory, "freed what this heap never allocated");
    }
    let offset := address - first;
    let header := heap.header(offset);
    if (header.size_and_state & STATE_MASK) != STATE_LIVE or not heap.is_block(offset, header) {
        heap.free_refused(offset, header, site);
    }
    let block_bytes := size_of_block(header);
    if block_bytes_of(size_bytes) > block_bytes {
        meta.trap(.memory, "freed with more values than were allocated");
    }
    heap.live_bytes -= block_bytes;
    heap.live_count -= 1;
    if allocation.IS_TRACKED {
        let allocated_row := row_of(header);
        heap.row_set(
            offset,
            allocation.block_freed(&heap.record, allocated_row, block_bytes, size_bytes, address, site),
        );
    }

    if raw.IS_SANITIZED {
        heap.quarantine(offset, block_bytes);
        while heap.quarantine_bytes > raw.QUARANTINE_BYTES {
            heap.quarantine_release();
        }
        if allocation.IS_TRACKED {
            allocation.quarantined(&heap.record, heap.quarantine_bytes);
        }
    } else {
        heap.block_release(offset);
    }
};

/// Hands the pages behind the last block back to the system, which a heap never does as it frees: the blocks it gave
/// back to its end stay backed. A free of an address in what was handed back traps as one this heap never allocated.
pub const Heap.trim := fn(heap: *mut Heap) {
    heap.committed_bytes = raw.uncommit(&heap.reservation, heap.committed_bytes, heap.end);
    heap.listing.committed(heap.committed_bytes);
};

/// Whether the header is one of a block that stands at `offset`, and not a value in the bytes of another: the blocks on
/// both sides know its size.
const Heap.is_block := fn(heap: *Heap, offset: u64, header: Header) -> b8 {
    let block_bytes := size_of_block(header);
    let before_bytes := before_bytes_of(header);
    if offset >= heap.end or block_bytes < BLOCK_BYTES_MIN or block_bytes > heap.end - offset {
        return false;
    }
    if before_bytes > offset or before_bytes % GRANULE_BYTES != 0 or (before_bytes == 0 and offset != 0) {
        return false;
    }
    if before_bytes > 0 and size_of_block(heap.header(offset - before_bytes)) != before_bytes {
        return false;
    }
    let after := offset + block_bytes;
    let known_bytes := if after == heap.end { heap.last_bytes } else { before_bytes_of(heap.header(after)) };
    return known_bytes == block_bytes;
};

/// Says what is wrong with a free of `offset`, where no live block begins, by a walk to the block around it.
const Heap.free_refused := fn(heap: *Heap, offset: u64, header: Header, site: meta.Location) -> noreturn {
    let mut start: u64 = 0;
    let mut end := heap.committed_bytes;
    while start < heap.end limit none {
        let around := heap.header(start);
        let block_bytes := size_of_block(around);
        let is_whole := block_bytes >= BLOCK_BYTES_MIN and block_bytes <= heap.end - start;
        meta.check(is_whole, .memory, "a heap's block was written over");
        if offset < start + block_bytes {
            if (around.size_and_state & STATE_MASK) == STATE_LIVE {
                meta.trap(.memory, "freed an address inside a live block, or a block that was written over");
            }
            end = start + block_bytes;
            break;
        }
        start += block_bytes;
    }
    // A block freed before keeps its header inside the free one it was merged into, until those bytes are used again.
    let state := header.size_and_state & STATE_MASK;
    let block_bytes := size_of_block(header);
    let is_freed := state == STATE_FREE or state == STATE_QUARANTINED;
    if is_freed and block_bytes >= BLOCK_BYTES_MIN and block_bytes <= end - offset {
        if allocation.IS_TRACKED {
            allocation.block_freed_twice(&heap.record, row_of(header), site);
        }
        meta.trap(.memory, "freed twice");
    }
    meta.trap(.memory, "freed what this heap never allocated");
};

/// A heap as it stands, found by a walk over every block. `peak_bytes` and `allocations_count` are `.none` in a build
/// that does not count allocations, R-259.
pub const Statistics := struct {
    capacity_bytes: u64;
    /// What the live blocks take, their headers and rounding included.
    live_bytes: u64;
    live_count: u64;
    /// The free blocks between them, which the next allocations fill.
    free_bytes: u64;
    free_count: u64;
    /// The largest of them. An allocation past it goes behind the last block.
    free_largest_bytes: u64;
    /// The freed blocks a sanitized build holds back.
    quarantine_bytes: u64;
    quarantine_count: u64;
    /// The address space.
    reserved_bytes: u64;
    /// The part of it the system lets the heap write.
    committed_bytes: u64;
    /// The part of it in physical memory now, `.none` where the system does not tell.
    resident_bytes: ?u64;
    /// The most `live_bytes` has been.
    peak_bytes: ?u64;
    allocations_count: ?u64;
    refused_count: ?u64;
};

/// How broken up the free blocks are: 0 for one block or none, near 1 for many small ones.
pub const Statistics.fragmentation := fn(statistics: *Statistics) -> f64 {
    if statistics.free_bytes == 0 {
        return 0;
    }
    let largest := convert.round_nearest(f64, statistics.free_largest_bytes);
    return 1 - largest / convert.round_nearest(f64, statistics.free_bytes);
};

/// Walks the heap and asks the system for each page, so it is for a report and not for every frame. It traps with kind
/// `memory` where the blocks do not add up, as a write past one leaves them.
pub const Heap.statistics := fn(heap: *Heap) -> Statistics {
    let numbers := heap.listing.numbers();
    let mut found := Statistics.{
        capacity_bytes = heap.capacity_bytes,
        live_bytes = 0,
        live_count = 0,
        free_bytes = 0,
        free_count = 0,
        free_largest_bytes = 0,
        quarantine_bytes = 0,
        quarantine_count = 0,
        reserved_bytes = heap.reservation.bytes.count,
        committed_bytes = heap.committed_bytes,
        resident_bytes = raw.resident_bytes(&heap.reservation),
        peak_bytes = numbers.peak_bytes,
        allocations_count = numbers.allocations_count,
        refused_count = numbers.refused_count,
    };
    let mut offset: u64 = 0;
    let mut before_bytes: u64 = 0;
    while offset < heap.end limit none {
        let header := heap.header(offset);
        let block_bytes := size_of_block(header);
        let is_whole := block_bytes >= BLOCK_BYTES_MIN and block_bytes <= heap.end - offset;
        meta.check(is_whole and before_bytes_of(header) == before_bytes, .memory, "a heap's block was written over");
        let state := header.size_and_state & STATE_MASK;
        if state == STATE_LIVE {
            found.live_bytes += block_bytes;
            found.live_count += 1;
        } else if state == STATE_FREE {
            found.free_bytes += block_bytes;
            found.free_count += 1;
            found.free_largest_bytes = math.max(found.free_largest_bytes, block_bytes);
        } else {
            found.quarantine_bytes += block_bytes;
            found.quarantine_count += 1;
        }
        before_bytes = block_bytes;
        offset += block_bytes;
    }
    let is_sum := found.live_bytes == heap.live_bytes and found.live_count == heap.live_count;
    meta.check(is_sum, .memory, "a heap's blocks do not add up");
    return found;
};

/// The heap in `context.live`, for a link from what lives in it; the default where the registry was full.
pub const Heap.object := fn(heap: *Heap) -> live.Object {
    return heap.listing.object;
};

/// A block of at least `block_bytes`, marked live, whose bytes after the header are aligned. In a sanitized build the
/// quarantine gives its blocks up before an allocation fails.
const Heap.block_take := fn(heap: *mut Heap, block_bytes: u64, alignment: u64) -> Result(u64, arena.OutOfMemory) {
    if block_bytes > heap.capacity_bytes or heap.live_bytes > heap.capacity_bytes - block_bytes {
        return .error(.out_of_memory);
    }
    // Room to move the start to the alignment, and to leave a whole block before it.
    let is_moved := alignment > GRANULE_BYTES;
    let searched_bytes := if is_moved { block_bytes + alignment + BLOCK_BYTES_MIN } else { block_bytes };
    let mut found := heap.block_find(searched_bytes);
    while found is .none and heap.quarantine_first != NOWHERE {
        heap.quarantine_release();
        found = heap.block_find(searched_bytes);
    }
    let .some(offset) := found else {
        return .error(.out_of_memory);
    };

    let mut start := offset;
    if is_moved {
        let bytes := offset + HEADER_BYTES;
        let mut gap := raw.up_to(bytes, alignment) - bytes;
        if gap > 0 and gap < BLOCK_BYTES_MIN {
            gap += alignment;
        }
        if gap > 0 {
            heap.block_split(offset, gap);
            start = offset + gap;
            heap.block_release(offset);
        }
    }
    if size_of_block(heap.header(start)) - block_bytes >= BLOCK_BYTES_MIN {
        heap.block_split(start, block_bytes);
        heap.block_release(start + block_bytes);
    }
    return start;
};

/// A block of at least `block_bytes`, taken off its list or added at the end, and marked live.
const Heap.block_find := fn(heap: *mut Heap, block_bytes: u64) -> ?u64 {
    if let .some(offset) := heap.bin_find(block_bytes) {
        heap.bin_remove(offset);
        heap.state_set(offset, STATE_LIVE);
        return .some(offset);
    }
    let offset := heap.end;
    if block_bytes > heap.reservation.bytes.count - offset {
        return .none;
    }
    let end := offset + block_bytes;
    if end > heap.committed_bytes {
        heap.committed_bytes = raw.commit_poisoned(&heap.reservation, heap.committed_bytes, end)?;
        heap.listing.committed(heap.committed_bytes);
    }
    heap.header_set(offset, header_of(block_bytes, STATE_LIVE, heap.last_bytes));
    heap.last_bytes = block_bytes;
    heap.end = end;
    return .some(offset);
};

/// Cuts a live block in two, the first of `first_bytes`, both live.
const Heap.block_split := fn(heap: *mut Heap, offset: u64, first_bytes: u64) {
    let header := heap.header(offset);
    let second_bytes := size_of_block(header) - first_bytes;
    let second := offset + first_bytes;
    heap.header_set(offset, header_of(first_bytes, STATE_LIVE, before_bytes_of(header)));
    heap.header_set(second, header_of(second_bytes, STATE_LIVE, first_bytes));
    heap.before_set(second + second_bytes, second_bytes);
};

/// Merges a block with the free ones beside it, and lists the result or, at the end, gives it back to the end.
const Heap.block_release := fn(heap: *mut Heap, offset: u64) {
    // Its own header says so too, where a merge or the end takes the block in, since a second free reads that one.
    heap.state_set(offset, STATE_FREE);
    let header := heap.header(offset);
    let mut start := offset;
    let mut size_bytes := size_of_block(header);
    let mut before_bytes := before_bytes_of(header);
    let mut row := row_of(header);

    if before_bytes > 0 {
        let before := heap.header(offset - before_bytes);
        if (before.size_and_state & STATE_MASK) == STATE_FREE {
            start = offset - before_bytes;
            heap.bin_remove(start);
            size_bytes += before_bytes;
            before_bytes = before_bytes_of(before);
            row = row_of(before);
        }
    }
    let after := start + size_bytes;
    if after < heap.end {
        let next := heap.header(after);
        if (next.size_and_state & STATE_MASK) == STATE_FREE {
            heap.bin_remove(after);
            size_bytes += size_of_block(next);
        }
    }

    if start + size_bytes == heap.end {
        heap.end = start;
        heap.last_bytes = before_bytes;
        return;
    }
    heap.header_set(start, header_of(size_bytes, STATE_FREE, before_bytes, row));
    heap.before_set(start + size_bytes, size_bytes);
    heap.bin_insert(start, size_bytes);
};

const Heap.quarantine := fn(heap: *mut Heap, offset: u64, block_bytes: u64) {
    raw.poison(meta.element(heap.reservation.bytes.start, offset), block_bytes);
    heap.state_set(offset, STATE_QUARANTINED);
    heap.links_set(offset, .{ next = NOWHERE, previous = NOWHERE });
    if heap.quarantine_last == NOWHERE {
        heap.quarantine_first = offset;
    } else {
        heap.links_set(heap.quarantine_last, .{ next = offset, previous = NOWHERE });
    }
    heap.quarantine_last = offset;
    heap.quarantine_bytes += block_bytes;
};

/// Lets the oldest block of the quarantine go.
const Heap.quarantine_release := fn(heap: *mut Heap) {
    let offset := heap.quarantine_first;
    heap.quarantine_first = heap.links(offset).next;
    if heap.quarantine_first == NOWHERE {
        heap.quarantine_last = NOWHERE;
    }
    heap.quarantine_bytes -= size_of_block(heap.header(offset));
    heap.block_release(offset);
};

/// A listed block of at least `block_bytes`. Every block of a list past the size's own is large enough; its own is
/// walked only when no later list has one.
const Heap.bin_find := fn(heap: *Heap, block_bytes: u64) -> ?u64 {
    let own := bin_of(block_bytes);
    let first := if block_bytes < SMALL_BYTES_MAX { own } else { own + 1 };
    let mut word := first / 64;
    if word < heap.bins_filled.count {
        let mut filled := heap.bins_filled[word] & (u64.maximum << first % 64);
        while filled == 0 and word + 1 < heap.bins_filled.count {
            word += 1;
            filled = heap.bins_filled[word];
        }
        if filled != 0 {
            return .some(heap.bins[word * 64 + bits.trailing_zeros(filled)]);
        }
    }
    let mut offset := heap.bins[own];
    while offset != NOWHERE {
        if size_of_block(heap.header(offset)) >= block_bytes {
            return .some(offset);
        }
        offset = heap.links(offset).next;
    }
    return .none;
};

const Heap.bin_insert := fn(heap: *mut Heap, offset: u64, block_bytes: u64) {
    let bin := bin_of(block_bytes);
    let next := heap.bins[bin];
    heap.links_set(offset, .{ next, previous = NOWHERE });
    if next != NOWHERE {
        heap.links_set(next, .{ next = heap.links(next).next, previous = offset });
    }
    heap.bins[bin] = offset;
    heap.bins_filled[bin / 64] = heap.bins_filled[bin / 64] | (u64.(1) << bin % 64);
};

const Heap.bin_remove := fn(heap: *mut Heap, offset: u64) {
    let links := heap.links(offset);
    if links.next != NOWHERE {
        heap.links_set(links.next, .{ next = heap.links(links.next).next, previous = links.previous });
    }
    if links.previous != NOWHERE {
        heap.links_set(links.previous, .{ next = links.next, previous = heap.links(links.previous).previous });
        return;
    }
    let bin := bin_of(size_of_block(heap.header(offset)));
    heap.bins[bin] = links.next;
    if links.next == NOWHERE {
        heap.bins_filled[bin / 64] = heap.bins_filled[bin / 64] & ~(u64.(1) << bin % 64);
    }
};

const Heap.state_set := fn(heap: *mut Heap, offset: u64, state: u64) {
    let header := heap.header(offset);
    let size_and_state := size_of_block(header) | state;
    heap.header_set(offset, .{ size_and_state, before_and_row = header.before_and_row });
};

/// Tells the block at `offset`, or the heap where that is its end, the size of the block before it.
const Heap.before_set := fn(heap: *mut Heap, offset: u64, before_bytes: u64) {
    if offset == heap.end {
        heap.last_bytes = before_bytes;
        return;
    }
    let header := heap.header(offset);
    let before_and_row := before_packed(before_bytes, row_of(header));
    heap.header_set(offset, .{ size_and_state = header.size_and_state, before_and_row });
};

const Heap.row_set := fn(heap: *mut Heap, offset: u64, row: u32) {
    let header := heap.header(offset);
    let before_and_row := before_packed(before_bytes_of(header), row);
    heap.header_set(offset, .{ size_and_state = header.size_and_state, before_and_row });
};

// Headers and links stay poisoned but while they are read or written here, so a write past a block traps.
const Heap.header := fn(heap: *Heap, offset: u64) -> Header {
    return peek(Header, meta.element(heap.reservation.bytes.start, offset));
};

const Heap.header_set := fn(heap: *mut Heap, offset: u64, header: Header) {
    poke(meta.element(heap.reservation.bytes.start, offset), header);
};

const Heap.links := fn(heap: *Heap, offset: u64) -> Links {
    return peek(Links, meta.element(heap.reservation.bytes.start, offset + HEADER_BYTES));
};

const Heap.links_set := fn(heap: *mut Heap, offset: u64, links: Links) {
    poke(meta.element(heap.reservation.bytes.start, offset + HEADER_BYTES), links);
};

const peek := fn(T: type, bytes: *mut u8) -> T {
    // A wrong free reads at any address, in a live block's bytes too, whose marks stay as they are. Such bytes are free to
    // use up to where the block's own end.
    let used_bytes := if raw.IS_SANITIZED { raw.unpoisoned_bytes(bytes, meta.size_of(T)) } else { 0 };
    raw.unpoison(bytes, meta.size_of(T));
    let value := *raw.typed(T, bytes);
    raw.poison(bytes, meta.size_of(T));
    raw.unpoison(bytes, used_bytes);
    return value;
};

const poke := fn(bytes: *mut u8, value: $T) {
    raw.unpoison(bytes, meta.size_of(T));
    *raw.typed(T, bytes) = value;
    raw.poison(bytes, meta.size_of(T));
};

const block_bytes_of := fn(size_bytes: u64) -> u64 {
    return raw.up_to(size_bytes, GRANULE_BYTES) + HEADER_BYTES;
};

const header_of := fn(block_bytes: u64, state: u64, before_bytes: u64, row: u32 = 0) -> Header {
    return .{ size_and_state = block_bytes | state, before_and_row = before_packed(before_bytes, row) };
};

const before_packed := fn(before_bytes: u64, row: u32) -> u64 {
    return if allocation.IS_TRACKED { (before_bytes << ROW_SHIFT) | row } else { before_bytes };
};

const before_bytes_of := fn(header: Header) -> u64 {
    return if allocation.IS_TRACKED {
        (header.before_and_row & ~ROW_MASK) >> ROW_SHIFT
    } else {
        header.before_and_row
    };
};

const row_of := fn(header: Header) -> u32 {
    return if allocation.IS_TRACKED { convert.truncate(u32, header.before_and_row & ROW_MASK) } else { 0 };
};

const size_of_block := fn(header: Header) -> u64 {
    return header.size_and_state & ~STATE_MASK;
};

/// The list of a block size: one for each granule up to `SMALL_BYTES_MAX`, then eight for each doubling.
const bin_of := fn(block_bytes: u64) -> u64 {
    if block_bytes < SMALL_BYTES_MAX {
        return block_bytes / GRANULE_BYTES;
    }
    let doubling := 63 - bits.leading_zeros(block_bytes);
    let eighth := (block_bytes >> (doubling - 3)) % 8;
    return SMALL_BINS + (doubling - 9) * 8 + eighth;
};
