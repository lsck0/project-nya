//! A spatial hash: space cut into equal cells, each item filed under the cell its centre is in, the cells hashed into
//! buckets so that only the filled ones cost anything. A search looks as far past its region as the largest item
//! reaches, so one huge item slows them all: use `LooseTree` for those.
scope hash_grid;

const .{ arena, convert, live, math, meta } := scope "std";
const .{ Box, Ray } := scope "std/geometry";
const search := scope "std/geometry/spatial/search";
const .{ BoxError, Hit, NONE } := search;

pub const CAPACITY_MAX: u32 = 1 << 30;

/// Cells are numbered up to here either way, and what lies beyond is filed in the last. Far enough from the ends of
/// `s32` that a neighbourhood of any cell has numbers.
const CELL_LIMIT := 268435456;

/// A ray that crosses more borders than this is tested against every item. Below it a border and the way to the next
/// one always add up to more than the border.
const BORDERS_MAX := 1048576.0;

const HASH_GRID: live.Kind = .{ name = "spatial hash grid", numbers = search.NUMBERS[..] };

/// Its cell on each axis, 0 on one the vector does not have.
const Cell := s32[3];

/// What a walk along a bucket reads of each item: 16 bytes, so four items to a cache line.
const Link := struct {
    cell: Cell;
    next: u32;
};

/// `V` is `f32x2` or `f32x3`.
pub const HashGrid := struct(V: type) {
    cell_size: f32;
    count: u32 = 0;
    /// Half the size of the largest item since `clear`, on each axis. It comes down again where the last item that had it
    /// is removed, so one huge item that left does not widen every later search.
    reach: V = meta.zero(V);
    /// How many items have exactly `reach` for their half size, on each axis, so that a removal knows whether the reach
    /// is still held.
    reach_holders: u32[3] = .{ 0, 0, 0 };
    /// Around every item since `clear`.
    extent: Box(V) = .{};
    boxes: Slice(*mut Box(V));
    /// Each item's cell and the next item of its bucket, so that a step along a bucket's list reads one place. The items
    /// of one bucket are a list, so one is taken out without a search.
    links: Slice(*mut Link);
    previous: Slice(*mut u32);
    /// The items it holds side by side, `count` of them, so that looking at each costs nothing for the rest.
    held: Slice(*mut u32);
    /// Where in `held` each item is, `NONE` for one the grid does not hold.
    places: Slice(*mut u32);
    /// The first item of each, a power of two of them.
    buckets: Slice(*mut u32);
    object: live.Object = .{};
};

pub const HashGrid.create := fn(
    memory: *mut arena.Arena,
    options: struct { capacity: u32; cell_size: f32; name: String = "spatial hash grid"; },
    site: meta.Location = meta.caller(),
) -> Result(HashGrid($V), union { capacity_invalid; cell_size_invalid; out_of_memory; }) {
    if options.capacity == 0 or options.capacity > CAPACITY_MAX {
        return .error(.capacity_invalid);
    }
    if not (options.cell_size > 0.0 and options.cell_size < f32.infinity) {
        return .error(.cell_size_invalid);
    }
    let mut bucket_count: u64 = 1;
    while bucket_count < u64.(options.capacity) * 2 limit iterations 32 {
        bucket_count *= 2;
    }
    let mut grid: HashGrid(V) = .{
        cell_size = options.cell_size,
        boxes = memory.push_uninitialized(Box(V), options.capacity, site)!,
        links = memory.push_uninitialized(Link, options.capacity, site)!,
        previous = memory.push_uninitialized(u32, options.capacity, site)!,
        held = memory.push_uninitialized(u32, options.capacity, site)!,
        places = memory.push_uninitialized(u32, options.capacity, site)!,
        buckets = memory.push_uninitialized(u32, bucket_count, site)!,
    };
    for head in grid.buckets {
        *head = NONE;
    }
    for place in grid.places {
        *place = NONE;
    }
    grid.object = context.live.open(&HASH_GRID, options.name, site);
    context.live.capacity_set(grid.object, search.ITEMS, options.capacity);
    return .value(grid);
};

#resource.Release
pub const HashGrid.close := fn(grid: *mut HashGrid($V), site: meta.Location = meta.caller()) {
    context.live.close(grid.object, site);
};

