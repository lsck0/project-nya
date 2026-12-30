//! Hitboxes: a character's limbs as bodies, one to a shape hung on a bone. They follow the animation, so a sword
//! strikes an arm where it is drawn; let loose, they are a ragdoll, and the pose follows them.
//!
//! A hit finds its limb by the body: `world.owner(hit.other)` says whose, `Hitboxes.bone_of(hit.other)` which bone. A
//! rig is plain data that an `.nc` file fills through `std/serde`.
scope hitbox;

const arena := scope "std/arena";
const convert := scope "std/convert";
const flags := scope "std/flags";
const iter := scope "std/iter";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const spatial := scope "engine/physics/world"(.{ solver = scope "engine/physics/spatial" });
const terms := scope "engine/physics/terms";

/// The most a character has.
pub const HITBOXES_MAX: u64 = 32;
/// A limb further than this from its bone, in world units, was cut and not swung: it is put there instead of driven.
pub const SNAP_DISTANCE: f32 = 4.0;

const EPSILON: f32 = 1e-6;

pub const Shape := union {
    /// By its full size.
    box: f32x3;
    /// Along the hitbox's own `y`; `length` is between the centres of its caps.
    capsule: struct { radius: f32; length: f32; };
};

/// How a ragdoll joins a hitbox to the one on the nearest bone above that has one. A second hitbox on a bone is welded
/// to the first, whatever it says, and one with none above it is joined to nothing. Angles are radians from the pose
/// the ragdoll begins in.
pub const Joint := union {
    /// Turns every way about the bone's start, a shoulder.
    ball: struct {
        /// The middle of its cone, in the bone's frame.
        axis: f32x3 = .{ 0, 1, 0 };
        /// Half the cone's opening, 0 for a free one.
        cone: f32 = 0.0;
    };
    /// Turns about `axis` alone, an elbow. Free unless `upper` is above `lower`.
    hinge: struct { axis: f32x3; lower: f32 = 0.0; upper: f32 = 0.0; };
    weld;
};

/// One shape on one bone, in the bone's frame and in model units, before the character's scale.
pub const Hitbox := struct {
    /// By the name the model gave it.
    bone: String;
    shape: Shape;
    offset: f32x3 = .{};
    rotation: math.Euler = .{};
    joint: Joint = .ball(.{});
};

/// What a model's skeleton has to say, and what of it this module reads: a bone is a place in both lists, and one above
/// another comes before it.
pub const Bones := struct {
    names: Slice(*String);
    parents: Slice(*?u32);
};

pub const Bones.find := fn(bones: Bones, name: String) -> ?u32 {
    for (index, own) in bones.names |> iter.enumerate() {
        if *own == name {
            return .some(convert.exact(u32, index));
        }
    }
    return .none;
};

pub const RigError := union {
    /// More than `HITBOXES_MAX`.
    too_many: u64;
    /// The hitbox at this place holds a number that is not finite, or a size or an opening that is none.
    number_out_of_bounds: u64;
    /// The hinge at this place has no axis.
    axis_missing: u64;
    /// The skeleton has no bone of this name.
    bone_missing: String;
};

/// Whether a rig can be made on `bones`. `Hitboxes.create` asks it too; a tool or a loader asks early.
pub const check := fn(rig: Slice(*Hitbox), bones: Bones) -> Result(void, RigError) {
    if rig.count > HITBOXES_MAX {
        return .error(.too_many(rig.count));
    }
    for (place, box) in rig |> iter.enumerate() {
        let turned: f32x3 = .{ box.rotation.pitch, box.rotation.yaw, box.rotation.roll };
        let has_size := switch box.shape {
            case .box(size): { math.is_finite(size) and size.x > 0.0 and size.y > 0.0 and size.z > 0.0 };
            case .capsule(capsule): {
                math.is_finite(capsule.radius)
                    and math.is_finite(capsule.length)
                    and capsule.radius > 0.0
                    and capsule.length > 0.0
            };
        };
        let has_range := switch box.joint {
            case .ball(ball): { math.is_finite(ball.axis) and math.is_finite(ball.cone) and ball.cone >= 0.0 };
            case .hinge(hinge): {
                math.is_finite(hinge.axis) and math.is_finite(hinge.lower) and math.is_finite(hinge.upper)
            };
            case .weld: { true };
        };
        if not has_size or not has_range or not math.is_finite(box.offset) or not math.is_finite(turned) {
            return .error(.number_out_of_bounds(place));
        }
        if let .hinge(hinge) := box.joint and math.length(hinge.axis) <= EPSILON {
            return .error(.axis_missing(place));
        }
        if bones.find(box.bone) is .none {
            return .error(.bone_missing(box.bone));
        }
    }
};

