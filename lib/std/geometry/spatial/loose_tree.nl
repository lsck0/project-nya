//! A loose quadtree or octree. A node takes items from twice its own cell, so one that is no larger than the cell fits
//! wherever in it its centre is: its size picks the depth, its centre the path, and moving it within the cell changes
//! nothing. Items larger than the world or outside it stay at the root, where every search looks at them.
scope loose_tree;

const .{ arena, convert, live, math, meta } := scope "std";
const .{ Box, Ray } := scope "std/geometry";
const search := scope "std/geometry/spatial/search";
const .{ BoxError, Hit, NONE } := search;

pub const CAPACITY_MAX: u32 = 1 << 29;

/// The deepest a tree goes: twelve halvings take a world of 4 km down to cells of a metre.
pub const DEPTH_MAX: u32 = 12;

/// Nodes made room for. When all are in use an item stays higher up than it could, which costs time and no answer.
const NODES_PER_ITEM := 2;
const NODES_MIN: u32 = 64;

/// A walk takes one node off and puts at most eight on for each level.
const STACK_CAPACITY := (DEPTH_MAX + 1) * 8;

const ROOT: u32 = 0;

const LOOSE_TREE: live.Kind = .{ name = "spatial loose tree", numbers = search.NUMBERS[..] };

const Node := struct(V: type) {
    center: V = meta.zero(V);
    /// Of its cell. What it holds may reach as far again past it.
    half_size: f32 = 0.0;
    depth: u32 = 0;
    /// The node above, or for a node not in use the next such.
    parent: u32 = NONE;
    /// By which side of the centre they are on, bit 0 for x, 1 for y and 2 for z.
    children: u32[8] = .{ NONE, NONE, NONE, NONE, NONE, NONE, NONE, NONE };
    first_item: u32 = NONE;
    /// In it and in every node below.
    item_count: u32 = 0;
};

/// `V` is `f32x2` or `f32x3`.
pub const LooseTree := struct(V: type) {
    count: u32 = 0;
    /// The one asked for, or less where the world is so far from the origin that a node's centre could not be told from
    /// its parent's.
    depth_max: u32;
    /// How far rounding may put a node's centre off its place, all the levels above it together. Every search looks
    /// that much further.
    rounding: f32;
    nodes: Slice(*mut Node(V));
    /// How many were ever in use, the free ones among them.
    node_count: u32 = 1;
    /// How many are in use, the root always.
    node_live: u32 = 1;
    node_free: u32 = NONE;
    boxes: Slice(*mut Box(V));
    /// The node of each item, `NONE` for one the tree does not hold.
    item_node: Slice(*mut u32);
    next: Slice(*mut u32);
    previous: Slice(*mut u32);
    object: live.Object = .{};
};

/// `bounds` is the world. Its cells are square, so the root's is as wide as its widest axis.
pub const LooseTree.create := fn(
    memory: *mut arena.Arena,
    bounds: Box($V),
    options: struct {
        capacity: u32;
        depth_max: u32 = DEPTH_MAX;
        name: String = "spatial loose tree";
    },
    site: meta.Location = meta.caller(),
) -> Result(LooseTree(V), union { capacity_invalid; bounds_empty; bounds_endless; depth_invalid; out_of_memory; }) {
    if options.capacity == 0 or options.capacity > CAPACITY_MAX {
        return .error(.capacity_invalid);
    }
    if options.depth_max > DEPTH_MAX {
        return .error(.depth_invalid);
    }
    if bounds.is_empty() {
        return .error(.bounds_empty);
    }
    let center := bounds.center();
    let half := bounds.size() * 0.5;
    if not math.is_finite(half) {
        return .error(.bounds_endless);
    }
    let mut half_size: f32 = 0.0;
    let mut furthest: f32 = 0.0;
    for axis in 0 .. math.lanes_count(V) {
        half_size = math.max(half_size, half[axis]);
        furthest = math.max(furthest, math.abs(center[axis]));
    }
    // `ROUNDING` holds for a few sums, and a path down has one for each level.
    let rounding := (furthest + half_size * 2.0) * (2.0 * search.ROUNDING);
    let mut depth_max: u32 = 0;
    let mut below := half_size * 0.5;
    while depth_max < options.depth_max and below > rounding limit iterations DEPTH_MAX {
        depth_max += 1;
        below *= 0.5;
    }
    let node_capacity := math.max(options.capacity * NODES_PER_ITEM, NODES_MIN);
    let mut tree: LooseTree(V) = .{
        depth_max,
        rounding,
        nodes = memory.push_uninitialized(Node(V), node_capacity, site)!,
        boxes = memory.push_uninitialized(Box(V), options.capacity, site)!,
        item_node = memory.push_uninitialized(u32, options.capacity, site)!,
        next = memory.push_uninitialized(u32, options.capacity, site)!,
        previous = memory.push_uninitialized(u32, options.capacity, site)!,
    };
    tree.nodes[ROOT] = .{ center, half_size };
    for node in tree.item_node {
        *node = NONE;
    }
    tree.clear();
    tree.object = context.live.open(&LOOSE_TREE, options.name, site);
    context.live.capacity_set(tree.object, search.ITEMS, options.capacity);
    context.live.capacity_set(tree.object, search.NODES, node_capacity);
    return .value(tree);
};