pub const HashGrid.clear := fn(grid: *mut HashGrid($V)) {
    for id in grid.held[..grid.count] {
        grid.buckets[grid.bucket_of(grid.links[*id].cell)] = NONE;
        grid.places[*id] = NONE;
    }
    grid.count = 0;
    grid.reach = meta.zero(V);
    grid.reach_holders = .{ 0, 0, 0 };
    grid.extent = .{};
    search.count_report(grid.object, search.ITEMS, 0);
};

/// Holds `boxes` and nothing else, item 0 the first of them.
pub const HashGrid.build := fn(grid: *mut HashGrid($V), boxes: Slice(*Box(V))) -> Result(void, BoxError) {
    if boxes.count > grid.boxes.count {
        return .error(.count_differs);
    }
    search.boxes_check(boxes)!;
    grid.clear();
    for id in 0 .. boxes.count {
        grid.file(convert.exact(u32, id), boxes[id]);
    }
    search.count_report(grid.object, search.ITEMS, grid.count);
};

pub const HashGrid.contains := fn(grid: *HashGrid($V), id: u32) -> b8 {
    return id < grid.places.count and grid.places[id] != NONE;
};

/// The box of an item the grid holds.
pub const HashGrid.box := fn(grid: *HashGrid($V), id: u32) -> Box(V)
requires grid.contains(id)
{
    return grid.boxes[id];
};

pub const HashGrid.add := fn(grid: *mut HashGrid($V), id: u32, box: Box(V)) -> Result(void, BoxError)
requires id < grid.boxes.count and not grid.contains(id)
{
    if box.is_empty() {
        return .error(.box_empty(id));
    }
    grid.file(id, box);
    search.count_report(grid.object, search.ITEMS, grid.count);
};

pub const HashGrid.remove := fn(grid: *mut HashGrid($V), id: u32)
requires grid.contains(id)
{
    let next := grid.links[id].next;
    let removed := grid.boxes[id];
    let previous := grid.previous[id];
    if previous == NONE {
        grid.buckets[grid.bucket_of(grid.links[id].cell)] = next;
    } else {
        grid.links[previous].next = next;
    }
    if next != NONE {
        grid.previous[next] = previous;
    }
    // The last one takes its place.
    grid.count -= 1;
    let place := grid.places[id];
    let last := grid.held[grid.count];
    grid.held[place] = last;
    grid.places[last] = place;
    grid.places[id] = NONE;
    grid.reach_release(removed);
    search.count_report(grid.object, search.ITEMS, grid.count);
};

/// Its new box. Next to nothing while the centre stays in its cell.
pub const HashGrid.move := fn(grid: *mut HashGrid($V), id: u32, box: Box(V)) -> Result(void, BoxError)
requires grid.contains(id)
{
    if box.is_empty() {
        return .error(.box_empty(id));
    }
    if grid.links[id].cell == grid.cell_at(box.center()) {
        let before := grid.boxes[id];
        grid.boxes[id] = box;
        // The new box first, so that a walk over the items for the reach that `before` leaves meets it.
        grid.bounds_grow(box);
        grid.reach_release(before);
        return;
    }
    grid.remove(id);
    grid.add(id, box)!;
};

/// The items that overlap `region`.
pub const HashGrid.query := fn(grid: *HashGrid($V), region: $R, found: Slice(*mut u32)) -> u64 {
    let bounds: Box(V) = region.bounds();
    if grid.count == 0 or bounds.is_empty() {
        return 0;
    }
    let mut matches: search.Matches = .{ ids = found };
    let mut work: search.Work = .{};
    let range := grid.reached(bounds);
    if range.cell_count() > grid.count {
        work.is_scan = true;
        for id in grid.held[..grid.count] {
            work.tests += 1;
            if region.overlaps(grid.boxes[*id]) {
                matches.add(*id);
            }
        }
    } else {
        for z in range.low[2] ..= range.high[2] {
            for y in range.low[1] ..= range.high[1] {
                for x in range.low[0] ..= range.high[0] {
                    for id in grid.items_of(.{ x, y, z }) {
                        work.tests += 1;
                        if region.overlaps(grid.boxes[id]) {
                            matches.add(id);
                        }
                    }
                }
            }
        }
    }
    work.report(grid.object);
    return matches.total;
};

