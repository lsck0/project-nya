//! A world too large to hold at once, cut into square cells of ground. Each update names the cells to build and the
//! ones to drop as a focus moves, within a budget. The game does both, from a file, a seed or the network.
//!
//! ```nya
//! let changes := stream.update(.{ player.x, player.z });
//! for cell in changes.unloaded { village_drop(cell); }
//! for cell in changes.loaded { village_build(cell); }
//! ```
//!
//! A cell comes when its nearest point is within `load_radius` and goes past the wider `unload_radius`, so walking
//! along a border drops nothing. One way of the focus gives the same changes in the same order.
//!
//! What the cells hold is the world's, and a scene saves it. So a save keeps `cells` beside the scene and a load hands
//! them to `cells_set`, or the next updates would build every cell a second time.
scope stream;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const hash := scope "std/hash";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const slice := scope "std/slice";
const value := scope "engine/world/value";

const RESIDENT: u64 = 0;
const PENDING: u64 = 1;
const LOADS: u64 = 2;
const UNLOADS: u64 = 3;
const STREAM: live.Kind = .{
    name = "world stream",
    numbers = .{ .{ name = "cells" }, .{ name = "pending" }, .{ name = "loads" }, .{ name = "unloads" } },
};

/// Cells the unload radius may span: past it the room for them is no longer sensible.
const CELLS_ACROSS_MOST: f32 = 512.0;

/// How many cells from the origin the focus counts, exact in an `f32`. Past it the focus is at the edge.
const CELL_FURTHEST: f32 = 536870912.0;

/// A square of ground, from `x` to `x + 1` and `z` to `z + 1` sides.
pub const StreamCell := struct {
    x: s32;
    z: s32;
};

pub const StreamOptions := struct {
    name: String = "world";
    cell_size: f32;
    load_radius: f32;
    unload_radius: f32;
    /// The most one update names, which is what one frame may cost.
    loads: u32 = 1;
    unloads: u32 = 2;
} requires cell_size > 0.0 and math.is_finite(cell_size) and load_radius > 0.0 and unload_radius > load_radius
    and math.is_finite(unload_radius) and unload_radius <= cell_size * CELLS_ACROSS_MOST and loads > 0 and unloads > 0;

pub const StreamChange := struct {
    /// Nearest first.
    loaded: Slice(*StreamCell);
    /// Furthest first.
    unloaded: Slice(*StreamCell);
};

const Candidate := struct {
    cell: StreamCell;
    /// Squared.
    distance: f32;
    /// Where a resident cell stands in `resident`, for one that is to go.
    index: u32 = 0;
};

pub const Stream := struct {
    options: StreamOptions;
    /// Cells there are, in no order.
    resident: Slice(*mut StreamCell);
    count: u32 = 0;
    /// The most at once.
    count_most: u32 = 0;
    /// Within reach and left for a later update.
    pending: u32 = 0;
    loads: u64 = 0;
    unloads: u64 = 0;
    /// How far the focus may go from `focus_last` before a cell is due to load or to unload; 0 where one is due, or
    /// nothing is known. An update that the focus has not gone that far for names nothing, and asks no cell.
    slack: f32 = 0.0;
    focus_last: f32x2 = .{ 0.0, 0.0 };
    /// Whether each cell around the focus is there, for the update under way.
    present: Slice(*mut b8);
    loaded: Slice(*mut Candidate);
    unloaded: Slice(*mut Candidate);
    cells_loaded: Slice(*mut StreamCell);
    cells_unloaded: Slice(*mut StreamCell);
    object: live.Object = .{};
};

/// Cells from the focus' own to the last one a disc of this radius reaches, along one axis.
const reach_of := fn(radius: f32, cell_size: f32) -> s32 {
    return convert.truncate(s32, math.floor(radius / cell_size)) + 1;
};