pub const Options := struct(Layer: type, Owner: type) {
    /// The layers the limbs are in, so that a question can ask for limbs alone.
    layers: flags.flags(Layer);
    /// What they are struck by. While they follow, they meet dynamic bodies only.
    meets: flags.flags(Layer) = .all;
    /// Whose they are, for a hit.
    owner: ?Owner = .none;
    /// The character's uniform scale. A body's shape does not follow a later one.
    scale: f32 = 1.0;
    /// Where the bodies stand until the first `follow`.
    position: f32x3 = .{};
};

pub const CreateError := union {
    rig: RigError;
    refused: terms.Refusal;
    out_of_memory;
};

const Limb := struct {
    body: spatial.BodyId;
    bone: u32;
    /// The shape's place in the bone's frame.
    offset: f32x3;
    turn: math.Quaternion;
    joint: Joint;
    /// To the limb above, while it is a ragdoll.
    held: ?spatial.JointId = .none;
};

/// One character's hitboxes, beside the world whose bodies they name. Those names are good for one run, so a save
/// leaves them out, no entity holds them, and the program makes them again after a load. Keep them in a `world.Side`.
pub const Hitboxes := struct(Layer: type) {
    limbs: list.Fixed(Limb, HITBOXES_MAX) = .{};
    layers: flags.flags(Layer) = .{};
    meets: flags.flags(Layer) = .{};
    scale: f32 = 1.0;
    /// Whether they were on the pose once, from where a swing has a speed.
    is_placed: b8 = false;
    is_ragdoll: b8 = false;
};

/// All of them or none.
pub const Hitboxes.create := fn(
    world: *mut spatial.World($Layer, $Owner),
    bones: Bones,
    rig: Slice(*Hitbox),
    options: Options(Layer, Owner),
    site: meta.Location = meta.caller(),
) -> Result(Hitboxes(Layer), CreateError)
requires options.scale > 0.0 and math.is_finite(options.scale)
{
    if let .error(reason) := check(rig, bones) {
        log.warn("a hitbox rig was refused", .{ reason, site });
        return .error(.rig(reason));
    }
    let mut made: Hitboxes(Layer) = .{ layers = options.layers, meets = options.meets, scale = options.scale };
    defer(.error) made.destroy(world, site);
    for box in rig {
        let shape: spatial.Shape = switch box.shape {
            case .box(size): { .box(size * options.scale) };
            case .capsule(capsule): {
                .capsule(.{ radius = capsule.radius * options.scale, length = capsule.length * options.scale })
            };
        };
        let body := world.add(
            .{
                shape,
                position = options.position,
                kind = .kinematic,
                is_sleepless = true,
                layers = options.layers,
                meets = options.meets,
                owner = options.owner,
                name = box.bone,
            },
            site,
        )!;
        _ = made.limbs.push(
            .{
                body,
                bone = bones.find(box.bone).or(0),
                offset = box.offset,
                turn = math.Quaternion.from_euler(box.rotation),
                joint = box.joint,
            },
        );
    }
    return made;
};

