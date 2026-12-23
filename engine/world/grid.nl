//! A uniform grid over points, for "what is near here". Rebuilt whole by two passes over the places, with no list per
//! cell: the entries of one bucket lie side by side, in the order of their slots.
//!
//! The world is unbounded, so a cell's coordinates are hashed onto a fixed number of buckets. An entry says which cell
//! it was put in, and answers for that cell alone, so two cells that share a bucket find nothing twice.
scope grid;

const arena := scope "std/arena";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";

pub const Axes := enum u8 {
    /// `z` is a layer and decides nothing.
    two;
    three;
};

const BUCKETS: u32 = 4096;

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
    /// Where each bucket's entries start, and one more for the end of the last.
    starts: Slice(*mut u32);
    entries: Slice(*mut Entry);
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
    return .value(
        .{
            cell,
            axes,
            // Nothing reads them before a build has filled them.
            starts = memory.push_uninitialized(u32, BUCKETS + 1)!,
            entries = memory.push_uninitialized(Entry, u64.(capacity))!,
        },
    );
};

/// Makes it answer as `source` does. Both were created over the same capacity.
pub const Grid.copy_from := fn(grid: *mut Grid, source: *Grid)
requires source.count <= grid.entries.count
{
    grid.cell = source.cell;
    grid.axes = source.axes;
    grid.count = source.count;
    grid.left_out = source.left_out;
    for bucket in 0 .. source.starts.count {
        grid.starts[bucket] = source.starts[bucket];
    }
    for index in 0 .. source.count {
        grid.entries[index] = source.entries[index];
    }
};

/// What one that was built holds.
pub const Grid.bytes := fn(grid: *Grid) -> u64 {
    return grid.starts.count * meta.size_of(u32) + u64.(grid.count) * meta.size_of(Entry);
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

const bucket_of := fn(cell: s32x3) -> u32 {
    let x := u64.(math.bits(cell.x)) *% PRIME_X;
    let y := u64.(math.bits(cell.y)) *% PRIME_Y;
    let z := u64.(math.bits(cell.z)) *% PRIME_Z;
    return convert.truncate(u32, (x ^ y ^ z) & u64.(BUCKETS - 1));
};

/// Indexes every slot `is_member` answers for.
@trace("world.index")
pub const Grid.build := fn(grid: *mut Grid, places: Slice(*f32x3), members: Slice(*u64)) {
    for start in grid.starts {
        *start = 0;
    }
    grid.count = 0;
    grid.left_out = 0;
    // The first pass counts each bucket one place further on, so the running sum gives where it starts.
    for slot in 0 .. places.count {
        if not is_member(members, slot) {
            continue;
        }
        if not grid.holds(places[slot]) {
            grid.left_out += 1;
            continue;
        }
        grid.starts[bucket_of(grid.cell_of(places[slot])) + 1] += 1;
        grid.count += 1;
    }
    for bucket in 0 .. BUCKETS {
        grid.starts[bucket + 1] += grid.starts[bucket];
    }
    // The second pass fills from each start and leaves it at the bucket's end, which is the next one's start.
    for slot in 0 .. places.count {
        if not is_member(members, slot) or not grid.holds(places[slot]) {
            continue;
        }
        let cell := grid.cell_of(places[slot]);
        let next := &mut grid.starts[bucket_of(cell)];
        grid.entries[*next] = .{ cell, slot = convert.truncate(u32, slot) };
        *next += 1;
    }
    let mut before: u32 = 0;
    for bucket in 0 .. BUCKETS {
        let end := grid.starts[bucket];
        grid.starts[bucket] = before;
        before = end;
    }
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
    if cells_between(found.low, found.high) > f64.(BUCKETS) {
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
    let bucket := bucket_of(found.at);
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