/// Takes room for every cell the two radii can keep.
pub const Stream.create := fn(
    memory: *mut arena.Arena,
    options: StreamOptions,
    site: meta.Location = meta.caller(),
) -> Result(Stream, arena.OutOfMemory) {
    let reach := reach_of(options.unload_radius, options.cell_size);
    let mut capacity: u64 = 0;
    for z in -reach ..= reach {
        for x in -reach ..= reach {
            // The gap to a cell is at least a side short of its offset, wherever in its own cell the focus stands.
            let gap_x := convert.round_nearest(f32, math.max(math.abs(x) - 1, 0)) * options.cell_size;
            let gap_z := convert.round_nearest(f32, math.max(math.abs(z) - 1, 0)) * options.cell_size;
            if gap_x * gap_x + gap_z * gap_z <= options.unload_radius * options.unload_radius {
                capacity += 1;
            }
        }
    }
    // Twice over, so where the focus jumps to loads before all it left behind is dropped.
    capacity *= 2;
    let side := u64.(math.bits(2 * reach_of(options.load_radius, options.cell_size) + 1));
    let object := context.live.open(&STREAM, options.name, site);
    context.live.capacity_set(object, RESIDENT, capacity);
    return .value(
        .{
            options,
            resident = memory.push_uninitialized(StreamCell, capacity, site)!,
            present = memory.push_uninitialized(b8, side * side, site)!,
            loaded = memory.push_uninitialized(Candidate, u64.(options.loads), site)!,
            unloaded = memory.push_uninitialized(Candidate, u64.(options.unloads), site)!,
            cells_loaded = memory.push_uninitialized(StreamCell, u64.(options.loads), site)!,
            cells_unloaded = memory.push_uninitialized(StreamCell, u64.(options.unloads), site)!,
            object,
        },
    );
};

/// Takes it off `context.live`. What the cells hold is the game's to drop, and `cells` lists them.
#resource.Release
pub const Stream.destroy := fn(stream: *mut Stream) {
    context.live.close(stream.object);
    stream.object = .{};
};

pub const Stream.cells := fn(stream: *Stream) -> Slice(*StreamCell) {
    return stream.resident[0 .. stream.count];
};

pub const Stream.contains := fn(stream: *Stream, cell: StreamCell) -> b8 {
    for resident in stream.cells() {
        if resident.x == cell.x and resident.z == cell.z {
            return true;
        }
    }
    return false;
};

/// From a place on x and z to the nearest point of a cell, 0 inside it.
pub const Stream.distance := fn(stream: *Stream, cell: StreamCell, place: f32x2) -> f32 {
    return math.sqrt(stream.distance_squared(cell, place));
};

const Stream.distance_squared := fn(stream: *Stream, cell: StreamCell, place: f32x2) -> f32 {
    let size := stream.options.cell_size;
    let low: f32x2 = f32x2.{ convert.round_nearest(f32, cell.x), convert.round_nearest(f32, cell.z) } * size;
    let zero: f32x2 = .{ 0.0, 0.0 };
    let gap := math.max(math.max(low - place, place - (low + size)), zero);
    return math.dot(gap, gap);
};

/// Says which cells are there, in place of those the stream knew: after a load, the ones the save had of `cells`. One
/// named twice is there once. More than there is room for are refused, and nothing changes.
pub const Stream.cells_set := fn(stream: *mut Stream, cells: Slice(*StreamCell)) -> Result(void, union { full; }) {
    if cells.count > stream.resident.count {
        return .error(.full);
    }
    for index in 0 .. cells.count {
        stream.resident[index] = cells[index];
    }
    // Sorted, those that are the same stand side by side.
    let named := stream.resident[0 .. cells.count];
    slice.sort_unstable_by(named, fn(left, right) left.z < right.z or (left.z == right.z and left.x < right.x));
    stream.count = 0;
    for index in 0 .. named.count {
        let cell := named[index];
        if index == 0 or cell != stream.resident[stream.count - 1] {
            stream.resident[stream.count] = cell;
            stream.count += 1;
        }
    }
    stream.pending = 0;
    stream.slack = 0.0;
    stream.count_most = math.max(stream.count_most, stream.count);
    context.live.set(stream.object, RESIDENT, u64.(stream.count));
    context.live.set(stream.object, PENDING, 0);
};

