//! A bounding volume hierarchy: a binary tree of boxes built from the top over all items at once. Each split sorts the
//! centres into bins along the widest axis and cuts where a random line would meet the fewest boxes.
scope bounds_tree;

const .{ arena, convert, live, math, meta, slice } := scope "std";
const .{ Box, Ray } := scope "std/geometry";
const search := scope "std/geometry/spatial/search";
const .{ BoxError, Hit } := search;

pub const CAPACITY_MAX: u32 = 1 << 30;

/// Items a leaf holds before a split is even weighed.
const LEAF_ITEMS := 4;

/// More than these are split though it does not pay, so that many boxes in one place make no leaf that every search has
/// to go through.
const LEAF_ITEMS_FORCED := 16;

const BINS := 16;

/// A node this deep is a leaf whatever it holds, which bounds every walk.
const DEPTH_MAX := 48;

/// A walk takes one node off and puts two on for each level.
const STACK_CAPACITY := DEPTH_MAX + 2;

const BOUNDS_TREE: live.Kind = .{ name = "spatial bounds tree", numbers = search.NUMBERS[..] };

const Node := struct(V: type) {
    box: Box(V) = .{};
    /// A leaf's first place in `order`, or the first of two children that stand side by side, always after this node.
    first: u32 = 0;
    /// Items of a leaf, 0 for a node with children.
    count: u32 = 0;
};

/// `V` is `f32x2` or `f32x3`.
pub const BoundsTree := struct(V: type) {
    count: u32 = 0;
    node_count: u32 = 0;
    nodes: Slice(*mut Node(V));
    /// The items, those of a leaf side by side.
    order: Slice(*mut u32);
    boxes: Slice(*mut Box(V));
    /// The boxes in the order of `order`, so that a leaf's boxes lie side by side and a search reads them in a row.
    leaf_boxes: Slice(*mut Box(V));
    /// Read only by `build`.
    centers: Slice(*mut V);
    object: live.Object = .{};
};

pub const BoundsTree.create := fn(
    memory: *mut arena.Arena,
    options: struct { capacity: u32; name: String = "spatial bounds tree"; },
    site: meta.Location = meta.caller(),
) -> Result(BoundsTree($V), union { capacity_invalid; out_of_memory; }) {
    if options.capacity == 0 or options.capacity > CAPACITY_MAX {
        return .error(.capacity_invalid);
    }
    // A binary tree with a leaf for each item has one node less than this.
    let node_capacity := options.capacity * 2;
    let mut tree: BoundsTree(V) = .{
        nodes = memory.push_uninitialized(Node(V), node_capacity, site)!,
        order = memory.push_uninitialized(u32, options.capacity, site)!,
        boxes = memory.push_uninitialized(Box(V), options.capacity, site)!,
        leaf_boxes = memory.push_uninitialized(Box(V), options.capacity, site)!,
        centers = memory.push_uninitialized(V, options.capacity, site)!,
    };
    tree.object = context.live.open(&BOUNDS_TREE, options.name, site);
    context.live.capacity_set(tree.object, search.ITEMS, options.capacity);
    context.live.capacity_set(tree.object, search.NODES, node_capacity);
    return .value(tree);
};

#resource.Release
pub const BoundsTree.close := fn(tree: *mut BoundsTree($V), site: meta.Location = meta.caller()) {
    context.live.close(tree.object, site);
};