/// The first item the ray enters, no further than `within`.
pub const HashGrid.raycast := fn(grid: *HashGrid($V), ray: Ray(V), within: f32 = f32.infinity) -> ?Hit {
    if grid.count == 0 {
        return .none;
    }
    // Every item is in the extent, so the walk covers only where the ray is.
    let .some(span) := ray.span(grid.extent, within) else {
        return .none;
    };
    let mut first: search.First = .{ within };
    let mut work: search.Work = .{};
    // The walk counts from where the ray enters the extent, so its numbers stay small however far off the ray started.
    // What the start was rounded by stays, and is looked past.
    let start := ray.at(span.enter);
    let length := span.leave - span.enter;
    let rounding := (math.abs(ray.origin) + math.abs(ray.direction) * span.leave) * (2.0 * search.ROUNDING);
    // For each axis how far the ray goes between two borders of cells, and where it meets the next one.
    let mut stride: f32[3] = .{ f32.infinity, f32.infinity, f32.infinity };
    let mut border: f32[3] = .{ f32.infinity, f32.infinity, f32.infinity };
    let mut borders_total: f32 = 1.0;
    let mut cells_per_step: f32 = 1.0;
    let mut is_moving: b8 = false;
    for axis in 0 .. math.lanes_count(V) {
        // Between two borders the ray is in one cell, so what is looked at is that one and the slack on both sides.
        cells_per_step *= 2.0 + math.ceil(2.0 * (grid.reach[axis] + rounding[axis]) / grid.cell_size);
        let speed := ray.direction[axis];
        if speed == 0.0 {
            continue;
        }
        is_moving = true;
        let cell := grid.cell_along(start[axis]);
        let ahead := convert.round_nearest(f32, if speed > 0.0 { cell + 1 } else { cell }) * grid.cell_size;
        stride[axis] = grid.cell_size / math.abs(speed);
        border[axis] = math.max((ahead - start[axis]) / speed, 0.0);
        borders_total += length / stride[axis] + 1.0;
    }
    // Asked for what holds: a world too wide to count its cells is searched item by item.
    let is_short := borders_total <= BORDERS_MAX
        and borders_total * cells_per_step <= search.count_float(grid.count);
    if not (is_moving and is_short) {
        work.is_scan = true;
        for id in grid.held[..grid.count] {
            work.tests += 1;
            if let .some(distance) := ray.entry(grid.boxes[*id], first.within) {
                first.offer(.{ id = *id, distance });
            }
        }
        work.report(grid.object);
        return first.hit;
    }
    // One stretch begins where the last ended, whatever the borders were rounded to, so none of the ray is left out.
    let mut from: f32 = 0.0;
    // Nothing further on can be nearer than what was found.
    while from <= first.within - span.enter + span.leave * search.ROUNDING limit none {
        let to := math.min(math.min(border[0], border[1]), math.min(border[2], length));
        let near := start + ray.direction * from;
        let far := start + ray.direction * to;
        let range := grid.reached(.{ low = math.min(near, far) - rounding, high = math.max(near, far) + rounding });
        for z in range.low[2] ..= range.high[2] {
            for y in range.low[1] ..= range.high[1] {
                for x in range.low[0] ..= range.high[0] {
                    for id in grid.items_of(.{ x, y, z }) {
                        work.tests += 1;
                        if let .some(distance) := ray.entry(grid.boxes[id], first.within) {
                            first.offer(.{ id, distance });
                        }
                    }
                }
            }
        }
        if to >= length {
            break;
        }
        for axis in u64.(0) .. 3 {
            if border[axis] == to {
                border[axis] += stride[axis];
                break;
            }
        }
        from = to;
    }
    work.report(grid.object);
    return first.hit;
};

