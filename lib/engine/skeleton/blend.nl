//! Clips mixed by what a character does: idle, walk and run along its speed, or steps to every side on a plane.
//!
//! ```nya
//! let mut blend: Blend = .{};
//! let moving := blend.line(SPEED)!;
//! blend.child(moving, blend.clip(clip_id("idle"))!, .{ 0.0, 0.0 })!;
//! blend.child(moving, blend.clip(clip_id("walk"))!, .{ 1.5, 0.0 })!;
//! blend.child(moving, blend.clip(clip_id("run"))!, .{ 5.0, 0.0 })!;
//! blend.root = .some(moving);
//!
//! blend.parameters[SPEED] = speed;
//! blend.update(skeleton, tick.seconds);
//! let pose := blend.pose(skeleton, frame.alpha);
//! ```
//!
//! All clips share one phase, so feet stay together: a walk's left step falls on a run's.
scope blend;

const convert := scope "std/convert";
const list := scope "std/list";
const math := scope "std/math";
const .{ ClipId, Pose, Skeleton, clock_between, wrap } := scope "engine/skeleton";

pub const NODES_MAX: u32 = 32;
pub const CHILDREN_MAX: u32 = 8;
pub const PARAMETERS_MAX: u32 = 8;
/// Nodes on the way from the root to a clip, both counted.
pub const DEPTH_MAX: u32 = 4;

/// Two places closer than its square root say nothing about each other.
const EPSILON: f32 = 1e-6;

/// The number of a node of one blend.
pub const Node := distinct u8;

pub const Kind := union {
    clip: ClipId;
    /// Mixed by one parameter.
    line: u8;
    /// Mixed by two.
    plane: struct { x: u8; y: u8; };
};

pub const Child := struct {
    node: Node;
    /// Where it stands among the parameters' values. A line reads `x` alone.
    position: f32x2;
};

pub const NodeData := struct {
    kind: Kind;
    /// In the order of `position.x`.
    children: list.Fixed(Child, CHILDREN_MAX) = .{};
};

pub const Blend := struct {
    nodes: list.Fixed(NodeData, NODES_MAX) = .{};
    /// The last node added unless set.
    root: ?Node = .none;
    /// Speed, direction, lean: what they mean is the game's. One that is no finite number counts as 0.
    parameters: f32[PARAMETERS_MAX] = .{};
    /// Where the whole of it is in its cycle, 0 to 1.
    phase: f32 = 0.0;
    /// Before the last update, for a frame between two ticks.
    phase_before: f32 = 0.0;
    /// Counts as 0 where it is no finite number, as a parameter does.
    speed: f32 = 1.0;
    is_looping: b8 = true;
    /// What each node has, for a debug view too.
    weights: f32[NODES_MAX] = .{};
    weights_before: f32[NODES_MAX] = .{};
    /// The mixed clips' length by weight, without those of no length, which the phase runs against.
    seconds: f32 = 0.0;
};

pub const BlendError := union {
    /// `NODES_MAX` nodes, or `CHILDREN_MAX` of one.
    full;
    /// A clip has no children.
    parent_is_clip;
    /// Past `DEPTH_MAX`, or a node under itself.
    too_deep;
};

const Blend.add := fn(blend: *mut Blend, kind: Kind) -> Result(Node, BlendError) {
    if blend.nodes.count == NODES_MAX {
        return .error(.full);
    }
    let node := Node.(convert.exact(u8, blend.nodes.count));
    _ = blend.nodes.push(.{ kind });
    blend.root = .some(node);
    return .value(node);
};

pub const Blend.clip := fn(blend: *mut Blend, clip: ClipId) -> Result(Node, BlendError) {
    return blend.add(.clip(clip));
};

pub const Blend.line := fn(blend: *mut Blend, parameter: u8) -> Result(Node, BlendError)
requires parameter < PARAMETERS_MAX
{
    return blend.add(.line(parameter));
};

pub const Blend.plane := fn(blend: *mut Blend, x: u8, y: u8) -> Result(Node, BlendError)
requires x < PARAMETERS_MAX and y < PARAMETERS_MAX
{
    return blend.add(.plane(.{ x, y }));
};