/// Holds `boxes` and nothing else, item 0 the first of them.
pub const BoundsTree.build := fn(tree: *mut BoundsTree($V), boxes: Slice(*Box(V))) -> Result(void, BoxError) {
    if boxes.count > tree.boxes.count {
        return .error(.count_differs);
    }
    tree.boxes_take(boxes)!;
    tree.count = convert.exact(u32, boxes.count);
    tree.node_count = 0;
    for id in 0 .. tree.count {
        tree.order[id] = id;
        tree.centers[id] = tree.boxes[id].center();
    }
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    if tree.count > 0 {
        tree.nodes[0] = .{ count = tree.count };
        tree.node_count = 1;
        stack.push(.{});
    }
    // The key of a visit is the node's depth here.
    while let .some(.{ node as index, key as depth }) := stack.pop() limit none {
        let node := &mut tree.nodes[index];
        // A node that a split made has its box already; the root and those of a cut in half do not.
        if node.box.is_empty() {
            node.box = tree.leaf_bounds(*node);
        }
        if node.count <= LEAF_ITEMS or depth + 1.0 >= DEPTH_MAX {
            continue;
        }
        let split := tree.split(*node);
        if split.left_count == 0 {
            continue;
        }
        let left := tree.node_count;
        tree.node_count += 2;
        tree.nodes[left] = .{ box = split.left_box, first = node.first, count = split.left_count };
        tree.nodes[left + 1] = .{
            box = split.right_box,
            first = node.first + split.left_count,
            count = node.count - split.left_count,
        };
        node.first = left;
        node.count = 0;
        stack.push(.{ node = left, key = depth + 1.0 });
        stack.push(.{ node = left + 1, key = depth + 1.0 });
    }
    tree.leaf_boxes_fill();
    search.count_report(tree.object, search.ITEMS, tree.count);
    search.count_report(tree.object, search.NODES, tree.node_count);
};

/// New boxes for the same items under the tree as it stands: far quicker than `build`, and right after small moves.
/// After large ones every search is still exact but slow, which `statistics` shows as a rising `cost`.
pub const BoundsTree.refit := fn(tree: *mut BoundsTree($V), boxes: Slice(*Box(V))) -> Result(void, BoxError) {
    if boxes.count != tree.count {
        return .error(.count_differs);
    }
    tree.boxes_take(boxes)!;
    tree.leaf_boxes_fill();
    // Children come after their parent, so going backward each is done before it.
    for step in 0 .. tree.node_count {
        let node := &mut tree.nodes[tree.node_count - 1 - step];
        node.box = if node.count > 0 {
            tree.leaf_bounds_filled(*node)
        } else {
            tree.nodes[node.first].box.hull(tree.nodes[node.first + 1].box)
        };
    }
};

/// The box of an item the tree holds.
pub const BoundsTree.box := fn(tree: *BoundsTree($V), id: u32) -> Box(V)
requires id < tree.count
{
    return tree.boxes[id];
};

/// The items that overlap `region`.
pub const BoundsTree.query := fn(tree: *BoundsTree($V), region: $R, found: Slice(*mut u32)) -> u64 {
    let mut matches: search.Matches = .{ ids = found };
    let mut work: search.Work = .{};
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    if tree.count > 0 {
        stack.push(.{});
    }
    while let .some(visit) := stack.pop() limit none {
        let node := &tree.nodes[visit.node];
        if not region.overlaps(node.box) {
            continue;
        }
        if node.count == 0 {
            stack.push(.{ node = node.first + 1 });
            stack.push(.{ node = node.first });
            continue;
        }
        let ids := tree.items_of(*node);
        let boxes := tree.boxes_of(*node);
        for place in 0 .. ids.count {
            work.tests += 1;
            if region.overlaps(boxes[place]) {
                matches.add(ids[place]);
            }
        }
    }
    work.report(tree.object);
    return matches.total;
};

/// The first item the ray enters, no further than `within`.
pub const BoundsTree.raycast := fn(tree: *BoundsTree($V), ray: Ray(V), within: f32 = f32.infinity) -> ?Hit {
    let mut first: search.First = .{ within };
    let mut work: search.Work = .{};
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    if tree.count > 0 {
        if let .some(key) := ray.entry(tree.nodes[0].box, within) {
            stack.push(.{ key });
        }
    }
    while let .some(visit) := stack.pop() limit none {
        if visit.key > first.within {
            continue;
        }
        let node := &tree.nodes[visit.node];
        if node.count == 0 {
            let mut children: search.Stack(2) = .{};
            for child in node.first .. node.first + 2 {
                if let .some(key) := ray.entry(tree.nodes[child].box, first.within) {
                    children.push(.{ node = child, key });
                }
            }
            stack.push_nearest_last(children.view());
            continue;
        }
        let ids := tree.items_of(*node);
        let boxes := tree.boxes_of(*node);
        for place in 0 .. ids.count {
            work.tests += 1;
            if let .some(distance) := ray.entry(boxes[place], first.within) {
                first.offer(.{ id = ids[place], distance });
            }
        }
    }
    work.report(tree.object);
    return first.hit;
};

