//! A uniform grid over points, for "what is near here". Rebuilt whole by two passes over the places, with no list per
//! cell: the entries of one bucket lie side by side, in the order of their slots.
//!
//! The world is unbounded, so a cell's coordinates are hashed onto a number of buckets that grows with the entities,
//! a power of two from `BUCKETS_LEAST`, so a bucket holds a few cells' entries at most. An entry says which cell it was
//! put in, and answers for that cell alone, so two cells that share a bucket find nothing twice.
scope grid;

const arena := scope "std/arena";
const bits := scope "std/bits";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";

pub const Axes := enum u8 {
    /// `z` is a layer and decides nothing.
    two;
    three;
};

/// The fewest buckets a build uses, and the most a grid has room for, 64 MiB of starts.
const BUCKETS_LEAST: u64 = 4096;
const BUCKETS_MOST: u64 = 1 << 24;

/// What a slot's bucket is while it is indexed in none: past every bucket.
const BUCKET_NONE: u32 = 1 << 31;

/// Large primes, one an axis, so neighbours land apart.
const PRIME_X: u64 = 73856093;
const PRIME_Y: u64 = 19349663;
const PRIME_Z: u64 = 83492791;

/// Of the cells an `s32` counts, how many each way the grid uses: past it a place is too far out to be found.
const REACH_SHARE: f32 = 0.5;

const Entry := struct {
    cell: s32x3;
    slot: u32;
};

pub const Grid := struct {
    cell: f32;
    axes: Axes;
    /// Where each bucket's entries start, and one more for the end of the last. Room for `BUCKETS_MOST` at most, the
    /// first `bucket_mask + 2` in use.
    starts: Slice(*mut u32);
    entries: Slice(*mut Entry);
    /// The bucket each slot was put in by the last build, `BUCKET_NONE` for one that is in none. It saves the second
    /// pass of a build the hash.
    slots_bucket: Slice(*mut u32);
    /// The buckets of the last build, less one: a power of two less one, which a hash is cut to.
    bucket_mask: u32 = 0;
    /// Entries in use, and points of the last build that are at no finite place or too far out.
    count: u32 = 0;
    left_out: u32 = 0;
} requires cell > 0.0;

pub const Grid.create := fn(
    memory: *mut arena.Arena,
    capacity: u32,
    cell: f32,
    axes: Axes,
) -> Result(Grid, arena.OutOfMemory)
requires math.is_finite(cell) and cell > 0.0
{
    let buckets_most := buckets_for(u64.(capacity), BUCKETS_MOST);
    return .value(
        .{
            cell,
            axes,
            // Nothing reads them before a build has filled them.
            starts = memory.push_uninitialized(u32, buckets_most + 1)!,
            entries = memory.push_uninitialized(Entry, u64.(capacity))!,
            slots_bucket = memory.push_uninitialized(u32, u64.(capacity))!,
            bucket_mask = convert.exact(u32, BUCKETS_LEAST - 1),
        },
    );
};

/// The power of two from `BUCKETS_LEAST` that is at least `count`, and no more than `most`, a power of two itself.
const buckets_for := fn(count: u64, most: u64) -> u64 {
    let mut buckets: u64 = BUCKETS_LEAST;
    while buckets < count and buckets < most limit iterations 32 {
        buckets *= 2;
    }
    return buckets;
};

/// Makes it answer as `source` does. Both were created over the same capacity.
pub const Grid.copy_from := fn(grid: *mut Grid, source: *Grid)
requires source.count <= grid.entries.count
{
    grid.cell = source.cell;
    grid.axes = source.axes;
    grid.bucket_mask = source.bucket_mask;
    grid.count = source.count;
    grid.left_out = source.left_out;
    let starts_count := u64.(source.bucket_mask) + 2;
    storage.copy(grid.starts[0 .. starts_count], source.starts[0 .. starts_count]);
    storage.copy(grid.entries[0 .. u64.(source.count)], source.entries[0 .. u64.(source.count)]);
};

/// What one that was built holds.
pub const Grid.bytes := fn(grid: *Grid) -> u64 {
    return (u64.(grid.bucket_mask) + 2) * meta.size_of(u32) + u64.(grid.count) * meta.size_of(Entry);
};

/// How far from the origin along each axis a place may be and still be found.
pub const Grid.reach := fn(grid: *Grid) -> f32 {
    return grid.cell * convert.round_nearest(f32, s32.maximum) * REACH_SHARE;
};

pub const Grid.holds := fn(grid: *Grid, place: f32x3) -> b8 {
    let across := math.abs(place);
    let reach := grid.reach();
    // A NaN compares false, so it is held by no grid.
    return across.x < reach and across.y < reach and (grid.axes is .two or across.z < reach);
};

const Grid.cell_of := fn(grid: *Grid, place: f32x3) -> s32x3 {
    let scaled := place / grid.cell;
    return .{
        convert.truncate(s32, math.floor(scaled.x)),
        convert.truncate(s32, math.floor(scaled.y)),
        if grid.axes is .two { 0 } else { convert.truncate(s32, math.floor(scaled.z)) },
    };
};

const bucket_of := fn(cell: s32x3, mask: u32) -> u32 {
    let x := u64.(math.bits(cell.x)) *% PRIME_X;
    let y := u64.(math.bits(cell.y)) *% PRIME_Y;
    let z := u64.(math.bits(cell.z)) *% PRIME_Z;
    return convert.truncate(u32, (x ^ y ^ z) & u64.(mask));
};

