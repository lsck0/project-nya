//! Where every entity stood over the last captures, so a host can ask what a player saw when they pulled the trigger:
//! their screen shows the others late, by the network's delay and the smoothing over it.
//!
//! ```nya
//! let mut view := poses.view_begin(&mut monsters, seen_at, .some(shooter))!;
//! defer view.end(&mut monsters);
//! let hit := monsters.cast(ray, 0.4);
//! ```
//!
//! While a view stands, `World.cast` and everything else that reads `position` sees the past. `World.near` and its
//! kin answer from an index of an earlier moment, and a physics space keeps its own places; neither goes back.
scope poses;

const arena := scope "std/arena";
const convert := scope "std/convert";
const handle := scope "std/handle";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const world := scope "engine/world";

pub const PosesOptions := struct {
    name: String = "poses";
    captures: u32 = 64;
};

const Pose := struct {
    /// 0 for a slot nobody lives in.
    generation: u32 = 0;
    position: f32x3 = .{ 0, 0, 0 };
    rotation: math.Quaternion = math.Quaternion.identity;
};

const Capture := struct {
    tick: u64 = 0;
    slots_used: u64 = 0;
    poses: Slice(*mut Pose) = .{};
};

const CAPTURES: u64 = 0;
const VIEWS: u64 = 1;
const MISSED: u64 = 2;

const POSES: live.Kind = .{
    name = "rewind poses",
    numbers = .{ .{ name = "captures", bound = .overwrites }, .{ name = "views" }, .{ name = "views too old" } },
};

pub const Poses := struct(E: type) {
    captures: Slice(*mut Capture);
    /// How many captures were ever made, and how many of the last stand.
    made: u64 = 0;
    count: u64 = 0;
    /// The present, of the entities a view put elsewhere, while it stands.
    present: Slice(*mut Pose);
    /// The slot of each entity that a view moved, so that ending it visits those and not every slot.
    moved: Slice(*mut u32);
    is_viewing: b8 = false;
    object: live.Object;
};

pub const Poses.create := fn(
    memory: *mut arena.Arena,
    kept: *world.World($E),
    options: PosesOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Poses(E), arena.OutOfMemory)
requires options.captures > 0
{
    let capacity := kept.statistics().capacity;
    let captures := memory.push_slice(Capture, options.captures)!;
    for capture in captures {
        capture.poses = memory.push_uninitialized(Pose, capacity)!;
    }
    let present := memory.push_uninitialized(Pose, capacity)!;
    let moved := memory.push_uninitialized(u32, capacity)!;
    let object := context.live.open(&POSES, options.name, site);
    context.live.capacity_set(object, CAPTURES, options.captures);
    return .{ captures, present, moved, object };
};

#resource.Release
pub const Poses.close := fn(poses: *mut Poses($E), site: meta.Location = meta.caller()) {
    context.live.close(poses.object, site);
    poses.object = .{};
};

pub const Poses.clear := fn(poses: *mut Poses($E))
requires not poses.is_viewing
{
    poses.count = 0;
};

/// Keeps where everything stands after `tick`. A host captures in the ticks it sends, since a client blends between
/// just those. Ticks rise; one that does not starts over.
pub const Poses.capture := fn(poses: *mut Poses($E), kept: *world.World(E), tick: u64)
requires not poses.is_viewing
{
    if poses.count > 0 and tick <= poses.at(0).tick {
        poses.count = 0;
    }
    let capture := &mut poses.captures[poses.made % poses.captures.count];
    capture.tick = tick;
    capture.slots_used = kept.column(.position).count;
    for slot in 0 .. capture.slots_used {
        capture.poses[slot] = pose_read(kept, convert.exact(u32, slot));
    }
    poses.made += 1;
    poses.count = math.min(poses.count + 1, poses.captures.count);
    context.live.set(poses.object, CAPTURES, poses.count);
};

const pose_read := fn(kept: *world.World($E), slot: u32) -> Pose {
    if not kept.is_live(slot) {
        return .{};
    }
    let row: world.Row(*world.World(E)) = .{ world = kept, slot };
    let placed := row.transform();
    return .{ generation = row.handle().generation, position = placed.position, rotation = placed.rotation };
};