/// The items nearest to `point`, 0 away where they hold it, as many as `hits` has room for. Returns the filled part.
pub const HashGrid.nearest := fn(grid: *HashGrid($V), point: V, hits: Slice(*mut Hit)) -> Slice(*mut Hit) {
    let mut nearest: search.Nearest = .{ hits };
    if hits.count == 0 or grid.count == 0 {
        return nearest.finish();
    }
    let mut work: search.Work = .{};
    let center := grid.cell_at(point);
    let filled := grid.range_of(grid.extent);
    let axes := math.lanes_count(V);
    let mut shell_last: s32 = 0;
    let mut reach: f32 = 0.0;
    let mut furthest: f32 = 0.0;
    for axis in 0 .. axes {
        shell_last = math.max(shell_last, center[axis] - filled.low[axis]);
        shell_last = math.max(shell_last, filled.high[axis] - center[axis]);
        reach = math.max(reach, grid.reach[axis]);
        furthest = math.max(furthest, math.abs(point[axis]));
    }
    // Shell by shell outward. Once shell `n` is done, whatever is left is filed at least `n` cells away.
    let mut cells_visited: u64 = 0;
    for shell in 0 ..= shell_last {
        let depth := if axes == 3 { shell } else { 0 };
        for z in -depth ..= depth {
            for y in -shell ..= shell {
                // A row on a face of the shell is new from end to end, any other only at its two ends.
                let is_face := shell == 0 or math.abs(y) == shell or (axes == 3 and math.abs(z) == shell);
                let mut x := -shell;
                while x <= shell limit none {
                    for id in grid.items_of(.{ center[0] + x, center[1] + y, center[2] + z }) {
                        work.tests += 1;
                        nearest.offer(.{ id, distance = grid.boxes[id].distance_squared(point) });
                    }
                    cells_visited += 1;
                    x += if is_face { 1 } else { 2 * shell };
                }
            }
        }
        // Less than and not equal, since one just as far with a smaller id would come first.
        let passed := convert.round_nearest(f32, shell) * grid.cell_size;
        let cleared := passed - reach - (furthest + passed) * search.ROUNDING;
        if cleared > 0.0 and nearest.bound() < cleared * cleared {
            break;
        }
        if cells_visited > grid.count {
            // Cheaper from here on to look at every item, and those met already are in the heap: start over.
            work.is_scan = true;
            nearest.count = 0;
            for id in grid.held[..grid.count] {
                work.tests += 1;
                nearest.offer(.{ id = *id, distance = grid.boxes[*id].distance_squared(point) });
            }
            break;
        }
    }
    work.report(grid.object);
    return nearest.finish();
};

/// How well the cells suit the items: with a good cell size `chain_longest` is a few, and `reach` under a cell.
pub const Statistics := struct {
    items: u32;
    capacity: u64;
    cell_size: f32;
    /// Of the largest item since `clear`, on its widest axis.
    reach: f32;
    buckets: u64;
    buckets_used: u64 = 0;
    chain_longest: u64 = 0;
};

/// Walks every bucket.
pub const HashGrid.statistics := fn(grid: *HashGrid($V)) -> Statistics {
    let mut reach: f32 = 0.0;
    for axis in 0 .. math.lanes_count(V) {
        reach = math.max(reach, grid.reach[axis]);
    }
    let mut result: Statistics = .{
        items = grid.count,
        capacity = grid.boxes.count,
        cell_size = grid.cell_size,
        reach,
        buckets = grid.buckets.count,
    };
    for head in grid.buckets {
        let mut chain: u64 = 0;
        let mut id := *head;
        while id != NONE limit none {
            chain += 1;
            id = grid.links[id].next;
        }
        result.buckets_used += if chain > 0 { 1 } else { 0 };
        result.chain_longest = math.max(result.chain_longest, chain);
    }
    return result;
};

/// Files a new item under its cell and widens the bounds to it.
const HashGrid.file := fn(grid: *mut HashGrid($V), id: u32, box: Box(V))
requires not box.is_empty()
{
    let cell := grid.cell_at(box.center());
    let bucket := grid.bucket_of(cell);
    let head := grid.buckets[bucket];
    grid.boxes[id] = box;
    grid.links[id] = .{ cell, next = head };
    grid.held[grid.count] = id;
    grid.places[id] = grid.count;
    grid.previous[id] = NONE;
    grid.buckets[bucket] = id;
    if head != NONE {
        grid.previous[head] = id;
    }
    grid.count += 1;
    grid.bounds_grow(box);
};

const HashGrid.bounds_grow := fn(grid: *mut HashGrid($V), box: Box(V)) {
    let half := box.size() * 0.5;
    for axis in 0 .. math.lanes_count(V) {
        // Asked for what is larger, so a box whose sides are the same infinity, a NaN apart, reaches nowhere.
        if half[axis] > grid.reach[axis] {
            grid.reach[axis] = half[axis];
            grid.reach_holders[axis] = 1;
        } else if half[axis] == grid.reach[axis] {
            grid.reach_holders[axis] += 1;
        }
    }
    grid.extent = grid.extent.hull(box);
};