/// Indexes every slot `is_member` answers for.
@trace("world.index")
pub const Grid.build := fn(grid: *mut Grid, places: Slice(*f32x3), members: Slice(*u64)) {
    let buckets := buckets_for(members_count(members), u64.(grid.starts.count) - 1);
    grid.bucket_mask = convert.exact(u32, buckets - 1);
    storage.fill(grid.starts[0 .. buckets + 1], 0);
    grid.count = 0;
    grid.left_out = 0;
    // The first pass counts each bucket one place further on, so the running sum gives where it starts.
    for slot in 0 .. places.count {
        if not is_member(members, slot) {
            grid.slots_bucket[slot] = BUCKET_NONE;
            continue;
        }
        if not grid.holds(places[slot]) {
            grid.left_out += 1;
            grid.slots_bucket[slot] = BUCKET_NONE;
            continue;
        }
        let bucket := bucket_of(grid.cell_of(places[slot]), grid.bucket_mask);
        grid.slots_bucket[slot] = bucket;
        grid.starts[bucket + 1] += 1;
        grid.count += 1;
    }
    for bucket in 0 .. buckets {
        grid.starts[bucket + 1] += grid.starts[bucket];
    }
    // The second pass fills from each start and leaves it at the bucket's end, which is the next one's start.
    for slot in 0 .. places.count {
        let bucket := grid.slots_bucket[slot];
        if bucket == BUCKET_NONE {
            continue;
        }
        let next := &mut grid.starts[bucket];
        grid.entries[*next] = .{ cell = grid.cell_of(places[slot]), slot = convert.truncate(u32, slot) };
        *next += 1;
    }
    let mut before: u32 = 0;
    for bucket in 0 .. buckets {
        let end := grid.starts[bucket];
        grid.starts[bucket] = before;
        before = end;
    }
};

const members_count := fn(members: Slice(*u64)) -> u64 {
    let mut count: u64 = 0;
    for word in members {
        count += bits.count_ones(*word);
    }
    return count;
};

const is_member := fn(members: Slice(*u64), slot: u64) -> b8 {
    return ((members[slot >> 6] >> (slot & 63)) & 1) == 1;
};

/// The slots indexed in a cell the box touches: every one inside it and some beside it.
pub const Candidates := struct {
    grid: *Grid;
    low: s32x3;
    high: s32x3;
    at: s32x3;
    entry: u32;
    end: u32;
    /// The box touches more cells than there are buckets, so every entry is asked once instead.
    is_whole: b8;
};

pub const Candidates.Item := u32;

pub const Grid.candidates := fn(grid: *Grid, low: f32x3, high: f32x3) -> Candidates {
    let mut found: Candidates = .{
        grid,
        low = .{ 0, 0, 0 },
        high = .{ 0, 0, 0 },
        at = .{ 0, 0, 0 },
        entry = 0,
        end = 0,
        is_whole = true,
    };
    let is_ordered := low.x <= high.x and low.y <= high.y and (grid.axes is .two or low.z <= high.z);
    if grid.count == 0 or not is_ordered {
        return found;
    }
    // Within the cells there are, so an infinite box is every cell and no conversion traps.
    let reach := grid.reach();
    let edge: f32x3 = .{ reach, reach, reach };
    found.low = grid.cell_of(math.clamp(low, -edge ..= edge));
    found.high = grid.cell_of(math.clamp(high, -edge ..= edge));
    if cells_between(found.low, found.high) > f64.(grid.bucket_mask) + 1.0 {
        found.end = grid.count;
        return found;
    }
    found.is_whole = false;
    found.at = found.low;
    found.bucket_enter();
    return found;
};

const cells_between := fn(low: s32x3, high: s32x3) -> f64 {
    let x := f64.(high.x) - f64.(low.x) + 1.0;
    let y := f64.(high.y) - f64.(low.y) + 1.0;
    let z := f64.(high.z) - f64.(low.z) + 1.0;
    return x * y * z;
};

const Candidates.bucket_enter := fn(found: *mut Candidates) {
    let bucket := bucket_of(found.at, found.grid.bucket_mask);
    found.entry = found.grid.starts[bucket];
    found.end = found.grid.starts[bucket + 1];
};

pub const Candidates.next := fn(found: *mut Candidates) -> ?u32 {
    loop limit none {
        while found.entry < found.end limit none {
            let entry := &found.grid.entries[found.entry];
            found.entry += 1;
            if found.is_whole or is_cell(entry.cell, found.at) {
                return .some(entry.slot);
            }
        }
        if found.is_whole or is_cell(found.at, found.high) {
            return .none;
        }
        if found.at.x < found.high.x {
            found.at.x += 1;
        } else if found.at.y < found.high.y {
            found.at.x = found.low.x;
            found.at.y += 1;
        } else {
            found.at.x = found.low.x;
            found.at.y = found.low.y;
            found.at.z += 1;
        }
        found.bucket_enter();
    }
};

pub const Candidates.walk := fn(found: Candidates) -> Candidates {
    return found;
};

const is_cell := fn(left: s32x3, right: s32x3) -> b8 {
    return left.x == right.x and left.y == right.y and left.z == right.z;
};