/// The items nearest to `point`, 0 away where they hold it, as many as `hits` has room for. Returns the filled part.
pub const BoundsTree.nearest := fn(tree: *BoundsTree($V), point: V, hits: Slice(*mut Hit)) -> Slice(*mut Hit) {
    let mut nearest: search.Nearest = .{ hits };
    let mut work: search.Work = .{};
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    if tree.count > 0 and hits.count > 0 {
        stack.push(.{ key = tree.nodes[0].box.distance_squared(point) });
    }
    while let .some(visit) := stack.pop() limit none {
        if visit.key > nearest.bound() {
            continue;
        }
        let node := &tree.nodes[visit.node];
        if node.count == 0 {
            let mut children: search.Stack(2) = .{};
            for child in node.first .. node.first + 2 {
                children.push(.{ node = child, key = tree.nodes[child].box.distance_squared(point) });
            }
            stack.push_nearest_last(children.view());
            continue;
        }
        let ids := tree.items_of(*node);
        let boxes := tree.boxes_of(*node);
        for place in 0 .. ids.count {
            work.tests += 1;
            nearest.offer(.{ id = ids[place], distance = boxes[place].distance_squared(point) });
        }
    }
    work.report(tree.object);
    return nearest.finish();
};

/// How good the tree is.
pub const Statistics := struct {
    items: u32;
    capacity: u64;
    nodes: u32;
    leaves: u32 = 0;
    /// Of the deepest leaf, the root being 0.
    depth: u32 = 0;
    items_most: u32 = 0;
    /// The boxes a random line through the root's box is expected to be tested against, nodes and items. Lower is
    /// better, and one that grew by half since `build` says to build again.
    cost: f32 = 0.0;
};

/// Walks every node.
pub const BoundsTree.statistics := fn(tree: *BoundsTree($V)) -> Statistics {
    let mut result: Statistics = .{ items = tree.count, capacity = tree.boxes.count, nodes = tree.node_count };
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    if tree.count > 0 {
        stack.push(.{});
    }
    let mut deepest: f32 = 0.0;
    while let .some(.{ node as index, key as depth }) := stack.pop() limit none {
        let node := &tree.nodes[index];
        let surface := node.box.surface();
        result.cost += surface * search.count_float(1 + node.count);
        deepest = math.max(deepest, depth);
        if node.count > 0 {
            result.leaves += 1;
            result.items_most = math.max(result.items_most, node.count);
            continue;
        }
        stack.push(.{ node = node.first, key = depth + 1.0 });
        stack.push(.{ node = node.first + 1, key = depth + 1.0 });
    }
    let whole := if tree.count > 0 { tree.nodes[0].box.surface() } else { 0.0 };
    result.cost = if whole > 0.0 { result.cost / whole } else { 0.0 };
    result.depth = convert.exact(u32, deepest);
    return result;
};

const BoundsTree.boxes_take := fn(tree: *mut BoundsTree($V), boxes: Slice(*Box(V))) -> Result(void, BoxError) {
    search.boxes_check(boxes)!;
    for id in 0 .. boxes.count {
        tree.boxes[id] = boxes[id];
    }
};

const BoundsTree.items_of := fn(tree: *BoundsTree($V), leaf: Node(V)) -> Slice(*u32) {
    return tree.order[leaf.first .. leaf.first + leaf.count];
};

/// The boxes of `items_of`, in the same order.
const BoundsTree.boxes_of := fn(tree: *BoundsTree($V), leaf: Node(V)) -> Slice(*Box(V)) {
    return tree.leaf_boxes[leaf.first .. leaf.first + leaf.count];
};

/// Copies each item's box to its place in `order`, so a leaf's boxes lie side by side.
const BoundsTree.leaf_boxes_fill := fn(tree: *mut BoundsTree($V)) {
    for place in 0 .. tree.count {
        tree.leaf_boxes[place] = tree.boxes[tree.order[place]];
    }
};

const BoundsTree.leaf_bounds := fn(tree: *BoundsTree($V), leaf: Node(V)) -> Box(V) {
    let mut bounds: Box(V) = .{};
    for id in tree.items_of(leaf) {
        bounds = bounds.hull(tree.boxes[*id]);
    }
    return bounds;
};

