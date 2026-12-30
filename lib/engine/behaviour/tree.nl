//! Behaviour trees. A tree is text, one node a line and each child four spaces deeper, read while compiling, so a leaf
//! that does not exist or a node that can never run is an error at its place in the text. The leaves are functions of
//! the game, and what they know stands in the agent.
//!
//! ```nya
//! const LEAVES: behaviour.Leaf(Guard)[_] = .{
//!     .{ name = "sees_player", run = sees_player },
//!     .{ name = "chase", run = chase, halt = .some(chase_stop) },
//!     .{ name = "patrol", run = patrol },
//! };
//! const GUARD := behaviour.Tree.of(LEAVES[..], "
//!     selector
//!         sequence
//!             sees_player
//!             timeout 5
//!                 chase
//!         patrol
//! ");
//! ```
//!
//! | node         | runs its children                                                                                    |
//! | :----------- | :--------------------------------------------------------------------------------------------------- |
//! | `sequence`   | in order until one fails, and goes on at the one left running                                        |
//! | `selector`   | in order until one does not fail, from the first in every tick, so a better one takes over            |
//! | `parallel n` | all at once, done once `n` succeeded or no longer can; without `n` all must                          |
//! | `invert`     | its one, success and failure exchanged                                                               |
//! | `succeed`    | its one, a failure turned into a success                                                             |
//! | `repeat n`   | its one until it succeeded `n` times, once a tick at most; without `n` for ever                      |
//! | `cooldown s` | its one, and fails for `s` seconds after it succeeded                                                |
//! | `timeout s`  | its one, stopped and failed after `s` seconds                                                        |
//! | `wait s`     | none, and succeeds after `s` seconds                                                                 |
//!
//! `Crowd` runs one tree for many agents in one pass over arrays.
scope tree;

const .{ arena, convert, error, hash, io, list, live, log, math, meta, text } := scope "std";
const .{ Restored, Restoring } := scope "engine/behaviour/restored";

/// A mind keeps a bit a node.
pub const NODES_MAX: u64 = 64;
pub const DEPTH_MAX: u32 = 12;
const INDENT: u64 = 4;

pub const Status := enum u8 {
    failure;
    success;
    running;
};

pub const Step := struct {
    /// Since this agent last ran, which is several ticks when the crowd's budget made it wait.
    seconds: f32;
    /// Whether the leaf was not running before, so it begins now.
    is_started: b8;
};

pub const Leaf := struct(A: type) {
    name: String;
    run: fn(agent: *mut A, step: Step) -> Status;
    /// Told when the tree leaves it while it runs, to let go of what it started.
    halt: ?fn(agent: *mut A) = .none;
};

pub const Kind := union {
    sequence;
    selector;
    /// How many must succeed.
    parallel: u32;
    invert;
    succeed;
    /// 0 for ever.
    repeat: u32;
    cooldown: f32;
    timeout: f32;
    wait: f32;
    /// Its place among the tree's leaves.
    leaf: u32;
};

/// The nodes stand parent before children, so the first child follows its parent and `end` is where the next one
/// starts.
pub const Node := struct {
    kind: Kind;
    end: u32;
    depth: u32;
    /// Its place in a mind's counts and marks, for the kinds that keep one.
    slot: u32 = 0;
    /// Its line's first byte in the text.
    offset: u64;
};

pub const Tree := struct(A: type) {
    nodes: Slice(*Node);
    leaves: Slice(*Leaf(A));
    counts_count: u32;
    marks_count: u32;
    /// Of what the nodes are and how they nest, seconds and counts left out, so minds outlive an edit of a number.
    shape: u64;
};

pub const TreeProblem := union {
    empty;
    /// With the nearest leaf or node kind, when one is near.
    unknown: ?String;
    /// A child stands exactly one step of four spaces deeper than its parent.
    indentation;
    second_root;
    needs_children;
    needs_one_child;
    takes_no_children;
    needs_number;
    takes_no_number;
    bad_number;
    /// More successes than it has children.
    too_many_successes: u32;
    /// No tick ever reaches it, because what stands before it never fails, in a selector, or never succeeds, in a
    /// sequence.
    never_runs;
    too_deep;
    too_many_nodes;
    out_of_memory;
};

pub const TreeProblem.format := fn(
    problem: *TreeProblem,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .empty: { out.write("a tree has at least one node")!; };
        case .unknown(nearest): {
            out.write("no leaf and no kind of node has this name")!;
            if let .some(name) := nearest {
                out.write(f", did you mean `{name}`")!;
            }
        };
        case .indentation: { out.write(f"a child stands {INDENT} spaces deeper than its parent")!; };
        case .second_root: out.write("a tree has one root, so put both under a sequence, a selector or a parallel")!;
        case .needs_children: { out.write("this node needs children")!; };
        case .needs_one_child: { out.write("this node takes exactly one child")!; };
        case .takes_no_children: { out.write("this node takes no children")!; };
        case .needs_number: { out.write("this node needs its number of seconds")!; };
        case .takes_no_number: { out.write("nothing goes after this node's name")!; };
        case .bad_number: { out.write("this is no number the node takes")!; };
        case .too_many_successes(children): { out.write(f"it has only {children} children that could succeed")!; };
        case .never_runs: {
            out.write("this node never runs, since the one before it always ends the parent or runs for ever")!;
        };
        case .too_deep: { out.write(f"a tree is at most {DEPTH_MAX} deep")!; };
        case .too_many_nodes: { out.write(f"a tree has at most {NODES_MAX} nodes")!; };
        case .out_of_memory: { out.write("there is no memory for the tree")!; };
    }
};

pub const TreeFault := struct {
    /// The word at fault, a view into the text.
    at: String;
    problem: TreeProblem;
};

pub const TreeFault.format := fn(fault: *TreeFault, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"`{fault.at}`: {fault.problem}")!;
};

/// The tree `source` says, checked while compiling.
pub const Tree.of := fn($leaves: Slice(*Leaf($A)), $source: String) -> Tree(A) {
    switch Tree.parse(meta.arena(), leaves, source) {
        case .value(parsed): { return parsed; };
        case .error(fault): { meta.fail_at_value(fault.at, f"{fault.problem}"); };
    }
};

const Line := struct {
    word: String;
    number: String;
    spaces: u64;
    offset: u64;
};