/// Moves the focus to a place on x and z, and changes nothing where that is no place. The slices stand until the next
/// update.
@trace("world.stream")
pub const Stream.update := fn(stream: *mut Stream, focus: f32x2) -> StreamChange {
    if not math.is_finite(focus) {
        return .{ loaded = .{}, unloaded = .{} };
    }
    if stream.is_settled(focus) {
        return .{ loaded = .{}, unloaded = .{} };
    }
    stream.slack = f32.infinity;
    let unloads := stream.unload_far(focus);
    let loads := stream.load_near(focus);
    // Right after a change the next update looks again, which also takes in the cells that came.
    if loads > 0 or unloads > 0 or stream.pending > 0 {
        stream.slack = 0.0;
    }
    stream.focus_last = focus;
    stream.unloads += u64.(unloads);
    stream.loads += u64.(loads);
    stream.count_most = math.max(stream.count_most, stream.count);
    context.live.set(stream.object, RESIDENT, u64.(stream.count));
    context.live.set(stream.object, PENDING, u64.(stream.pending));
    context.live.set(stream.object, LOADS, stream.loads);
    context.live.set(stream.object, UNLOADS, stream.unloads);
    return .{ loaded = stream.cells_loaded[0 .. loads], unloaded = stream.cells_unloaded[0 .. unloads] };
};

/// Whether the focus is where no cell can have come due since `focus_last`: each distance changes by no more than the
/// focus went, and the margin takes in what an `f32` gets wrong far from the origin.
const Stream.is_settled := fn(stream: *Stream, focus: f32x2) -> b8 {
    if not (stream.slack > 0.0) {
        return false;
    }
    let travelled := math.length(focus - stream.focus_last);
    let rounding := 1.0e-5 * (1.0 + math.max(math.abs(focus.x), math.abs(focus.y)));
    return travelled * 2.0 + rounding < stream.slack;
};

/// First, so the room is there for this update's loads. A resident cell that is kept bounds how far the focus may go.
const Stream.unload_far := fn(stream: *mut Stream, focus: f32x2) -> u32 {
    let radius := stream.options.unload_radius;
    let mut kept: u32 = 0;
    let mut stays_furthest: f32 = 0.0;
    for index in 0 .. stream.count {
        let cell := stream.resident[index];
        let distance := stream.distance_squared(cell, focus);
        if distance > radius * radius {
            candidate_keep(stream.unloaded, &mut kept, .{ cell, distance, index }, .furthest);
        } else {
            stays_furthest = math.max(stays_furthest, distance);
        }
    }
    stream.slack = math.min(stream.slack, radius - math.sqrt(stays_furthest));
    for at in 0 .. kept {
        let removed := stream.unloaded[at];
        stream.cells_unloaded[at] = removed.cell;
        stream.count -= 1;
        // The last takes its place, and a cell still to go that was the last now stands there.
        let last := stream.count;
        stream.resident[removed.index] = stream.resident[last];
        for later in at + 1 .. kept {
            if stream.unloaded[later].index == last {
                stream.unloaded[later].index = removed.index;
            }
        }
    }
    return kept;
};

const cell_under := fn(place: f32, size: f32) -> s32 {
    return convert.truncate(s32, math.clamp(math.floor(place / size), -CELL_FURTHEST ..= CELL_FURTHEST));
};

const Stream.load_near := fn(stream: *mut Stream, focus: f32x2) -> u32 {
    let size := stream.options.cell_size;
    let radius := stream.options.load_radius;
    let reach := reach_of(radius, size);
    let side := 2 * reach + 1;
    let corner_x := cell_under(focus.x, size) - reach;
    let corner_z := cell_under(focus.y, size) - reach;
    for present in stream.present {
        *present = false;
    }
    for cell in stream.cells() {
        // In 64 bits, since a file may name any cell.
        let x := s64.(cell.x) - s64.(corner_x);
        let z := s64.(cell.z) - s64.(corner_z);
        if x >= 0 and x < s64.(side) and z >= 0 and z < s64.(side) {
            stream.present[math.bits(z * s64.(side) + x)] = true;
        }
    }
    let room := stream.resident.count - u64.(stream.count);
    let budget := math.min(u64.(stream.options.loads), room);
    let mut wanted: u32 = 0;
    let mut kept: u32 = 0;
    // The nearest absent cell that is not wanted, and the nearest any cell past the window is.
    let mut unwanted_nearest: f32 = f32.infinity;
    for z in 0 .. side {
        for x in 0 .. side {
            if stream.present[math.bits(z * side + x)] {
                continue;
            }
            let cell: StreamCell = .{ x = corner_x + x, z = corner_z + z };
            let distance := stream.distance_squared(cell, focus);
            if distance <= radius * radius {
                wanted += 1;
                candidate_keep(stream.loaded[0 .. budget], &mut kept, .{ cell, distance }, .nearest);
            } else {
                unwanted_nearest = math.min(unwanted_nearest, distance);
            }
        }
    }
    let past_window := convert.round_nearest(f32, reach) * size - radius;
    stream.slack = math.min(stream.slack, math.min(past_window, math.sqrt(unwanted_nearest) - radius));
    for index in 0 .. kept {
        stream.cells_loaded[index] = stream.loaded[index].cell;
        stream.resident[stream.count] = stream.loaded[index].cell;
        stream.count += 1;
    }
    stream.pending = wanted - kept;
    return kept;
};

