//! What the indices of `std/geometry/spatial` share: what they answer with, and how they put it together.
scope search;

const .{ convert, live, math, slice } := scope "std";

/// No item, no node. Every capacity stays below it.
pub const NONE: u32 = u32.maximum;

/// More than what rounding moves an `f32` box's centre, its half size and their sum by, as a share of the coordinates.
/// The indices look this much further, so far from the origin they still find what a test of every box would.
pub const ROUNDING: f32 = 1.0 / 2097152.0;

/// Why an index did not take boxes. It is as it was before.
pub const BoxError := union {
    /// More than its capacity, or for a `refit` not as many as it holds.
    count_differs;
    /// The first item whose box holds no point, one with a NaN among them.
    box_empty: u32;
};

/// Whether every one can be an item's.
pub const boxes_check := fn(boxes: Slice(*$B)) -> Result(void, BoxError) {
    for id in 0 .. boxes.count {
        if boxes[id].is_empty() {
            return .error(.box_empty(convert.exact(u32, id)));
        }
    }
};

/// An item met by a ray or near a point, by how far it is.
pub const Hit := struct {
    id: u32 = 0;
    distance: f32 = 0.0;
};

/// Nearer, or as near with a smaller id, so no answer depends on the order the items were visited in.
pub const Hit.is_before := fn(hit: Hit, other: Hit) -> b8 {
    return hit.distance < other.distance or (hit.distance == other.distance and hit.id < other.id);
};

/// The ids a query matched, as many as fit, and how many there were.
pub const Matches := struct {
    ids: Slice(*mut u32);
    total: u64 = 0;
};

pub const Matches.add := fn(matches: *mut Matches, id: u32) {
    if matches.total < matches.ids.count {
        matches.ids[matches.total] = id;
    }
    matches.total += 1;
};

/// The first item a ray meets, of those offered.
pub const First := struct {
    hit: ?Hit = .none;
    /// How far an item may be to matter still.
    within: f32;
};

pub const First.offer := fn(first: *mut First, hit: Hit) {
    if let .some(held) := first.hit {
        if not hit.is_before(held) {
            return;
        }
    }
    first.hit = .some(hit);
    first.within = hit.distance;
};

/// The nearest items of those offered, as many as `hits` has room for. Their distances are squared until `finish`.
pub const Nearest := struct {
    /// A heap with the furthest at its root, the one the next has to beat.
    hits: Slice(*mut Hit);
    count: u64 = 0;
};

pub const Nearest.is_full := fn(nearest: *Nearest) -> b8 {
    return nearest.count == nearest.hits.count;
};

/// The squared distance past which nothing is taken any more.
pub const Nearest.bound := fn(nearest: *Nearest) -> f32 {
    return if nearest.is_full() { nearest.hits[0].distance } else { f32.infinity };
};

/// One at no distance, seen from a point with a NaN, is not taken.
pub const Nearest.offer := fn(nearest: *mut Nearest, hit: Hit)
requires nearest.hits.count > 0
{
    if math.is_nan(hit.distance) {
        return;
    }
    if nearest.is_full() {
        if hit.is_before(nearest.hits[0]) {
            nearest.hits[0] = hit;
            sink(nearest.hits);
        }
        return;
    }
    let mut place := nearest.count;
    nearest.hits[place] = hit;
    nearest.count += 1;
    while place > 0 and nearest.hits[(place - 1) / 2].is_before(nearest.hits[place]) limit iterations 64 {
        slice.swap(nearest.hits, place, (place - 1) / 2);
        place = (place - 1) / 2;
    }
};

/// What was kept, the nearest first, with real distances.
pub const Nearest.finish := fn(nearest: *mut Nearest) -> Slice(*mut Hit) {
    let kept: Slice(*mut Hit) = nearest.hits[..nearest.count];
    for hit in kept {
        hit.distance = math.sqrt(hit.distance);
    }
    // Two squares one step apart can share a root, and then stand by id, so the order is made from the roots.
    slice.sort_by(kept, fn(left, right) left.is_before(*right));
    return kept;
};

/// Puts the root of a heap that was replaced in its place.
const sink := fn(heap: Slice(*mut Hit)) {
    let mut place: u64 = 0;
    while true limit iterations 64 {
        let mut furthest := place;
        for child in 2 * place + 1 .. math.min(2 * place + 3, heap.count) {
            if heap[furthest].is_before(heap[child]) {
                furthest = child;
            }
        }
        if furthest == place {
            return;
        }
        slice.swap(heap, place, furthest);
        place = furthest;
    }
};

/// A node to look at, by how far it is.
pub const Visit := struct {
    node: u32 = 0;
    key: f32 = 0.0;
};

/// The nodes a walk down a tree has yet to look at. Its size follows from the tree's depth, so running out is a bug and
/// traps with kind `bounds`.
pub const Stack := struct(capacity: u64) {
    visits: Visit[capacity] = .{};
    count: u64 = 0;
};

pub const Stack.push := fn(stack: *mut Stack($capacity), visit: Visit) {
    stack.visits[stack.count] = visit;
    stack.count += 1;
};

pub const Stack.pop := fn(stack: *mut Stack($capacity)) -> ?Visit {
    if stack.count == 0 {
        return .none;
    }
    stack.count -= 1;
    return .some(stack.visits[stack.count]);
};

/// Pushes the children of a node so that the nearest is looked at first, which rules out most of the others.
pub const Stack.push_nearest_last := fn(stack: *mut Stack($capacity), children: Slice(*mut Visit)) {
    slice.sort_by(children, fn(left, right) left.key > right.key);
    for child in children {
        stack.push(*child);
    }
};

// Every index lists itself in `context.live` with these numbers.
pub const ITEMS: u64 = 0;
pub const NODES: u64 = 1;
pub const SEARCHES: u64 = 2;
/// Tests of an item's box: over `searches` it says whether the index suits what it holds.
pub const TESTS: u64 = 3;
/// Searches that looked at every item, because that was cheaper than the index or the index had nothing to offer.
pub const SCANS: u64 = 4;

pub const NUMBERS: live.Number[5] = .{
    .{ name = "items", measured_only = true },
    .{ name = "nodes", measured_only = true },
    .{ name = "searches", measured_only = true },
    .{ name = "boxes tested", measured_only = true },
    .{ name = "full scans", measured_only = true },
};

/// What one search cost, reported when it is over.
pub const Work := struct {
    tests: u64 = 0;
    is_scan: b8 = false;
};

pub const Work.report := fn(work: Work, object: live.Object) {
    if live.IS_MEASURING {
        context.live.add(object, SEARCHES);
        context.live.add(object, TESTS, work.tests);
        if work.is_scan {
            context.live.add(object, SCANS);
        }
    }
};

/// How many there are now, after a change.
pub const count_report := fn(object: live.Object, number: u64, count: u32) {
    if live.IS_MEASURING {
        context.live.set(object, number, count);
    }
};

pub const count_float := fn(count: u32) -> f32 {
    return convert.round_nearest(f32, count);
};