/// The tree `source` says, read while running, for one a player or a modder wrote.
pub const Tree.parse := fn(
    memory: *mut arena.Arena,
    leaves: Slice(*Leaf($A)),
    source: String,
) -> Result(Tree(A), TreeFault) {
    let .value(nodes) := memory.push_uninitialized(Node, NODES_MAX) else {
        return .error(.{ at = source, problem = .out_of_memory });
    };
    let mut count: u64 = 0;
    let mut root_spaces: u64 = 0;
    let mut counts_count: u32 = 0;
    let mut marks_count: u32 = 0;
    // The open nodes from the root down, whose ends are not known yet.
    let mut open: u32[DEPTH_MAX] = meta.zero(u32[DEPTH_MAX]);
    let mut depth: u64 = 0;

    let mut words: String[NODES_MAX] = meta.default(String[NODES_MAX]);
    let mut offset: u64 = 0;
    for row in text.lines(source) {
        let line_offset := offset;
        offset += row.count + 1;
        let .some(line) := line_read(row, line_offset)! else {
            continue;
        };
        if count == NODES_MAX {
            return .error(.{ at = line.word, problem = .too_many_nodes });
        }
        if count == 0 {
            root_spaces = line.spaces;
        }
        let deeper := math.subtract_saturate(line.spaces, root_spaces);
        let level := deeper / INDENT;
        if line.spaces < root_spaces or deeper % INDENT != 0 or level > depth {
            return .error(.{ at = line.word, problem = .indentation });
        }
        if count > 0 and level == 0 {
            return .error(.{ at = line.word, problem = .second_root });
        }
        if level == DEPTH_MAX {
            return .error(.{ at = line.word, problem = .too_deep });
        }
        while depth > level limit iterations DEPTH_MAX {
            depth -= 1;
            nodes[open[depth]].end = convert.exact(u32, count);
        }

        let kind := kind_read(leaves, line)!;
        let mut node: Node = .{ kind, end = 0, depth = convert.exact(u32, level), offset = line.offset };
        switch kind {
            case .sequence, .repeat(_): {
                node.slot = counts_count;
                counts_count += 1;
            };
            case .cooldown(_), .timeout(_), .wait(_): {
                node.slot = marks_count;
                marks_count += 1;
            };
            case .selector, .parallel(_), .invert, .succeed, .leaf(_): {};
        }
        nodes[count] = node;
        words[count] = line.word;
        open[level] = convert.exact(u32, count);
        depth = level + 1;
        count += 1;
    }
    if count == 0 {
        return .error(.{ at = source, problem = .empty });
    }
    for level in 0 .. depth {
        nodes[open[level]].end = convert.exact(u32, count);
    }

    let read := nodes[0 .. count];
    children_check(read, words[0 .. count])!;
    return .value(.{ nodes = read, leaves, counts_count, marks_count, shape = shape_of(read, leaves) });
};

/// `.none` for a line that is empty or only a comment.
const line_read := fn(row: String, offset: u64) -> Result(?Line, TreeFault) {
    let code := if let .some(parts) := text.cut(row, "//") { parts.0 } else { row };
    let content := text.trim(code);
    if content.count == 0 {
        return .value(.none);
    }
    let spaces := text.find(code, content).or(0);
    for byte in code.bytes()[0 .. spaces] {
        if *byte != ' ' {
            return .error(.{ at = content, problem = .indentation });
        }
    }
    let mut words := text.fields(content);
    let word := words.next().or(content);
    let number := words.next().or("");
    if let .some(more) := words.next() {
        return .error(.{ at = more, problem = .takes_no_number });
    }
    return .value(.some(.{ word, number, spaces, offset = offset + spaces }));
};

const KINDS: String[_] = .{
    "sequence",
    "selector",
    "parallel",
    "invert",
    "succeed",
    "repeat",
    "cooldown",
    "timeout",
    "wait",
};

const kind_read := fn(leaves: Slice(*Leaf($A)), line: Line) -> Result(Kind, TreeFault) {
    let kind: Kind = switch line.word {
        case "sequence": { .sequence };
        case "selector": { .selector };
        case "invert": { .invert };
        case "succeed": { .succeed };
        case "parallel": {
            return .value(.parallel(count_read(line)!));
        };
        case "repeat": {
            return .value(.repeat(count_read(line)!));
        };
        case "cooldown": {
            return .value(.cooldown(seconds_read(line)!));
        };
        case "timeout": {
            return .value(.timeout(seconds_read(line)!));
        };
        case "wait": {
            return .value(.wait(seconds_read(line)!));
        };
        case _: { .leaf(leaf_find(leaves, line.word)!) };
    };
    if line.number.count > 0 {
        return .error(.{ at = line.number, problem = .takes_no_number });
    }
    return .value(kind);
};

/// 0 when none is written.
const count_read := fn(line: Line) -> Result(u32, TreeFault) {
    if line.number.count == 0 {
        return .value(0);
    }
    let count := u32.parse(line.number).or(0);
    if count == 0 {
        return .error(.{ at = line.number, problem = .bad_number });
    }
    return .value(count);
};

const seconds_read := fn(line: Line) -> Result(f32, TreeFault) {
    if line.number.count == 0 {
        return .error(.{ at = line.word, problem = .needs_number });
    }
    let seconds := f32.parse(line.number).or(-1.0);
    if not math.is_finite(seconds) or seconds < 0 {
        return .error(.{ at = line.number, problem = .bad_number });
    }
    return .value(seconds);
};

const leaf_find := fn(leaves: Slice(*Leaf($A)), word: String) -> Result(u32, TreeFault) {
    for position in 0 .. leaves.count {
        if leaves[position].name == word {
            return .value(convert.exact(u32, position));
        }
    }
    let mut nearest: ?String = .none;
    let mut distance_least: u64 = 3;
    for name in KINDS {
        if let .some(distance) := text.edit_distance(word, name, distance_least - 1) {
            nearest = .some(name);
            distance_least = distance;
        }
        if distance_least == 1 {
            break;
        }
    }
    for leaf in leaves {
        if distance_least == 1 {
            break;
        }
        if let .some(distance) := text.edit_distance(word, leaf.name, distance_least - 1) {
            nearest = .some(leaf.name);
            distance_least = distance;
        }
    }
    return .error(.{ at = word, problem = .unknown(nearest) });
};

/// The ways a node can end.
const Ends := struct {
    succeeds: b8;
    fails: b8;
};