const First := enum u8 {
    nearest;
    furthest;
};

/// Ties go by z and then x, so no order of the resident cells shows.
const is_before := fn(left: Candidate, right: Candidate, first: First) -> b8 {
    if left.distance != right.distance {
        return (left.distance < right.distance) == (first is .nearest);
    }
    if left.cell.z != right.cell.z {
        return left.cell.z < right.cell.z;
    }
    return left.cell.x < right.cell.x;
};

/// Keeps the first of all candidates, in order, as many as `kept` holds.
const candidate_keep := fn(kept: Slice(*mut Candidate), count: *mut u32, candidate: Candidate, first: First) {
    let mut at := *count;
    while at > 0 and is_before(candidate, kept[at - 1], first) limit iterations u32.maximum {
        at -= 1;
    }
    if u64.(at) >= kept.count {
        return;
    }
    let mut last := math.min(u64.(*count), kept.count - 1);
    while last > u64.(at) limit iterations u32.maximum {
        kept[last] = kept[last - 1];
        last -= 1;
    }
    kept[at] = candidate;
    if u64.(*count) < kept.count {
        *count += 1;
    }
};

// GOING BACK

/// Which cells are there at one moment, for a `rewind.History` that keeps it.
pub const StreamCopy := struct {
    resident: Slice(*mut StreamCell);
    count: u32 = 0;
    is_taken: b8 = false;
};

pub const Stream.Copy := StreamCopy;

pub const Stream.copy_create := fn(stream: *Stream, memory: *mut arena.Arena) -> Result(StreamCopy, error.Error) {
    return .value(.{ resident = memory.push_uninitialized(StreamCell, stream.resident.count)! });
};

/// Its memory goes with the arena.
pub const Stream.copy_destroy := fn(copy: *mut StreamCopy) {
    copy.is_taken = false;
};

pub const Stream.copy_take := fn(stream: *mut Stream, copy: *mut StreamCopy) -> Result(void, error.Error) {
    copy.is_taken = false;
    if copy.resident.count != stream.resident.count {
        return .error(value.CopyError.other_capacity);
    }
    for index in 0 .. stream.count {
        copy.resident[index] = stream.resident[index];
    }
    copy.count = stream.count;
    copy.is_taken = true;
};

pub const Stream.copy_ready := fn(stream: *mut Stream, copy: *StreamCopy) -> Result(void, error.Error) {
    if not copy.is_taken {
        return .error(value.CopyError.empty);
    }
    if copy.resident.count != stream.resident.count {
        return .error(value.CopyError.other_capacity);
    }
};

pub const Stream.copy_restore := fn(stream: *mut Stream, copy: *StreamCopy) {
    for index in 0 .. copy.count {
        stream.resident[index] = copy.resident[index];
    }
    stream.count = copy.count;
    stream.slack = 0.0;
    context.live.set(stream.object, RESIDENT, u64.(stream.count));
};

/// The same whatever order the cells came in, since that shows in no update.
pub const Stream.digest := fn(stream: *Stream) -> u64 {
    let mut sum: u64 = 0;
    for cell in stream.cells() {
        let mut hasher := hash.Hasher.create(0);
        value.digest(&mut hasher, cell);
        sum = sum +% hasher.finish();
    }
    return sum;
};