/// The capture `back` before the newest.
const Poses.at := fn(poses: *Poses($E), back: u64) -> *Capture
requires back < poses.count
{
    return &poses.captures[(poses.made - 1 - back) % poses.captures.count];
};

pub const ViewError := union {
    /// Older than every capture, or nothing was captured yet.
    too_old;
    /// Two systems want the past at once. A second view would put the first one's past back as the present.
    already_viewing;
};

/// The world as it was. End it before anything else is done with the world.
pub const View := struct {
    tick: f64;
    slots_used: u64;
    /// How many entities stand elsewhere for as long as it lasts.
    moved: u64;
};

/// Puts every entity where a client drew it at `tick`, which lies between two captures: blended as the client blends
/// them. The entity `spared`, the shooter, stays where it is, since its player saw it in the present. So does what a
/// body drives, and what came to be since.
pub const Poses.view_begin := fn(
    poses: *mut Poses($E),
    kept: *mut world.World(E),
    tick: f64,
    spared: ?handle.Handle(E) = .none,
) -> Result(View, ViewError) {
    if poses.is_viewing {
        return .error(.already_viewing);
    }
    let mut older: ?u64 = .none;
    for back in 0 .. poses.count {
        if convert.round_nearest(f64, poses.at(back).tick) <= tick {
            older = .some(back);
            break;
        }
    }
    let .some(back) := older else {
        context.live.add(poses.object, MISSED);
        return .error(.too_old);
    };
    let from := poses.at(back);
    let to: ?*Capture = if back > 0 { .some(poses.at(back - 1)) } else { .none };
    let mut view: View = .{ tick, slots_used = kept.column(.position).count, moved = 0 };
    for index in 0 .. view.slots_used {
        let slot := convert.exact(u32, index);
        // The generation first: a slot nobody lives in, or one that came to be since, needs no pose read.
        let generation := generation_read(kept, slot);
        if generation == 0 or index >= from.slots_used or from.poses[index].generation != generation {
            continue;
        }
        let row: world.Row(*mut world.World(E)) = .{ world = kept, slot };
        if spared == .some(row.handle()) or row.at(.status).contains(.driven) {
            continue;
        }
        let mut pose := from.poses[index];
        // One that was gone or new at the later capture was drawn where the earlier has it.
        if let .some(later) := to and index < later.slots_used and later.poses[index].generation == pose.generation {
            let start := convert.round_nearest(f64, from.tick);
            let span := convert.round_nearest(f64, later.tick) - start;
            let share := convert.round_nearest(f32, math.clamp((tick - start) / span, 0.0 ..= 1.0));
            pose.position = math.lerp(pose.position, later.poses[index].position, share);
            pose.rotation = pose.rotation.slerp(later.poses[index].rotation, share);
        }
        poses.present[view.moved] = pose_read(kept, slot);
        poses.moved[view.moved] = slot;
        pose_write(row, &pose);
        view.moved += 1;
    }
    poses.is_viewing = true;
    context.live.add(poses.object, VIEWS);
    return view;
};

const generation_read := fn(kept: *world.World($E), slot: u32) -> u32 {
    if not kept.is_live(slot) {
        return 0;
    }
    let row: world.Row(*world.World(E)) = .{ world = kept, slot };
    return row.handle().generation;
};

const pose_write := fn(row: world.Row(*mut world.World($E)), pose: *Pose) {
    *row.at(.position) = pose.position;
    unroll for field in meta.fields(E) {
        if field.name == "rotation" {
            *row.at(field) = pose.rotation;
        }
    }
};

/// Puts the present back. An entity that went meanwhile stays gone.
pub const Poses.view_end := fn(poses: *mut Poses($E), kept: *mut world.World(E), view: View)
requires poses.is_viewing
{
    for place in 0 .. view.moved {
        let was := &poses.present[place];
        let slot := poses.moved[place];
        if kept.is_live(slot) {
            let row: world.Row(*mut world.World(E)) = .{ world = kept, slot };
            if row.handle().generation == was.generation {
                pose_write(row, was);
            }
        }
    }
    poses.is_viewing = false;
};