/// Checks how many children each node has, sets how many a `parallel` needs, and finds the children no tick reaches.
/// From the last node back, so every child's ends are known before its parent asks.
const children_check := fn(nodes: Slice(*mut Node), words: Slice(*String)) -> Result(void, TreeFault) {
    let mut ends: Ends[NODES_MAX] = meta.zero(Ends[NODES_MAX]);
    for back in 0 .. nodes.count {
        let position := nodes.count - 1 - back;
        let node := &mut nodes[position];
        let at := words[position];
        let mut children: u32 = 0;
        let mut succeeding: u32 = 0;
        let mut failing: u32 = 0;
        let mut reached := true;
        let mut child := position + 1;
        while child < node.end limit iterations NODES_MAX {
            if not reached {
                return .error(.{ at = words[child], problem = .never_runs });
            }
            children += 1;
            succeeding += if ends[child].succeeds { 1 } else { 0 };
            failing += if ends[child].fails { 1 } else { 0 };
            switch node.kind {
                case .sequence: { reached = ends[child].succeeds; };
                case .selector: { reached = ends[child].fails; };
                case _: {};
            }
            child = nodes[child].end;
        }

        let takes_one := node.kind is .invert or node.kind is .succeed or node.kind is .repeat(_)
            or node.kind is .cooldown(_) or node.kind is .timeout(_);
        let takes_any := node.kind is .sequence or node.kind is .selector or node.kind is .parallel(_);
        if takes_one and children != 1 {
            return .error(.{ at, problem = .needs_one_child });
        }
        if takes_any and children == 0 {
            return .error(.{ at, problem = .needs_children });
        }
        if not takes_one and not takes_any and children > 0 {
            return .error(.{ at, problem = .takes_no_children });
        }

        ends[position] = switch node.kind {
            case .sequence: { .{ succeeds = succeeding == children, fails = failing > 0 } };
            case .selector: { .{ succeeds = succeeding > 0, fails = failing == children } };
            case .parallel(written): {
                let needed := if written == 0 { children } else { written };
                if needed > children {
                    return .error(.{ at, problem = .too_many_successes(children) });
                }
                node.kind = .parallel(needed);
                .{ succeeds = succeeding >= needed, fails = failing > children - needed }
            };
            case .invert: { .{ succeeds = failing > 0, fails = succeeding > 0 } };
            case .succeed: { .{ succeeds = succeeding > 0 or failing > 0, fails = false } };
            case .repeat(times): { .{ succeeds = times > 0 and succeeding > 0, fails = failing > 0 } };
            case .cooldown(_), .timeout(_): { .{ succeeds = succeeding > 0, fails = true } };
            case .wait(_): { .{ succeeds = true, fails = false } };
            case .leaf(_): { .{ succeeds = true, fails = true } };
        };
    }
};

const shape_of := fn(nodes: Slice(*Node), leaves: Slice(*Leaf($A))) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    for node in nodes {
        hasher.write_word(convert.exact(u64, meta.enum_value(meta.variant(node.kind))));
        hasher.write_word(node.end);
        if let .leaf(position) := node.kind {
            hasher.write(leaves[position].name.bytes());
        }
    }
    return hasher.finish();
};

/// The node as its text says it.
pub const Tree.name := fn(tree: *Tree($A), position: u32) -> String {
    return switch tree.nodes[position].kind {
        case .leaf(leaf): { tree.leaves[leaf].name };
        case .sequence: { "sequence" };
        case .selector: { "selector" };
        case .parallel(_): { "parallel" };
        case .invert: { "invert" };
        case .succeed: { "succeed" };
        case .repeat(_): { "repeat" };
        case .cooldown(_): { "cooldown" };
        case .timeout(_): { "timeout" };
        case .wait(_): { "wait" };
    };
};

// CROWDS

const TICKED: u64 = 0;
const VISITS: u64 = 1;
const WAITING: u64 = 2;
const ACTIVE: u64 = 3;
const RESTARTED: u64 = 4;
const CROWD: live.Kind = .{
    name = "behaviour crowd",
    numbers = .{
        .{ name = "agents ticked" },
        .{ name = "nodes visited" },
        .{ name = "agents waiting" },
        .{ name = "agents", bound = .refuses },
        .{ name = "agents restarted" },
    },
};

/// One agent's place in its tree, a bit a node, and what its last tick did, which is the reason of its decision.
pub const Mind := struct {
    running: u64 = 0;
    /// How each node that ended did so the last time it ran. A set bit is a success.
    succeeded: u64 = 0;
    /// The nodes its last tick asked.
    visited: u64 = 0;
    /// On the crowd's clock.
    ticked: f64 = 0.0;
    is_active: b8 = false;
};

/// The minds of all agents of one kind. An agent's index is its place in the array each tick is given, a world's slot.
pub const Crowd := struct(A: type) {
    tree: *Tree(A);
    minds: Slice(*mut Mind);
    /// `counts_stride` and `marks_stride` an agent, which are the tree's `counts_count` and `marks_count` as of `shape`.
    /// A reload that brings another shape lays them out anew, in these slices where they are large enough.
    counts: Slice(*mut u32);
    marks: Slice(*mut f64);
    counts_stride: u32;
    marks_stride: u32;
    /// The seconds of every tick, summed.
    clock: f64 = 0.0;
    /// The agent the next tick begins with.
    cursor: u32 = 0;
    active_count: u32 = 0;
    shape: u64;
    /// The tree's leaves as they were when its shape was taken, copies in `memory`, since a hot reload takes the old
    /// tree away. "" for a node that is no leaf.
    names: Slice(*String);
    memory: *mut arena.Arena;
    object: live.Object = .{};
};

pub const CrowdOptions := struct {
    agents_max: u32;
    name: String = "";
} requires agents_max > 0;

pub const Crowd.create := fn(
    memory: *mut arena.Arena,
    tree: *Tree($A),
    options: CrowdOptions,
    site: meta.Location = meta.caller(),
) -> Result(Crowd(A), arena.OutOfMemory) {
    let crowd: Crowd(A) = .{
        tree,
        minds = memory.push_slice(Mind, options.agents_max)!,
        counts = memory.push_slice(u32, u64.(options.agents_max) * u64.(tree.counts_count))!,
        marks = memory.push_slice(f64, u64.(options.agents_max) * u64.(tree.marks_count))!,
        counts_stride = tree.counts_count,
        marks_stride = tree.marks_count,
        shape = tree.shape,
        names = names_of(memory, tree)!,
        memory,
        object = context.live.open(&CROWD, options.name, site),
    };
    context.live.capacity_set(crowd.object, ACTIVE, options.agents_max);
    return .value(crowd);
};

#resource.Release
pub const Crowd.destroy := fn(crowd: *mut Crowd($A)) {
    context.live.close(crowd.object);
    crowd.object = .{};
};

/// Begins the agent at `index` at the root, in the next tick. One that runs already is stopped first.
pub const Crowd.start := fn(crowd: *mut Crowd($A), index: u32, agent: *mut A) {
    crowd.stop(index, agent);
    crowd.begin(index);
};

const Crowd.begin := fn(crowd: *mut Crowd($A), index: u32) {
    let mind := &mut crowd.minds[index];
    if not mind.is_active {
        crowd.active_count += 1;
        context.live.set(crowd.object, ACTIVE, crowd.active_count);
    }
    *mind = .{ ticked = crowd.clock, is_active = true };
    // A cooldown reads its mark before it ever sets it. The counts are cleared so that nothing of the agent before is
    // in a digest. Only the slots the tree uses are, which are all that are read.
    for mark in crowd.marks_of(index) {
        *mark = 0.0;
    }
    for count in crowd.counts_of(index) {
        *count = 0;
    }
};