/// Removes the bodies, and a ragdoll's joints with them. Again, or after they were removed one by one, does nothing.
#resource.Release
pub const Hitboxes.destroy := fn(
    boxes: *mut Hitboxes($Layer),
    world: *mut spatial.World(Layer, $Owner),
    site: meta.Location = meta.caller(),
) {
    for limb in boxes.limbs.view() {
        if world.contains(limb.body) {
            world.remove(limb.body, site);
        }
    }
    boxes.limbs.clear();
    boxes.is_placed = false;
    boxes.is_ragdoll = false;
};

/// The bone that `body` hangs on, `.none` for a body that is none of these.
pub const Hitboxes.bone_of := fn(boxes: *Hitboxes($Layer), body: spatial.BodyId) -> ?u32 {
    for limb in boxes.limbs.view() {
        if limb.body == body {
            return .some(limb.bone);
        }
    }
    return .none;
};

/// Drives every body to its bone by speed, so what it strikes in the next step feels the swing. `frames` are the bones'
/// matrices in the model, `placement` the model's in the world as drawn. The first call, and a limb past
/// `SNAP_DISTANCE`, is put there. A bone whose matrix gives no place leaves its limb as it is. No time holds them
/// still, and a ragdoll is left to the solver.
pub const Hitboxes.follow := fn(
    boxes: *mut Hitboxes($Layer),
    world: *mut spatial.World(Layer, $Owner),
    frames: Slice(*f32x4x4),
    placement: f32x4x4,
    seconds: f32,
)
requires math.is_finite(seconds) and seconds >= 0.0
{
    if boxes.is_ragdoll {
        return;
    }
    for limb in boxes.limbs.view() {
        if not world.contains(limb.body) {
            continue;
        }
        let frame := placement * frames[limb.bone];
        let target := point_in(frame, limb.offset);
        let .some(bone) := Place.read(frame) else {
            world.refuse(limb.body);
            continue;
        };
        if not math.is_finite(target) {
            world.refuse(limb.body);
            continue;
        }
        let turned := (bone.rotation * limb.turn).normalize();
        let body := world[limb.body];
        let position := body.position;
        let rotation := body.rotation;
        if not boxes.is_placed or math.distance(target, position) > SNAP_DISTANCE {
            world.place(limb.body, target, turned);
            world.velocity_set(limb.body, .{});
            world.spin_set(limb.body, .{});
        } else if seconds == 0.0 {
            world.velocity_set(limb.body, .{});
            world.spin_set(limb.body, .{});
        } else {
            world.velocity_set(limb.body, (target - position) / seconds);
            // `q` and `-q` are one turn, and one of the two goes the long way round.
            let turn := (turned * rotation.conjugate()).normalize();
            let short: math.Quaternion = if turn.lanes.w < 0.0 { .{ lanes = -turn.lanes } } else { turn };
            let way := short.to_axis_angle();
            world.spin_set(limb.body, way.axis * (way.angle / seconds));
        }
    }
    boxes.is_placed = true;
};

// SEEN WHILE IT RUNS

/// What a character's hitboxes are in `context.live`: `context.live.open(&hitbox.Hitboxes.KIND, "hero's limbs")`.
pub const Hitboxes.KIND: live.Kind = .{
    name = "hitboxes",
    numbers = .{ .{ name = "limbs" }, .{ name = "limbs joined" }, .{ name = "scale, thousandths" } },
    states = .{ "not placed yet", "on the pose", "a ragdoll" },
};
const LIMBS: u64 = 0;
const LIMBS_JOINED: u64 = 1;
const SCALE: u64 = 2;
const NOT_PLACED: u64 = 0;
const ON_POSE: u64 = 1;
const RAGDOLL: u64 = 2;