const Blend.data := fn(blend: *mut Blend, node: Node) -> *mut NodeData {
    return &mut blend.nodes.items[u8.(node)];
};

pub const Blend.child := fn(blend: *mut Blend, parent: Node, child: Node, position: f32x2) -> Result(void, BlendError) {
    let data := blend.data(parent);
    if data.kind is .clip(_) {
        return .error(.parent_is_clip);
    }
    if data.children.count == CHILDREN_MAX {
        return .error(.full);
    }
    let before := data.children;
    _ = data.children.push(.{ node = child, position });
    let mut at := data.children.count - 1;
    while at > 0 and data.children.items[at - 1].position.x > position.x limit none {
        data.children.items[at] = data.children.items[at - 1];
        at -= 1;
    }
    data.children.items[at] = .{ node = child, position };
    // A node under itself has no end, so it is found by the same count.
    for index in 0 .. blend.nodes.count {
        if not blend.fits(Node.(convert.exact(u8, index)), DEPTH_MAX) {
            data.children = before;
            return .error(.too_deep);
        }
    }
};

const Blend.fits := fn(blend: *Blend, node: Node, depth: u32) -> b8 {
    if depth == 0 {
        return false;
    }
    for child in blend.nodes.items[u8.(node)].children.view() {
        if not blend.fits(child.node, depth - 1) {
            return false;
        }
    }
    return true;
};

const Share := struct {
    clip: ClipId;
    weight: f32;
};

const Mix := list.Fixed(Share, NODES_MAX);

/// Works out `weights` and `seconds` from the parameters and moves nothing.
pub const Blend.evaluate := fn(blend: *mut Blend, skeleton: *Skeleton) {
    blend.weights = .{};
    if let .some(root) := blend.root {
        blend.walk(root, 1.0);
    }
    let mut total: f32 = 0.0;
    let mut seconds: f32 = 0.0;
    let mix := blend.mix(1.0);
    for share in mix.view() {
        // A pose of no length has no pace, and as a length of 0 it would drive that of the others up.
        if let .some(clip) := skeleton.clip(share.clip) and clip.seconds > 0.0 {
            total += share.weight;
            seconds += share.weight * clip.seconds;
        }
    }
    // By the weight of those counted: one the skeleton lacks does not make the others run faster either.
    blend.seconds = if total > 0.0 { seconds / total } else { 0.0 };
};

/// The clips with a weight, `alpha` of the way through the last update.
const Blend.mix := fn(blend: *Blend, alpha: f32) -> Mix {
    let mut mix: Mix = .{};
    for index in 0 .. blend.nodes.count {
        let weight := math.lerp(blend.weights_before[index], blend.weights[index], alpha);
        if let .clip(clip) := blend.nodes.items[index].kind and weight > 0.0 {
            mix_add(&mut mix, clip, weight);
        }
    }
    return mix;
};

/// A clip under two nodes is sampled once.
const mix_add := fn(mix: *mut Mix, clip: ClipId, weight: f32) {
    for share in mix.items[0 .. mix.count] {
        if share.clip == clip {
            share.weight += weight;
            return;
        }
    }
    // There is a place for every node.
    _ = mix.push(.{ clip, weight });
};

const Blend.parameter := fn(blend: *Blend, parameter: u8) -> f32 {
    let value := blend.parameters[parameter];
    return if math.is_finite(value) { value } else { 0.0 };
};

const Blend.walk := fn(blend: *mut Blend, node: Node, weight: f32) {
    if weight <= 0.0 {
        return;
    }
    let index := u8.(node);
    blend.weights[index] += weight;
    let data := &blend.nodes.items[index];
    let children := data.children.view();
    let mut weights: f32[CHILDREN_MAX] = .{};
    switch data.kind {
        case .clip(_): { return; };
        case .line(parameter): { line_weights(children, blend.parameter(parameter), &mut weights); };
        case .plane(parameters): {
            let at: f32x2 = .{ blend.parameter(parameters.x), blend.parameter(parameters.y) };
            gradient_band(children, at, &mut weights);
        };
    }
    for position in 0 .. children.count {
        blend.walk(children[position].node, weight * weights[position]);
    }
};