/// Takes the agent out, and tells the leaves it left running. After a hot reload that changed the tree's shape nobody is
/// told, since what ran are nodes of the old tree.
pub const Crowd.stop := fn(crowd: *mut Crowd($A), index: u32, agent: *mut A) {
    let mind := &mut crowd.minds[index];
    if not mind.is_active {
        return;
    }
    if crowd.shape == crowd.tree.shape {
        crowd.run_of(index, agent, 0.0).halt(0);
    }
    mind.is_active = false;
    crowd.active_count -= 1;
    context.live.set(crowd.object, ACTIVE, crowd.active_count);
};

/// By a node's position its name if it is a leaf, "" otherwise.
const names_of := fn(memory: *mut arena.Arena, tree: *Tree($A)) -> Result(Slice(*String), arena.OutOfMemory) {
    let names := memory.push_slice(String, tree.nodes.count)!;
    for position in 0 .. convert.exact(u32, tree.nodes.count) {
        if tree.nodes[position].kind is .leaf(_) {
            names[position] = arena.print(memory, f"{tree.name(position)}")!;
        }
    }
    return .value(names);
};

/// `names_of` unless `before` already holds them, which it does when an edit changed a number or a node and no leaf's
/// name, so a reload copies no name.
const names_reused := fn(
    memory: *mut arena.Arena,
    tree: *Tree($A),
    before: Slice(*String),
) -> Result(Slice(*String), arena.OutOfMemory) {
    if before.count != tree.nodes.count {
        return names_of(memory, tree);
    }
    for position in 0 .. convert.exact(u32, tree.nodes.count) {
        let name := if tree.nodes[position].kind is .leaf(_) { tree.name(position) } else { "" };
        if name != before[position] {
            return names_of(memory, tree);
        }
    }
    return .value(before);
};

/// The room of a crowd's counts and marks for the agents in `tree`: the ones it has when they are large enough, else new
/// ones in `memory`. Nothing is copied, since every agent starts over in a tree of another shape.
const Columns := struct {
    counts: Slice(*mut u32);
    marks: Slice(*mut f64);
};

const Crowd.columns_for := fn(crowd: *Crowd($A), tree: *Tree(A)) -> Result(Columns, arena.OutOfMemory) {
    let mut columns: Columns = .{ counts = crowd.counts, marks = crowd.marks };
    let counts_needed := crowd.minds.count * u64.(tree.counts_count);
    if counts_needed > columns.counts.count {
        columns.counts = crowd.memory.push_slice(u32, counts_needed)!;
    }
    let marks_needed := crowd.minds.count * u64.(tree.marks_count);
    if marks_needed > columns.marks.count {
        columns.marks = crowd.memory.push_slice(f64, marks_needed)!;
    }
    return .value(columns);
};

/// Lays the columns out for `tree`, whose agents all start over right after.
const Crowd.columns_set := fn(crowd: *mut Crowd($A), columns: Columns, tree: *Tree(A)) {
    crowd.counts = columns.counts;
    crowd.marks = columns.marks;
    crowd.counts_stride = tree.counts_count;
    crowd.marks_stride = tree.marks_count;
};

pub const Fit := enum u8 {
    /// Every agent keeps its place.
    same_shape;
    /// The nodes are others, so no agent's place means anything any more and all start over.
    other_shape;
    /// Its parts do not belong together, or its clock is none.
    broken_save;
};

/// What became of a crowd whose tree or minds were replaced.
pub const CrowdChange := struct {
    fit: Fit;
    agents_kept: u32 = 0;
    agents_restarted: u32 = 0;
    /// The active ones of a save that the crowd is too small for.
    agents_dropped: u32 = 0;
    /// The leaves by name, and by the leaf they were busy with the agents that start over. From a save of the same
    /// shape only those whose own state was damaged do.
    restored: Restored = .{};
};

/// Runs another tree from now on. Of the same shape, only its numbers new, every agent keeps its place; else all start
/// over, the running leaves told. The report lies in the crowd's memory.
pub const Crowd.tree_set := fn(
    crowd: *mut Crowd($A),
    tree: *Tree(A),
    agents: Slice(*mut A),
) -> Result(CrowdChange, arena.OutOfMemory)
requires agents.count <= crowd.minds.count
{
    if tree.shape == crowd.shape {
        crowd.tree = tree;
        let change: CrowdChange = .{ fit = .same_shape, agents_kept = crowd.active_count };
        log.info("a behaviour tree was replaced by one of its shape", .{ agents_kept = crowd.active_count });
        return .value(change);
    }
    // All that can fail comes first, so a refusal leaves the crowd with its old tree.
    let names := names_reused(crowd.memory, tree, crowd.names)!;
    let columns := crowd.columns_for(tree)!;
    let restored := crowd.change_report(crowd.names, names, crowd.minds)!;
    for index in 0 .. convert.exact(u32, agents.count) {
        if crowd.minds[index].is_active and crowd.shape == crowd.tree.shape {
            crowd.run_of(index, &mut agents[index], 0.0).halt(0);
        }
    }
    crowd.tree = tree;
    crowd.names = names;
    crowd.columns_set(columns, tree);
    return .value(.{ fit = .other_shape, agents_restarted = crowd.restart(), restored });
};

/// A hot reload changed the tree in its place. What the old one's leaves held they were never told to let go, since
/// only `tree_set` still has them.
const Crowd.reload := fn(crowd: *mut Crowd($A)) -> Result(CrowdChange, arena.OutOfMemory) {
    let before := crowd.names;
    // Even when there is no memory for the report the minds may not run on in a tree of another shape.
    crowd.names = .{};
    let active := crowd.active_count;
    let .value(columns) := crowd.columns_for(crowd.tree) else {
        // Without the room for its counts and marks no agent can run in this tree, so none does.
        log.error("there is no memory for a reloaded tree's counts and marks", .{ agents_taken_out = active });
        crowd.shape = crowd.tree.shape;
        crowd.empty(crowd.clock, crowd.cursor);
        return .error(.out_of_memory);
    };
    crowd.columns_set(columns, crowd.tree);
    defer _ = crowd.restart();
    let names := names_reused(crowd.memory, crowd.tree, before)!;
    crowd.names = names;
    let restored := crowd.change_report(before, names, crowd.minds)!;
    return .value(.{ fit = .other_shape, agents_restarted = active, restored });
};