/// Writes the hitboxes into `object`, after their last change of a frame. Whoever
/// holds them opens the object beside them, never in them, and closes it on the same thread where they are destroyed.
pub const Hitboxes.show := fn(boxes: *Hitboxes($Layer), object: live.Object) {
    let mut joined: u64 = 0;
    for limb in boxes.limbs.view() {
        if limb.held is .some(_) {
            joined += 1;
        }
    }
    let state := if boxes.is_ragdoll { RAGDOLL } else if boxes.is_placed { ON_POSE } else { NOT_PLACED };
    context.live.state_set(object, state);
    context.live.capacity_set(object, LIMBS, HITBOXES_MAX);
    context.live.set(object, LIMBS, boxes.limbs.view().count);
    context.live.set(object, LIMBS_JOINED, joined);
    context.live.set(object, SCALE, convert.saturate(u64, boxes.scale * 1e3));
};

// RAGDOLL

pub const Fall := struct(Layer: type) {
    /// What the loose limbs meet: the ground now, which a hitbox that follows never does.
    meets: flags.flags(Layer) = .all;
    /// The blow, in world units per second, on top of the speed the animation gave each limb.
    velocity: f32x3 = .{};
};

/// Joins every limb to the one above as the rig says and lets them fall. When a joint is refused they follow on as
/// before.
pub const Hitboxes.fall := fn(
    boxes: *mut Hitboxes($Layer),
    world: *mut spatial.World(Layer, $Owner),
    bones: Bones,
    options: Fall(Layer) = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, spatial.BodyError)
requires not boxes.is_ragdoll and math.is_finite(options.velocity)
{
    defer(.error) boxes.joints_remove(world, site);
    // Every joint before any body is loose, so that a refusal has nothing to undo but joints.
    for (place, limb) in boxes.limbs.view() |> iter.enumerate() {
        let .some(above) := boxes.limb_above(bones, place) else {
            continue;
        };
        let upper := *boxes.limbs[above];
        // Where the program took a limb's body away, what hung on it falls by itself.
        if not world.contains(limb.body) or not world.contains(upper.body) {
            continue;
        }
        let bone := boxes.bone_place(world, limb);
        let mut joint: spatial.JointOptions = .{ kind = .weld, anchor = bone.position };
        if upper.bone != limb.bone {
            switch limb.joint {
                case .ball(ball): {
                    joint.kind = .ball;
                    joint.axis = bone.rotation.rotate(ball.axis);
                    joint.is_limited = ball.cone > 0.0;
                    joint.upper = ball.cone;
                };
                case .hinge(hinge): {
                    joint.kind = .hinge;
                    joint.axis = bone.rotation.rotate(hinge.axis);
                    joint.is_limited = hinge.upper > hinge.lower;
                    joint.lower = hinge.lower;
                    joint.upper = hinge.upper;
                };
                case .weld: {};
            }
        }
        limb.held = .some(world.join(upper.body, limb.body, joint, site)!);
    }
    for limb in boxes.limbs.view() {
        if not world.contains(limb.body) {
            continue;
        }
        // Read before the kind changes, so the swing carries on into the fall.
        let velocity := world.velocity(limb.body);
        let spin := world.spin(limb.body);
        world.kind_set(limb.body, .dynamic);
        world.layers_set(limb.body, boxes.layers, options.meets);
        world.velocity_set(limb.body, velocity + options.velocity);
        world.spin_set(limb.body, spin);
    }
    boxes.is_ragdoll = true;
    log.info("a ragdoll fell", .{ limbs = boxes.limbs.view().count });
};

/// Takes the joints away and has the bodies follow again; the next `follow` puts them back on the animation. Bring the
/// weight of `pose` to 0 first, since it reads the bodies.
pub const Hitboxes.stand := fn(
    boxes: *mut Hitboxes($Layer),
    world: *mut spatial.World(Layer, $Owner),
    site: meta.Location = meta.caller(),
) {
    if not boxes.is_ragdoll {
        return;
    }
    boxes.joints_remove(world, site);
    for limb in boxes.limbs.view() {
        if world.contains(limb.body) {
            world.kind_set(limb.body, .kinematic);
            world.velocity_set(limb.body, .{});
            world.spin_set(limb.body, .{});
            world.layers_set(limb.body, boxes.layers, boxes.meets);
        }
    }
    boxes.is_ragdoll = false;
    boxes.is_placed = false;
};