/// The two neighbours of the value share it, and outside the first or the last has all: who stands still plays the
/// idle and not less than none of the walk.
const line_weights := fn(children: Slice(*Child), value: f32, out: *mut f32[CHILDREN_MAX]) {
    if children.count == 0 {
        return;
    }
    let last := children.count - 1;
    if value <= children[0].position.x {
        out[0] = 1.0;
        return;
    }
    if value >= children[last].position.x {
        out[last] = 1.0;
        return;
    }
    for index in 1 .. children.count {
        let end := children[index].position.x;
        if end < value {
            continue;
        }
        let start := children[index - 1].position.x;
        // Of two in one place the second has all.
        let share := if end - start > EPSILON { (value - start) / (end - start) } else { 1.0 };
        out[index - 1] = 1.0 - share;
        out[index] = share;
        return;
    }
};

/// Gradient band interpolation: a child's weight falls from 1 at its own place to 0 at each neighbour's, and the least of
/// these counts. Where no child has any, the nearest has all.
pub const gradient_band := fn(children: Slice(*Child), at: f32x2, out: *mut f32[CHILDREN_MAX])
requires children.count <= CHILDREN_MAX
{
    let mut total: f32 = 0.0;
    let mut nearest: u64 = 0;
    let mut nearest_distance: f32 = f32.maximum;
    for index in 0 .. children.count {
        let own := children[index].position;
        let mut weight: f32 = 1.0;
        for other in children {
            let toward := other.position - own;
            let span := math.dot(toward, toward);
            if span > EPSILON {
                weight = math.min(weight, 1.0 - math.dot(at - own, toward) / span);
            }
        }
        out[index] = math.max(weight, 0.0);
        total += out[index];
        let distance := math.dot(at - own, at - own);
        if distance < nearest_distance {
            nearest = index;
            nearest_distance = distance;
        }
    }
    if total > 0.0 {
        for index in 0 .. children.count {
            out[index] /= total;
        }
    } else if children.count > 0 {
        out[nearest] = 1.0;
    }
};

/// Works out the weights and moves the phase by `seconds`.
pub const Blend.update := fn(blend: *mut Blend, skeleton: *Skeleton, seconds: f32)
requires math.is_finite(seconds)
{
    let was_mixed := blend.seconds > 0.0;
    blend.weights_before = blend.weights;
    blend.phase_before = blend.phase;
    blend.evaluate(skeleton);
    if not was_mixed {
        // Nothing was shown that it could come from.
        blend.weights_before = blend.weights;
    }
    if blend.seconds <= 0.0 {
        return;
    }
    let speed: f32 = if math.is_finite(blend.speed) { blend.speed } else { 0.0 };
    let phase := blend.phase + seconds * speed / blend.seconds;
    blend.phase = if blend.is_looping { wrap(phase, 1.0) } else { math.clamp(phase, 0.0 ..= 1.0) };
};

/// The pose to draw at `app.Frame.alpha`; 1 is that of the last update. Without a clip the skeleton has it is the rest
/// pose.
pub const Blend.pose := fn(blend: *Blend, skeleton: *Skeleton, alpha: f32 = 1.0) -> Pose {
    let mix := blend.mix(alpha);
    let phase := clock_between(blend.phase_before, blend.phase, 1.0, blend.is_looping, alpha);
    // One blend after another, each by its part of what stands so far. The first clip is the start, since the share of
    // the first is all of it, and the rest pose under it would be written over whole.
    let mut mixed: Pose = .{};
    let mut sampled: Pose = .{};
    let mut running: f32 = 0.0;
    @trace("skeleton.blend") {
        for share in mix.view() {
            let .some(clip) := skeleton.clip(share.clip) else {
                continue;
            };
            if running == 0.0 {
                skeleton.sample_into(.some(clip), phase * clip.seconds, &mut mixed);
                running = share.weight;
                continue;
            }
            skeleton.sample_into(.some(clip), phase * clip.seconds, &mut sampled);
            running += share.weight;
            mixed.blend_onto(&sampled, share.weight / running);
        }
    }
    if running == 0.0 {
        skeleton.rest_into(&mut mixed);
    }
    return mixed;
};