/// The leaves that stayed, went and came, and which the agents in `minds` were busy with, by the names before.
const Crowd.change_report := fn(
    crowd: *Crowd($A),
    before: Slice(*String),
    after: Slice(*String),
    minds: Slice(*Mind),
) -> Result(Restored, arena.OutOfMemory) {
    let mut restoring := Restoring.create(crowd.memory);
    for position in 0 .. before.count {
        let name := before[position];
        if name.count > 0 and not has_name(before[0 .. position], name) {
            restoring.add(.{ kind = "leaf", name, became = if has_name(after, name) { .kept } else { .gone } })!;
        }
    }
    for position in 0 .. after.count {
        let name := after[position];
        if name.count > 0 and not has_name(after[0 .. position], name) and not has_name(before, name) {
            restoring.add(.{ kind = "leaf", name, became = .fresh })!;
        }
    }
    // One pass over the agents, the leaf each was busy with asked once, then a row for each leaf with its count.
    let mut idle: u32 = 0;
    let mut busy_counts: u32[NODES_MAX] = meta.zero(u32[NODES_MAX]);
    for mind in minds {
        if not mind.is_active {
            continue;
        }
        if let .some(position) := busy_with(before, mind) {
            busy_counts[position] += 1;
        } else {
            idle += 1;
        }
    }
    if idle > 0 {
        restoring.add(.{ kind = "agents busy with", name = "nothing", became = .restarted, count = idle })!;
    }
    for position in 0 .. convert.exact(u32, before.count) {
        let busy := busy_counts[position];
        if busy > 0 {
            restoring.add(.{ kind = "agents busy with", name = before[position], became = .restarted, count = busy })!;
        }
    }
    return .value(restoring.finish("behaviour tree"));
};

const has_name := fn(names: Slice(*String), wanted: String) -> b8 {
    for name in names {
        if *name == wanted {
            return true;
        }
    }
    return false;
};

/// The deepest leaf that was running.
const busy_with := fn(names: Slice(*String), mind: *Mind) -> ?u32 {
    for back in 0 .. names.count {
        let position := convert.exact(u32, names.count - 1 - back);
        if names[position].count > 0 and (mind.running & bit(position)) != 0 {
            return .some(position);
        }
    }
    return .none;
};

/// Starts every active agent over in the tree as it is now.
const Crowd.restart := fn(crowd: *mut Crowd($A)) -> u32 {
    crowd.shape = crowd.tree.shape;
    let mut restarted: u32 = 0;
    for index in 0 .. convert.exact(u32, crowd.minds.count) {
        if crowd.minds[index].is_active {
            crowd.begin(index);
            restarted += 1;
        }
    }
    context.live.add(crowd.object, RESTARTED, restarted);
    return restarted;
};

pub const CrowdTick := struct {
    seconds: f32;
    /// The nodes this tick may ask before the rest of the agents wait for the next. In nodes and not in time, so every
    /// machine stops at the same agent.
    visits_max: u32 = u32.maximum;
} requires seconds >= 0 and visits_max > 0;

pub const CrowdReport := struct {
    ticked: u32 = 0;
    visits: u32 = 0;
    /// The agents whose turn comes in the next tick.
    waiting: u32 = 0;
    /// What a hot reload that changed the tree's shape did, in the tick that found it.
    change: ?CrowdChange = .none;
};

/// Runs the active agents, from the one after the last tick's last. An agent that waited gets all its seconds at once,
/// and none is stopped in the middle, so a tick ends at most one agent past its budget.
pub const Crowd.tick := fn(crowd: *mut Crowd($A), agents: Slice(*mut A), options: CrowdTick) -> CrowdReport
requires agents.count <= crowd.minds.count
{
    @trace("behaviour.crowd.tick") {
        let mut report: CrowdReport = .{};
        if crowd.shape != crowd.tree.shape {
            let active := crowd.active_count;
            report.change = switch crowd.reload() {
                case .value(change): { .some(change) };
                case .error(_): {
                    log.error("there is no memory to say what a tree's reload changed", .{ agents_restarted = active });
                    .some(.{ fit = .other_shape, agents_restarted = active })
                };
            };
        }
        crowd.clock += options.seconds;
        let count := convert.exact(u32, agents.count);
        for _ in 0 .. count {
            if crowd.cursor >= count {
                crowd.cursor = 0;
            }
            if report.visits >= options.visits_max {
                break;
            }
            let index := crowd.cursor;
            crowd.cursor += 1;
            let mind := &mut crowd.minds[index];
            if not mind.is_active {
                continue;
            }
            let mut run := crowd.run_of(
                index,
                &mut agents[index],
                convert.round_nearest(f32, crowd.clock - mind.ticked),
            );
            mind.ticked = crowd.clock;
            mind.visited = 0;
            _ = run.tick(0);
            report.ticked += 1;
            report.visits += run.visits;
        }
        report.waiting = crowd.active_count - report.ticked;
        context.live.add(crowd.object, TICKED, report.ticked);
        context.live.add(crowd.object, VISITS, report.visits);
        context.live.set(crowd.object, WAITING, report.waiting);
        return report;
    }
};

const Crowd.marks_of := fn(crowd: *mut Crowd($A), index: u32) -> Slice(*mut f64) {
    let first := u64.(index) * u64.(crowd.marks_stride);
    return crowd.marks[first .. first + u64.(crowd.marks_stride)];
};

const Crowd.counts_of := fn(crowd: *mut Crowd($A), index: u32) -> Slice(*mut u32) {
    let first := u64.(index) * u64.(crowd.counts_stride);
    return crowd.counts[first .. first + u64.(crowd.counts_stride)];
};

const Crowd.run_of := fn(crowd: *mut Crowd($A), index: u32, agent: *mut A, seconds: f32) -> Run(A) {
    return .{
        tree = crowd.tree,
        mind = &mut crowd.minds[index],
        counts = crowd.counts_of(index),
        marks = crowd.marks_of(index),
        clock = crowd.clock,
        agent,
        seconds,
    };
};

/// One agent's tick.
const Run := struct(A: type) {
    tree: *Tree(A);
    mind: *mut Mind;
    counts: Slice(*mut u32);
    marks: Slice(*mut f64);
    clock: f64;
    agent: *mut A;
    seconds: f32;
    visits: u32 = 0;
};

const bit := fn(position: u32) -> u64 {
    return u64.(1) << position;
};

/// Takes a node and all below it out of running, so they begin afresh when next asked.
const Run.halt := fn(run: *mut Run($A), position: u32) {
    // The nodes below follow it, so no recursion: every running leaf in its range is told.
    for below in position .. run.tree.nodes[position].end {
        if (run.mind.running & bit(below)) == 0 {
            continue;
        }
        run.mind.running = run.mind.running & ~bit(below);
        if let .leaf(leaf) := run.tree.nodes[below].kind and let .some(stop) := run.tree.leaves[leaf].halt {
            stop(run.agent);
        }
    }
};

const Run.halt_children := fn(run: *mut Run($A), parent: u32, kept: ?u32) {
    let end := run.tree.nodes[parent].end;
    let mut child := parent + 1;
    while child < end limit iterations NODES_MAX {
        if kept != .some(child) {
            run.halt(child);
        }
        child = run.tree.nodes[child].end;
    }
};