#resource.Release
pub const LooseTree.close := fn(tree: *mut LooseTree($V), site: meta.Location = meta.caller()) {
    context.live.close(tree.object, site);
};

/// Holds nothing afterwards, over the same world. It frees the items by the lists of the nodes in use, so a tree made for
/// many that holds few pays for the few.
pub const LooseTree.clear := fn(tree: *mut LooseTree($V)) {
    for index in 0 .. tree.node_count {
        let mut id := tree.nodes[index].first_item;
        while id != NONE limit none {
            tree.item_node[id] = NONE;
            id = tree.next[id];
        }
    }
    let root := &mut tree.nodes[ROOT];
    *root = .{ center = root.center, half_size = root.half_size };
    tree.count = 0;
    tree.node_count = 1;
    tree.node_live = 1;
    tree.node_free = NONE;
    tree.counts_report();
};

/// Holds `boxes` and nothing else, item 0 the first of them.
pub const LooseTree.build := fn(tree: *mut LooseTree($V), boxes: Slice(*Box(V))) -> Result(void, BoxError) {
    if boxes.count > tree.boxes.count {
        return .error(.count_differs);
    }
    search.boxes_check(boxes)!;
    tree.clear();
    for id in 0 .. boxes.count {
        tree.add(convert.exact(u32, id), boxes[id])!;
    }
};

pub const LooseTree.contains := fn(tree: *LooseTree($V), id: u32) -> b8 {
    return id < tree.item_node.count and tree.item_node[id] != NONE;
};

/// The box of an item the tree holds.
pub const LooseTree.box := fn(tree: *LooseTree($V), id: u32) -> Box(V)
requires tree.contains(id)
{
    return tree.boxes[id];
};

pub const LooseTree.add := fn(tree: *mut LooseTree($V), id: u32, box: Box(V)) -> Result(void, BoxError)
requires id < tree.boxes.count and not tree.contains(id)
{
    if box.is_empty() {
        return .error(.box_empty(id));
    }
    let center := box.center();
    let half_size := half_size_of(box);
    let mut node := ROOT;
    if tree.nodes[ROOT].holds(center) {
        while tree.nodes[node].depth < tree.depth_max and tree.nodes[node].fits_below(half_size) limit none {
            let place := tree.nodes[node].child_place(center);
            let below := tree.nodes[node].children[place];
            if below != NONE {
                node = below;
                continue;
            }
            let .some(made) := tree.node_take(node, place) else {
                break;
            };
            node = made;
        }
    }
    let head := tree.nodes[node].first_item;
    tree.boxes[id] = box;
    tree.item_node[id] = node;
    tree.previous[id] = NONE;
    tree.next[id] = head;
    tree.nodes[node].first_item = id;
    if head != NONE {
        tree.previous[head] = id;
    }
    while node != NONE limit iterations DEPTH_MAX + 1 {
        tree.nodes[node].item_count += 1;
        node = tree.nodes[node].parent;
    }
    tree.count += 1;
    tree.counts_report();
};