/// Turns every bone with a hitbox toward where its body lies, by `weight` of the way, and moves the topmost ones there
/// too. `locals` is the pose to change, each bone in its parent's frame. The others keep the animation's turn, and so
/// do those whose matrix gives no place.
pub const Hitboxes.pose := fn(
    boxes: *Hitboxes($Layer),
    world: *spatial.World(Layer, $Owner),
    bones: Bones,
    placement: f32x4x4,
    locals: Slice(*mut math.Transform),
    weight: f32,
) -> Result(void, arena.OutOfMemory)
requires weight >= 0.0 and weight <= 1.0
{
    if boxes.limbs.view().count == 0 or weight == 0.0 or not Place.is_there(placement) {
        return;
    }
    let memory := arena.scratch(context.allocator);
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    // The pose's own frames in the model as far as they are done, a parent before its children, each written before it
    // is read.
    let frames := memory.push_uninitialized(f32x4x4, locals.count)!;
    let is_carried := memory.push_slice(b8, locals.count)!;
    let limb_of_bone := memory.push_uninitialized(u8, locals.count)!;
    boxes.limb_of_bone_fill(limb_of_bone);
    let model := Place.of(placement);
    for index in 0 .. locals.count {
        let bone := convert.exact(u32, index);
        let above := bones.parents[index];
        let local := &mut locals[index];
        if let .some(parent) := above {
            is_carried[index] = is_carried[parent] or limb_of_bone[parent] != NO_LIMB;
        }
        let is_there := math.normalize_or(local.rotation.lanes, .{}) != f32x4.{}
            and (if let .some(parent) := above { Place.is_there(frames[parent]) } else { true });
        let place := limb_of_bone[bone];
        if place != NO_LIMB and is_there and world.contains(boxes.limbs[place].body) {
            let loose := boxes.bone_place(world, boxes.limbs[place]);
            let origin := point_from(placement, loose.position);
            let turned := model.rotation.conjugate() * loose.rotation;
            let parent_turn := if let .some(parent) := above {
                Place.of(frames[parent]).rotation
            } else {
                math.Quaternion.identity
            };
            let turn := (parent_turn.conjugate() * turned).normalize();
            local.rotation = local.rotation.normalize().slerp(turn, weight);
            // Without the topmost one's place a fallen character would lie down where it stood.
            if not is_carried[index] {
                let place_there := if let .some(parent) := above { point_from(frames[parent], origin) } else { origin };
                local.position += (place_there - local.position) * weight;
            }
        }
        let own := local.to_matrix();
        frames[index] = if let .some(parent) := above { frames[parent] * own } else { own };
    }
};

/// The first hitbox on a bone, which is the one that stands for it.
const Hitboxes.limb_on := fn(boxes: *Hitboxes($Layer), bone: u32) -> ?u64 {
    for (place, limb) in boxes.limbs.view() |> iter.enumerate() {
        if limb.bone == bone {
            return .some(place);
        }
    }
    return .none;
};

/// What `limb_of_bone` holds for a bone with no hitbox.
const NO_LIMB: u8 = 255;

/// Writes into `limb_of_bone`, a place for each bone, the place of the first hitbox on the bone, `NO_LIMB` where there
/// is none: what `limb_on` answers, for a pass that asks it of every bone.
const Hitboxes.limb_of_bone_fill := fn(boxes: *Hitboxes($Layer), limb_of_bone: Slice(*mut u8)) {
    for slot in limb_of_bone {
        *slot = NO_LIMB;
    }
    for (place, limb) in boxes.limbs.view() |> iter.enumerate() {
        if limb.bone < limb_of_bone.count and limb_of_bone[limb.bone] == NO_LIMB {
            limb_of_bone[limb.bone] = convert.exact(u8, place);
        }
    }
};