const Run.tick := fn(run: *mut Run($A), position: u32) -> Status
limit depth DEPTH_MAX
{
    let was_running := (run.mind.running & bit(position)) != 0;
    run.visits += 1;
    run.mind.visited = run.mind.visited | bit(position);
    let status := run.node_tick(position, was_running);
    let others := ~bit(position);
    run.mind.running = (run.mind.running & others) | (if status == .running { bit(position) } else { 0 });
    run.mind.succeeded = (run.mind.succeeded & others) | (if status == .success { bit(position) } else { 0 });
    return status;
};

const Run.node_tick := fn(run: *mut Run($A), position: u32, was_running: b8) -> Status {
    let node := &run.tree.nodes[position];
    let first := position + 1;
    switch node.kind {
        case .sequence: {
            let mut child := if was_running { run.counts[node.slot] } else { first };
            while child < node.end limit iterations NODES_MAX {
                let status := run.tick(child);
                if status != .success {
                    run.counts[node.slot] = child;
                    return status;
                }
                child = run.tree.nodes[child].end;
            }
            return .success;
        };
        case .selector: {
            let mut child := first;
            while child < node.end limit iterations NODES_MAX {
                let status := run.tick(child);
                if status != .failure {
                    // A better child answered, so a worse one still running is given up.
                    run.halt_children(position, .some(child));
                    return status;
                }
                child = run.tree.nodes[child].end;
            }
            return .failure;
        };
        case .parallel(needed): {
            let mut children: u32 = 0;
            let mut successes: u32 = 0;
            let mut failures: u32 = 0;
            let mut child := first;
            while child < node.end limit iterations NODES_MAX {
                // One that ended earlier in this run keeps its answer until the parallel ends.
                let has_ended := was_running and (run.mind.running & bit(child)) == 0;
                let status := if not has_ended {
                    run.tick(child)
                } else if (run.mind.succeeded & bit(child)) != 0 {
                    Status.success
                } else {
                    Status.failure
                };
                children += 1;
                successes += if status == .success { 1 } else { 0 };
                failures += if status == .failure { 1 } else { 0 };
                child = run.tree.nodes[child].end;
            }
            if successes < needed and failures <= children - needed {
                return .running;
            }
            run.halt_children(position, .none);
            return if successes >= needed { .success } else { .failure };
        };
        case .invert: {
            return switch run.tick(first) {
                case .success: { .failure };
                case .failure: { .success };
                case .running: { .running };
            };
        };
        case .succeed: {
            return if run.tick(first) == .running { .running } else { .success };
        };
        case .repeat(times): {
            if not was_running {
                run.counts[node.slot] = 0;
            }
            let status := run.tick(first);
            if status != .success {
                return status;
            }
            if times == 0 {
                return .running;
            }
            // Once a tick at most, or a child that succeeds at once would spin here.
            run.counts[node.slot] += 1;
            return if run.counts[node.slot] >= times { .success } else { .running };
        };
        case .cooldown(seconds): {
            if not was_running and run.clock < run.marks[node.slot] {
                return .failure;
            }
            let status := run.tick(first);
            if status == .success {
                run.marks[node.slot] = run.clock + seconds;
            }
            return status;
        };
        case .timeout(seconds): {
            if not was_running {
                run.marks[node.slot] = run.clock + seconds;
            }
            let status := run.tick(first);
            if status == .running and run.clock >= run.marks[node.slot] {
                run.halt(first);
                return .failure;
            }
            return status;
        };
        case .wait(seconds): {
            if not was_running {
                run.marks[node.slot] = run.clock;
            }
            return if run.clock - run.marks[node.slot] >= seconds { .success } else { .running };
        };
        case .leaf(leaf): {
            return run.tree.leaves[leaf].run(run.agent, .{ seconds = run.seconds, is_started = not was_running });
        };
    }
};

// REASONS

/// The leaf an agent is busy with, the deepest one running.
pub const Crowd.leaf_running := fn(crowd: *Crowd($A), index: u32) -> ?String {
    let mind := &crowd.minds[index];
    for back in 0 .. crowd.tree.nodes.count {
        let position := convert.exact(u32, crowd.tree.nodes.count - 1 - back);
        if (mind.running & bit(position)) != 0 and crowd.tree.nodes[position].kind is .leaf(_) {
            return .some(crowd.tree.name(position));
        }
    }
    return .none;
};

pub const Outcome := enum u8 {
    /// The last tick decided without it.
    not_asked;
    failure;
    success;
    running;
};

pub const Crowd.outcome := fn(crowd: *Crowd($A), index: u32, position: u32) -> Outcome {
    let mind := &crowd.minds[index];
    if (mind.visited & bit(position)) == 0 {
        return .not_asked;
    }
    if (mind.running & bit(position)) != 0 {
        return .running;
    }
    return if (mind.succeeded & bit(position)) != 0 { .success } else { .failure };
};

/// One agent's tree with how each node ended in its last tick, a line a node: `{crowd.reasons(index)}`.
pub const Reasons := struct(A: type) {
    crowd: *Crowd(A);
    index: u32;
};

pub const Crowd.reasons := fn(crowd: *Crowd($A), index: u32) -> Reasons(A) {
    return .{ crowd, index };
};

pub const Reasons.format := fn(
    reasons: *Reasons($A),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let tree := reasons.crowd.tree;
    for position in 0 .. convert.exact(u32, tree.nodes.count) {
        out.write(
            switch reasons.crowd.outcome(reasons.index, position) {
                case .not_asked: { "        " };
                case .failure: { "failed  " };
                case .success: { "done    " };
                case .running: { "running " };
            },
        )!;
        for _ in 0 .. tree.nodes[position].depth {
            out.write("    ")!;
        }
        out.write(f"{tree.name(position)}\n")!;
    }
};

// GOING BACK AND SAVES

/// The active agents of one moment, column by column, so a crowd with few of them is small.
pub const CrowdCopy := struct {
    shape: u64 = 0;
    clock: f64 = 0.0;
    cursor: u32 = 0;
    /// Their places in the crowd, ascending.
    agents: list.DynamicArray(u32);
    minds: list.DynamicArray(Mind);
    /// `tree.counts_count` and `tree.marks_count` an agent.
    counts: list.DynamicArray(u32);
    marks: list.DynamicArray(f64);
    is_whole: b8 = false;
};

const CopyError := union {
    /// It was never taken, or taking it failed.
    nothing_kept;
};

pub const Crowd.Copy := CrowdCopy;

pub const Crowd.copy_create := fn(_: *Crowd($A), memory: *mut arena.Arena) -> Result(CrowdCopy, error.Error) {
    return .value(copy_empty(memory));
};