pub const LooseTree.remove := fn(tree: *mut LooseTree($V), id: u32)
requires tree.contains(id)
{
    let mut node := tree.item_node[id];
    let next := tree.next[id];
    let previous := tree.previous[id];
    if previous == NONE {
        tree.nodes[node].first_item = next;
    } else {
        tree.next[previous] = next;
    }
    if next != NONE {
        tree.previous[next] = previous;
    }
    tree.item_node[id] = NONE;
    tree.count -= 1;
    // Up to the root, and each node that is now empty goes back to the free ones.
    while node != NONE limit iterations DEPTH_MAX + 1 {
        let parent := tree.nodes[node].parent;
        tree.nodes[node].item_count -= 1;
        if node != ROOT and tree.nodes[node].item_count == 0 {
            tree.node_give_back(node);
        }
        node = parent;
    }
    tree.counts_report();
};

/// Its new box. Next to nothing while the centre stays in the cell of its node.
pub const LooseTree.move := fn(tree: *mut LooseTree($V), id: u32, box: Box(V)) -> Result(void, BoxError)
requires tree.contains(id)
{
    if box.is_empty() {
        return .error(.box_empty(id));
    }
    let node := tree.item_node[id];
    // One at the root may have grown small enough to go down, so it is always put in anew.
    if node != ROOT and tree.nodes[node].holds(box.center()) and half_size_of(box) <= tree.nodes[node].half_size {
        tree.boxes[id] = box;
        return;
    }
    tree.remove(id);
    tree.add(id, box)!;
};

/// The items that overlap `region`.
pub const LooseTree.query := fn(tree: *LooseTree($V), region: $R, found: Slice(*mut u32)) -> u64 {
    let mut matches: search.Matches = .{ ids = found };
    let mut work: search.Work = .{};
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    stack.push(.{ node = ROOT });
    while let .some(visit) := stack.pop() limit none {
        let node := &tree.nodes[visit.node];
        // The root holds what lies outside its box, so it is looked at whatever the region.
        if visit.node != ROOT and not region.overlaps(node.reach(tree.rounding)) {
            continue;
        }
        let mut id := node.first_item;
        while id != NONE limit none {
            work.tests += 1;
            if region.overlaps(tree.boxes[id]) {
                matches.add(id);
            }
            id = tree.next[id];
        }
        for child in node.children {
            if *child != NONE {
                stack.push(.{ node = *child });
            }
        }
    }
    work.report(tree.object);
    return matches.total;
};

/// The first item the ray enters, no further than `within`.
pub const LooseTree.raycast := fn(tree: *LooseTree($V), ray: Ray(V), within: f32 = f32.infinity) -> ?Hit {
    let mut first: search.First = .{ within };
    let mut work: search.Work = .{};
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    stack.push(.{ node = ROOT });
    while let .some(visit) := stack.pop() limit none {
        if visit.key > first.within {
            continue;
        }
        let node := &tree.nodes[visit.node];
        let mut id := node.first_item;
        while id != NONE limit none {
            work.tests += 1;
            if let .some(distance) := ray.entry(tree.boxes[id], first.within) {
                first.offer(.{ id, distance });
            }
            id = tree.next[id];
        }
        let mut children: search.Stack(8) = .{};
        for child in node.children {
            if *child == NONE {
                continue;
            }
            if let .some(key) := ray.entry(tree.nodes[*child].reach(tree.rounding), first.within) {
                children.push(.{ node = *child, key });
            }
        }
        stack.push_nearest_last(children.view());
    }
    work.report(tree.object);
    return first.hit;
};

/// The items nearest to `point`, 0 away where they hold it, as many as `hits` has room for. Returns the filled part.
pub const LooseTree.nearest := fn(tree: *LooseTree($V), point: V, hits: Slice(*mut Hit)) -> Slice(*mut Hit) {
    let mut nearest: search.Nearest = .{ hits };
    if hits.count == 0 {
        return nearest.finish();
    }
    let mut work: search.Work = .{};
    let mut stack: search.Stack(STACK_CAPACITY) = .{};
    stack.push(.{ node = ROOT });
    while let .some(visit) := stack.pop() limit none {
        if visit.key > nearest.bound() {
            continue;
        }
        let node := &tree.nodes[visit.node];
        let mut id := node.first_item;
        while id != NONE limit none {
            work.tests += 1;
            nearest.offer(.{ id, distance = tree.boxes[id].distance_squared(point) });
            id = tree.next[id];
        }
        let mut children: search.Stack(8) = .{};
        for child in node.children {
            if *child == NONE {
                continue;
            }
            let key := tree.nodes[*child].reach(tree.rounding).distance_squared(point);
            if key <= nearest.bound() {
                children.push(.{ node = *child, key });
            }
        }
        stack.push_nearest_last(children.view());
    }
    work.report(tree.object);
    return nearest.finish();
};