/// The limb that the one at `place` hangs on.
const Hitboxes.limb_above := fn(boxes: *Hitboxes($Layer), bones: Bones, place: u64) -> ?u64 {
    let bone := boxes.limbs[place].bone;
    let first := boxes.limb_on(bone)?;
    if first != place {
        return .some(first);
    }
    let mut above := bones.parents[bone];
    while above is .some(_) limit iterations bones.parents.count {
        let parent := above?;
        if let .some(found) := boxes.limb_on(parent) {
            return .some(found);
        }
        above = bones.parents[parent];
    }
    return .none;
};

const Hitboxes.joints_remove := fn(
    boxes: *mut Hitboxes($Layer),
    world: *mut spatial.World(Layer, $Owner),
    site: meta.Location,
) {
    for limb in boxes.limbs.view() {
        if let .some(joint) := limb.held and world.holds(joint) {
            world.unjoin(joint, site);
        }
        limb.held = .none;
    }
};

const Place := struct {
    position: f32x3;
    rotation: math.Quaternion;
};

/// Whether a matrix gives a place: it is finite, and none of its axes has no length.
const Place.is_there := fn(matrix: f32x4x4) -> b8 {
    let mut is_whole := math.is_finite(matrix[3].xyz);
    for axis in 0 .. 3 {
        is_whole = is_whole and math.normalize_or(matrix[axis].xyz, .{}) != f32x3.{};
    }
    return is_whole;
};

/// The place a matrix gives, without its scale, `.none` where it gives none: the matrix is not finite, or one of its
/// axes has no length. Both in one go for `Place.is_there` and `Place.of`.
const Place.read := fn(matrix: f32x4x4) -> ?Place {
    if not math.is_finite(matrix[3].xyz) {
        return .none;
    }
    let x := math.normalize_or(matrix[0].xyz, .{});
    let y := math.normalize_or(matrix[1].xyz, .{});
    let z := math.normalize_or(matrix[2].xyz, .{});
    if x == f32x3.{} or y == f32x3.{} or z == f32x3.{} {
        return .none;
    }
    let turn: f32x3x3 = .{ x, y, z };
    return .some(.{ position = matrix[3].xyz, rotation = math.Quaternion.from_matrix(turn).normalize() });
};

/// The place a matrix gives, without its scale.
const Place.of := fn(matrix: f32x4x4) -> Place {
    let turn: f32x3x3 = .{
        math.normalize(matrix[0].xyz),
        math.normalize(matrix[1].xyz),
        math.normalize(matrix[2].xyz),
    };
    return .{ position = matrix[3].xyz, rotation = math.Quaternion.from_matrix(turn).normalize() };
};

/// Where the bone under a limb is in the world, by its body: the way back through the shape's offset, which has grown
/// with the character.
const Hitboxes.bone_place := fn(boxes: *Hitboxes($Layer), world: *spatial.World(Layer, $Owner), limb: *Limb) -> Place {
    let body := world[limb.body];
    let rotation := (body.rotation * limb.turn.conjugate()).normalize();
    return .{ position = body.position - rotation.rotate(limb.offset * boxes.scale), rotation };
};

/// A point of `frame`, in the space `frame` stands in.
pub const point_in := fn(frame: f32x4x4, point: f32x3) -> f32x3 {
    return (frame * f32x4.{ point.x, point.y, point.z, 1.0 }).xyz;
};

/// The way back, for a frame of right angles and any scale.
pub const point_from := fn(frame: f32x4x4, point: f32x3) -> f32x3 {
    let away := point - frame[3].xyz;
    return .{
        math.dot(away, frame[0].xyz) / math.dot(frame[0].xyz, frame[0].xyz),
        math.dot(away, frame[1].xyz) / math.dot(frame[1].xyz, frame[1].xyz),
        math.dot(away, frame[2].xyz) / math.dot(frame[2].xyz, frame[2].xyz),
    };
};