/// `leaf_bounds` once `leaf_boxes_fill` has run.
const BoundsTree.leaf_bounds_filled := fn(tree: *BoundsTree($V), leaf: Node(V)) -> Box(V) {
    let mut bounds: Box(V) = .{};
    for box in tree.boxes_of(leaf) {
        bounds = bounds.hull(*box);
    }
    return bounds;
};

const Bin := struct(V: type) {
    box: Box(V) = .{};
    count: u32 = 0;
};

const Bin.joined := fn(bin: Bin($V), other: Bin(V)) -> Bin(V) {
    return .{ box = bin.box.hull(other.box), count = bin.count + other.count };
};

/// What its items cost as one leaf.
const Bin.cost := fn(bin: Bin($V)) -> f32 {
    return bin.box.surface() * search.count_float(bin.count);
};

/// How a leaf divides: how many items go to the left child, 0 where it is better left whole, and the boxes of the two
/// children where the cut that chose them has them. Where it has not, they are empty and `build` takes them from the items.
const Split := struct(V: type) {
    left_count: u32 = 0;
    left_box: Box(V) = .{};
    right_box: Box(V) = .{};
};

/// Sorts the items of a leaf to be split into those of its left child and then those of its right one.
const BoundsTree.split := fn(tree: *mut BoundsTree($V), leaf: Node(V)) -> Split(V) {
    let mut centers: Box(V) = .{};
    for id in tree.items_of(leaf) {
        let center := tree.centers[*id];
        centers = centers.hull(Box(V).{ low = center, high = center });
    }
    let size := centers.size();
    let mut axis: u64 = 0;
    for other in 1 .. math.lanes_count(V) {
        if size[other] > size[axis] {
            axis = other;
        }
    }
    // No plane goes between items whose centres are in one place, so a large run of them is cut in half as it lies.
    let halved: Split(V) = .{ left_count = if leaf.count > LEAF_ITEMS_FORCED { leaf.count / 2 } else { 0 } };
    if not (size[axis] > 0.0) {
        return halved;
    }
    let start := centers.low[axis];
    let scale := BINS / size[axis];
    let mut bins: Bin(V)[BINS] = .{};
    for id in tree.items_of(leaf) {
        let bin := &mut bins[bin_of(tree.centers[*id][axis], start, scale)];
        *bin = bin.joined(.{ box = tree.boxes[*id], count = 1 });
    }
    // From the right, each entry everything from its bin on.
    let mut rights := bins;
    for step in u64.(2) ..= BINS {
        rights[BINS - step] = rights[BINS - step].joined(rights[BINS - step + 1]);
    }
    let mut left: Bin(V) = .{};
    let mut cut: u64 = 0;
    let mut cut_cost: f32 = f32.infinity;
    let mut cut_left: Bin(V) = .{};
    for bin in u64.(1) .. BINS {
        left = left.joined(bins[bin - 1]);
        if left.count == 0 or rights[bin].count == 0 {
            continue;
        }
        let cost := left.cost() + rights[bin].cost();
        if cost < cut_cost {
            cut = bin;
            cut_cost = cost;
            cut_left = left;
        }
    }
    if cut == 0 {
        return halved;
    }
    // Split, a line that meets the node is tested against its box once more.
    let surface := leaf.box.surface();
    if surface + cut_cost >= surface * search.count_float(leaf.count) and leaf.count <= LEAF_ITEMS_FORCED {
        return .{};
    }
    let mut low := leaf.first;
    let mut high := leaf.first + leaf.count;
    while low < high limit none {
        if bin_of(tree.centers[tree.order[low]][axis], start, scale) < cut {
            low += 1;
        } else {
            high -= 1;
            slice.swap(tree.order, low, high);
        }
    }
    return .{ left_count = low - leaf.first, left_box = cut_left.box, right_box = rights[cut].box };
};

/// The bin of a centre. A NaN, the centre of an endless box, is in the first.
const bin_of := fn(center: f32, start: f32, scale: f32) -> u64 {
    let place := (center - start) * scale;
    if not (place >= 0.0) {
        return 0;
    }
    return if place < BINS - 1 { convert.truncate(u64, place) } else { BINS - 1 };
};