/// How well the world suits the items: many at the root are too large for it or outside it, and nodes at capacity keep
/// items higher than they belong.
pub const Statistics := struct {
    items: u32;
    capacity: u64;
    nodes: u32;
    node_capacity: u64;
    depth: u32 = 0;
    items_at_root: u32 = 0;
    /// Of any one node.
    items_most: u32 = 0;
};

/// Walks every item.
pub const LooseTree.statistics := fn(tree: *LooseTree($V)) -> Statistics {
    let mut result: Statistics = .{
        items = tree.count,
        capacity = tree.boxes.count,
        nodes = tree.node_live,
        node_capacity = tree.nodes.count,
    };
    for index in 0 .. tree.node_count {
        let node := &tree.nodes[index];
        let mut items: u32 = 0;
        let mut id := node.first_item;
        while id != NONE limit none {
            items += 1;
            id = tree.next[id];
        }
        if items > 0 {
            result.depth = math.max(result.depth, node.depth);
            result.items_most = math.max(result.items_most, items);
        }
        if index == ROOT {
            result.items_at_root = items;
        }
    }
    return result;
};

const LooseTree.counts_report := fn(tree: *LooseTree($V)) {
    search.count_report(tree.object, search.ITEMS, tree.count);
    search.count_report(tree.object, search.NODES, tree.node_live);
};

/// A new node below `parent`, or `.none` when all are in use.
const LooseTree.node_take := fn(tree: *mut LooseTree($V), parent: u32, place: u64) -> ?u32 {
    let mut index := tree.node_free;
    if index != NONE {
        tree.node_free = tree.nodes[index].parent;
    } else if tree.node_count < tree.nodes.count {
        index = tree.node_count;
        tree.node_count += 1;
    } else {
        return .none;
    }
    let above := &tree.nodes[parent];
    let half_size := above.half_size * 0.5;
    let mut center := above.center;
    for axis in 0 .. math.lanes_count(V) {
        center[axis] += if ((place >> axis) & 1) == 1 { half_size } else { -half_size };
    }
    tree.nodes[index] = .{ center, half_size, depth = above.depth + 1, parent };
    tree.nodes[parent].children[place] = index;
    tree.node_live += 1;
    return .some(index);
};

/// Takes an empty node out from under its parent.
const LooseTree.node_give_back := fn(tree: *mut LooseTree($V), index: u32) {
    let node := &mut tree.nodes[index];
    assert node.first_item == NONE;
    // By its index: far from the origin a small node's centre can round onto its parent's.
    for child in tree.nodes[node.parent].children {
        if *child == index {
            *child = NONE;
        }
    }
    node.parent = tree.node_free;
    tree.node_free = index;
    tree.node_live -= 1;
};

/// Whether `point` is in its cell.
const Node.holds := fn(node: *Node($V), point: V) -> b8 {
    return Box.from_center(node.center, meta.zero(V) + node.half_size).contains(point);
};

/// Around everything that may be in it or below.
const Node.reach := fn(node: *Node($V), rounding: f32) -> Box(V) {
    return Box.from_center(node.center, meta.zero(V) + (node.half_size * 2.0 + rounding));
};

/// Whether an item of that half size fits the nodes below.
const Node.fits_below := fn(node: *Node($V), half_size: f32) -> b8 {
    return half_size <= node.half_size * 0.5;
};

const Node.child_place := fn(node: *Node($V), point: V) -> u64 {
    let mut place: u64 = 0;
    for axis in 0 .. math.lanes_count(V) {
        if point[axis] >= node.center[axis] {
            place |= u64.(1) << axis;
        }
    }
    return place;
};

const half_size_of := fn(box: Box($V)) -> f32 {
    let size := box.size();
    let mut widest: f32 = 0.0;
    for axis in 0 .. math.lanes_count(V) {
        widest = math.max(widest, size[axis]);
    }
    return widest * 0.5;
};