const copy_empty := fn(memory: *mut arena.Arena) -> CrowdCopy {
    return .{
        agents = list.DynamicArray(u32).create(memory),
        minds = list.DynamicArray(Mind).create(memory),
        counts = list.DynamicArray(u32).create(memory),
        marks = list.DynamicArray(f64).create(memory),
    };
};

pub const Crowd.copy_destroy := fn(copy: *mut CrowdCopy) {
    copy.is_whole = false;
};

pub const Crowd.copy_take := fn(crowd: *mut Crowd($A), copy: *mut CrowdCopy) -> Result(void, error.Error) {
    copy.is_whole = false;
    crowd.columns_read(copy)!;
    copy.is_whole = true;
};

const Crowd.columns_read := fn(crowd: *Crowd($A), copy: *mut CrowdCopy) -> Result(void, arena.OutOfMemory) {
    copy.agents.clear();
    copy.minds.clear();
    copy.counts.clear();
    copy.marks.clear();
    copy.shape = crowd.shape;
    copy.clock = crowd.clock;
    copy.cursor = crowd.cursor;
    // The sizes are known, so each column grows once, and a copy that is taken again keeps its room.
    let counts_stride := u64.(crowd.counts_stride);
    let marks_stride := u64.(crowd.marks_stride);
    let active_count := u64.(crowd.active_count);
    copy.agents.reserve(active_count)!;
    copy.minds.reserve(active_count)!;
    copy.counts.reserve(active_count * counts_stride)!;
    copy.marks.reserve(active_count * marks_stride)!;
    // The scan ends at the last active agent.
    let mut left := crowd.active_count;
    for index in 0 .. convert.exact(u32, crowd.minds.count) {
        if left == 0 {
            break;
        }
        if not crowd.minds[index].is_active {
            continue;
        }
        left -= 1;
        _ = copy.agents.push(index)!;
        _ = copy.minds.push(crowd.minds[index])!;
        let counts_first := u64.(index) * counts_stride;
        copy.counts.append(crowd.counts[counts_first .. counts_first + counts_stride])!;
        let marks_first := u64.(index) * marks_stride;
        copy.marks.append(crowd.marks[marks_first .. marks_first + marks_stride])!;
    }
};

pub const Crowd.copy_ready := fn(_: *mut Crowd($A), copy: *CrowdCopy) -> Result(void, error.Error) {
    if not copy.is_whole {
        return .error(error.create(CopyError.nothing_kept, "the copy holds no moment of the crowd"));
    }
};

/// No leaf is told: what it did to its agent goes back with the agent. After a reload that changed the tree's shape the
/// agents of that moment start over.
pub const Crowd.copy_restore := fn(crowd: *mut Crowd($A), copy: *CrowdCopy) {
    let saved := copy.view(crowd.names);
    crowd.empty(copy.clock, copy.cursor);
    // Counts and marks are laid out for the tree of `crowd.shape`: a tree reloaded since, before a tick, starts them over.
    let is_same := copy.shape == crowd.shape and crowd.shape == crowd.tree.shape and crowd.has_columns(&saved);
    for position in 0 .. saved.agents.count {
        crowd.begin(saved.agents[position]);
        if is_same {
            crowd.agent_put(&saved, position);
        }
    }
    if not is_same {
        context.live.add(crowd.object, RESTARTED, crowd.active_count);
        log.warn(
            "a crowd went back to before its tree changed, so its agents start over",
            .{ agents_restarted = crowd.active_count },
        );
    }
};

pub const Crowd.digest := fn(crowd: *Crowd($A)) -> u64 {
    let mut hasher := hash.Hasher.create(crowd.shape);
    hasher.write_word(convert.bits(crowd.clock));
    hasher.write_word(crowd.cursor);
    for index in 0 .. crowd.minds.count {
        // What it visited is for the reasons alone.
        let mind := &crowd.minds[index];
        if not mind.is_active {
            continue;
        }
        hasher.write_word(index);
        hasher.write_word(mind.running);
        hasher.write_word(mind.succeeded);
        hasher.write_word(convert.bits(mind.ticked));
        for slot in 0 .. u64.(crowd.counts_stride) {
            hasher.write_word(crowd.counts[index * u64.(crowd.counts_stride) + slot]);
        }
        for slot in 0 .. u64.(crowd.marks_stride) {
            hasher.write_word(convert.bits(crowd.marks[index * u64.(crowd.marks_stride) + slot]));
        }
    }
    return hasher.finish();
};

/// The active agents as a saved game holds them, the columns of `CrowdCopy`.
pub const CrowdSaved := struct {
    shape: u64;
    /// The leaves by their place in the tree, so a load into another tree says who was doing what.
    names: Slice(*String);
    clock: f64;
    cursor: u32;
    agents: Slice(*u32);
    minds: Slice(*Mind);
    counts: Slice(*u32);
    marks: Slice(*f64);
};

const CrowdCopy.view := fn(copy: *CrowdCopy, names: Slice(*String)) -> CrowdSaved {
    return .{
        shape = copy.shape,
        names,
        clock = copy.clock,
        cursor = copy.cursor,
        agents = copy.agents.items,
        minds = copy.minds.items,
        counts = copy.counts.items,
        marks = copy.marks.items,
    };
};

/// The leaves' names are the crowd's own, so write it before its next tick.
pub const Crowd.saved := fn(crowd: *Crowd($A), memory: *mut arena.Arena) -> Result(CrowdSaved, arena.OutOfMemory) {
    let mut copy := copy_empty(memory);
    crowd.columns_read(&mut copy)!;
    return .value(copy.view(crowd.names));
};

/// Far more seconds than a game is played, few enough that a tick still counts.
const CLOCK_MAX: f64 = 1e9;

const Crowd.is_whole := fn(crowd: *Crowd($A), saved: *CrowdSaved) -> b8 {
    for position in 1 .. math.max(saved.agents.count, 1) {
        if saved.agents[position - 1] >= saved.agents[position] {
            return false;
        }
    }
    let fits := saved.shape != crowd.tree.shape or crowd.has_columns(saved);
    return fits and saved.minds.count == saved.agents.count and saved.names.count <= NODES_MAX and saved.clock >= 0
        and saved.clock <= CLOCK_MAX;
};

/// Whether each agent has as many counts and marks as the tree needs.
const Crowd.has_columns := fn(crowd: *Crowd($A), saved: *CrowdSaved) -> b8 {
    return saved.counts.count == saved.agents.count * crowd.tree.counts_count
        and saved.marks.count == saved.agents.count * crowd.tree.marks_count;
};