/// Takes back what `bounds_grow` counted of a box that no longer stands: where the last item to have the reach on an axis
/// goes, the reach is that of the largest left, found by a walk over the items. A reach of 0 has nothing to come down to.
const HashGrid.reach_release := fn(grid: *mut HashGrid($V), box: Box(V)) {
    let half := box.size() * 0.5;
    for axis in 0 .. math.lanes_count(V) {
        if half[axis] != grid.reach[axis] or grid.reach[axis] <= 0.0 {
            continue;
        }
        grid.reach_holders[axis] -= 1;
        if grid.reach_holders[axis] == 0 {
            grid.reach_rescan(axis);
        }
    }
};

/// The reach on one axis from the items held now, and how many have it.
const HashGrid.reach_rescan := fn(grid: *mut HashGrid($V), axis: u64) {
    let mut reach: f32 = 0.0;
    let mut holders: u32 = 0;
    for id in grid.held[..grid.count] {
        let half := grid.boxes[*id].size()[axis] * 0.5;
        if half > reach {
            reach = half;
            holders = 1;
        } else if half == reach {
            holders += 1;
        }
    }
    grid.reach[axis] = reach;
    grid.reach_holders[axis] = holders;
};

const HashGrid.cell_along := fn(grid: *HashGrid($V), coordinate: f32) -> s32 {
    let scaled := math.floor(coordinate / grid.cell_size);
    // Asked for what holds, so a NaN has a cell too.
    if not (scaled > -CELL_LIMIT) {
        return -CELL_LIMIT;
    }
    return if scaled < CELL_LIMIT { convert.exact(s32, scaled) } else { CELL_LIMIT };
};

const HashGrid.cell_at := fn(grid: *HashGrid($V), point: V) -> Cell {
    let mut cell: Cell = .{ 0, 0, 0 };
    for axis in 0 .. math.lanes_count(V) {
        cell[axis] = grid.cell_along(point[axis]);
    }
    return cell;
};

/// The multipliers are xxHash32's primes. The shift brings the high bits down, which the mask would drop.
const HashGrid.bucket_of := fn(grid: *HashGrid($V), cell: Cell) -> u64 {
    let mixed := (math.bits(cell[0]) *% 0x9E3779B1)
        ^ (math.bits(cell[1]) *% 0x85EBCA77)
        ^ (math.bits(cell[2]) *% 0xC2B2AE3D);
    return (mixed ^ (mixed >> 15)) & (grid.buckets.count - 1);
};

/// Cells from `low` to `high`, both in it.
const CellRange := struct {
    low: Cell;
    high: Cell;
};

const HashGrid.range_of := fn(grid: *HashGrid($V), box: Box(V)) -> CellRange {
    return .{ low = grid.cell_at(box.low), high = grid.cell_at(box.high) };
};

/// The cells of the items that may touch a box that is not empty: as far around it as the largest of them reaches.
const HashGrid.reached := fn(grid: *HashGrid($V), box: Box(V)) -> CellRange {
    let below := grid.reach + (math.abs(box.low) + grid.reach) * search.ROUNDING;
    let above := grid.reach + (math.abs(box.high) + grid.reach) * search.ROUNDING;
    return grid.range_of(.{ low = box.low - below, high = box.high + above });
};

/// Saturating: three spans of the whole range are past 64 bits.
const CellRange.cell_count := fn(range: CellRange) -> u64 {
    let mut count: u64 = 1;
    for axis in u64.(0) .. 3 {
        count = math.multiply_saturate(count, convert.exact(u64, range.high[axis] - range.low[axis] + 1));
    }
    return count;
};

/// The items filed under one cell, passing over those of others that share its bucket, so that a search over many cells
/// meets every item once.
const CellItems := struct(V: type) {
    grid: *HashGrid(V);
    cell: Cell;
    id: u32;
};

const CellItems.Item := u32;

const HashGrid.items_of := fn(grid: *HashGrid($V), cell: Cell) -> CellItems(V) {
    return .{ grid, cell, id = grid.buckets[grid.bucket_of(cell)] };
};

const CellItems.next := fn(items: *mut CellItems($V)) -> ?u32 {
    while items.id != NONE limit none {
        let id := items.id;
        let link := items.grid.links[id];
        items.id = link.next;
        if link.cell == items.cell {
            return .some(id);
        }
    }
    return .none;
};