/// Whether the state of one agent of a save is one that ticks leave behind. Any other could tick without an end, stand
/// still for ever or trap.
const Crowd.is_sound := fn(crowd: *Crowd($A), saved: *CrowdSaved, position: u64) -> b8 {
    let mind := &saved.minds[position];
    let nodes := crowd.tree.nodes;
    let counts := saved.counts[position * crowd.tree.counts_count .. saved.counts.count];
    let marks := saved.marks[position * crowd.tree.marks_count .. saved.marks.count];
    if not (mind.ticked >= 0 and mind.ticked <= saved.clock) {
        return false;
    }
    if (mind.running & ~range_bits(0, convert.exact(u32, nodes.count))) != 0 {
        return false;
    }
    for index in 0 .. convert.exact(u32, nodes.count) {
        let node := &nodes[index];
        if (mind.running & bit(index)) == 0 {
            // Nothing runs below a node that does not.
            if (mind.running & range_bits(index, node.end)) != 0 {
                return false;
            }
            if node.kind is .cooldown(_) and not math.is_finite(marks[node.slot]) {
                return false;
            }
            continue;
        }
        let is_sound := switch node.kind {
            case .sequence: { crowd.runs_child(mind, index, counts[node.slot]) };
            case .repeat(_): { counts[node.slot] < u32.maximum };
            case .cooldown(_), .timeout(_): { math.is_finite(marks[node.slot]) };
            case .wait(_): { math.is_finite(marks[node.slot]) and marks[node.slot] <= saved.clock };
            case _: { true };
        };
        if not is_sound {
            return false;
        }
    }
    return true;
};

/// Whether `wanted` is the one child of `parent` that runs.
const Crowd.runs_child := fn(crowd: *Crowd($A), mind: *Mind, parent: u32, wanted: u32) -> b8 {
    let nodes := crowd.tree.nodes;
    let mut child := parent + 1;
    let mut is_there := false;
    while child < nodes[parent].end limit iterations NODES_MAX {
        if ((mind.running & bit(child)) != 0) != (child == wanted) {
            return false;
        }
        is_there = is_there or child == wanted;
        child = nodes[child].end;
    }
    return is_there;
};

/// The bits from `from` to before `end`.
const range_bits := fn(from: u32, end: u32) -> u64
requires end <= NODES_MAX
{
    let below := if end == NODES_MAX { u64.maximum } else { bit(end) - 1 };
    return below & ~(bit(from) - 1);
};

/// Takes every agent out without a word to its leaves.
const Crowd.empty := fn(crowd: *mut Crowd($A), clock: f64, cursor: u32) {
    for mind in crowd.minds {
        *mind = .{};
    }
    crowd.clock = clock;
    crowd.cursor = cursor;
    crowd.active_count = 0;
    context.live.set(crowd.object, ACTIVE, 0);
};

/// Puts the state of one agent of a save of this shape back, after its `begin`.
const Crowd.agent_put := fn(crowd: *mut Crowd($A), saved: *CrowdSaved, position: u64) {
    let index := saved.agents[position];
    crowd.minds[index] = saved.minds[position];
    crowd.minds[index].is_active = true;
    let counts := crowd.counts_of(index);
    for slot in 0 .. crowd.tree.counts_count {
        counts[slot] = saved.counts[position * crowd.tree.counts_count + slot];
    }
    let marks := crowd.marks_of(index);
    for slot in 0 .. crowd.tree.marks_count {
        marks[slot] = saved.marks[position * crowd.tree.marks_count + slot];
    }
    for node in crowd.tree.nodes {
        // Neither ends later than it would when it began now, whatever a damaged save says.
        switch node.kind {
            case .cooldown(seconds), .timeout(seconds): {
                marks[node.slot] = math.min(marks[node.slot], crowd.clock + seconds);
            };
            case _: {};
        }
    }
};

/// Puts a save back. Into a tree of another shape, or from a broken save, it keeps who is active and starts them over,
/// as it does the single agents whose state is damaged. What became of each is in the report, which lies in the crowd's
/// memory.
pub const Crowd.restore := fn(crowd: *mut Crowd($A), saved: *CrowdSaved) -> Result(CrowdChange, arena.OutOfMemory) {
    let fit: Fit = if not crowd.is_whole(saved) {
        .broken_save
    } else if saved.shape != crowd.tree.shape {
        .other_shape
    } else {
        .same_shape
    };
    let is_same := fit == .same_shape;
    // Whether an agent's state is sound is asked once, here, and its answer is read again when the agents begin.
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let sound := memory.push_slice(b8, saved.agents.count)!;
    let mut damaged: u32 = 0;
    for position in 0 .. saved.agents.count {
        sound[position] = is_same and crowd.is_sound(saved, position);
        damaged += if is_same and not sound[position] { 1 } else { 0 };
    }
    // All that can fail comes first, so a refusal leaves the crowd as it is.
    let mut names := crowd.names;
    if crowd.shape != crowd.tree.shape {
        names = names_reused(crowd.memory, crowd.tree, crowd.names)!;
    }
    let columns := crowd.columns_for(crowd.tree)!;
    let before: Slice(*String) = if saved.names.count <= NODES_MAX { saved.names } else { .{} };
    let restored := if is_same {
        crowd.damage_report(damaged)!
    } else {
        crowd.change_report(before, names, saved.minds)!
    };

    crowd.names = names;
    crowd.shape = crowd.tree.shape;
    crowd.columns_set(columns, crowd.tree);
    crowd.empty(if fit == .broken_save { 0.0 } else { saved.clock }, saved.cursor);
    let mut change: CrowdChange = .{ fit, restored };
    for position in 0 .. saved.agents.count {
        let index := saved.agents[position];
        if index >= crowd.minds.count {
            change.agents_dropped += 1;
            continue;
        }
        // A broken save may name one twice.
        if crowd.minds[index].is_active {
            continue;
        }
        crowd.begin(index);
        if is_same and sound[position] {
            crowd.agent_put(saved, position);
            change.agents_kept += 1;
        } else {
            change.agents_restarted += 1;
        }
    }
    context.live.add(crowd.object, RESTARTED, change.agents_restarted);
    if change.agents_dropped > 0 {
        log.warn(
            "a save has more agents than the crowd takes",
            .{ dropped = change.agents_dropped, agents_max = crowd.minds.count },
        );
    }
    if damaged > 0 {
        log.warn("a save has agents in a state that no tick leaves, and they start over", .{ agents = damaged });
    }
    log.info(
        "a crowd was put back",
        .{ why = fit, kept = change.agents_kept, restarted = change.agents_restarted, dropped = change.agents_dropped },
    );
    return .value(change);
};

const Crowd.damage_report := fn(crowd: *Crowd($A), damaged: u32) -> Result(Restored, arena.OutOfMemory) {
    if damaged == 0 {
        return .value(.{});
    }
    let mut restoring := Restoring.create(crowd.memory);
    restoring.add(.{ kind = "agents", name = "in a damaged state", became = .restarted, count = damaged })!;
    return .value(restoring.finish("behaviour tree"));
};
